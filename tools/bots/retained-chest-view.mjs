// Exercise opt-in read-only retained native chests with real protocol clients on private loopback fixtures.
// Generate the official Java 1.21.11 source per the read_plain_chest.rs example.
// Run: MC_RETAINED_CHEST_WORLD=/path/to/world MC_RETAINED_CHEST_BINARY=/path/to/morecore node tools/bots/retained-chest-view.mjs
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import { Vec3 } from 'vec3'
import prismarineItem from 'prismarine-item'
import nbt from 'prismarine-nbt'
import { versions } from './local-client.mjs'

assert.ok(process.env.MC_RETAINED_CHEST_WORLD, 'Set MC_RETAINED_CHEST_WORLD to the official save directory')
const source = resolve(process.env.MC_RETAINED_CHEST_WORLD)
const root = await mkdtemp(join(tmpdir(), 'mc-local-retained-chest-view-'))
const regionFile = cwd => join(cwd, 'region', 'r.0.0.mca')
const digest = async path => createHash('sha256').update(await readFile(path)).digest('hex')
const binary = process.env.MC_RETAINED_CHEST_BINARY
  ? resolve(process.env.MC_RETAINED_CHEST_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `NativeChest${index}`, level: 3 }))
function uuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

async function until (ready, message, fail = () => undefined, timeout = 15_000) {
  const end = performance.now() + timeout
  for (;;) {
    const error = fail()
    if (error) throw error
    if (await ready()) return
    if (performance.now() > end) throw new Error(message)
    await sleep(20)
  }
}

async function initialize (label, experimental) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  await writeFile(join(cwd, 'morecore.toml'),
    '[world]\npersistent = true\n' + (experimental ? 'experimental-retained-chest-view = true\n' : ''))
  // Bootstrap MoreCore's ownership metadata, then copy only the untouched
  // official chunk (0,0) while the test server is offline. Other native region
  // slots can be incomplete protochunks unrelated to this fixture.
  await stop(await launch(cwd), true)
  await mkdir(join(cwd, 'morecore-world', 'region'), { recursive: true })
  const native = await readFile(regionFile(source))
  const sectorSize = 4096
  assert.ok(native.length >= sectorSize * 2, 'missing native Anvil header')
  const base = native.readUIntBE(0, 3) * sectorSize
  const sectors = native[3]
  assert.ok(base >= sectorSize * 2 && sectors > 0 && base + 5 <= native.length, 'missing native chunk (0,0)')
  const length = native.readUInt32BE(base) + 4
  assert.ok(length > 5 && length <= sectors * sectorSize && base + length <= native.length &&
    native[base + 4] === 2, 'invalid native inline Zlib chunk (0,0)')
  const projection = Buffer.alloc((2 + sectors) * sectorSize)
  projection.writeUInt32BE((2 << 8) | sectors, 0)
  native.copy(projection, sectorSize, sectorSize, sectorSize + 4)
  native.copy(projection, 2 * sectorSize, base, base + length)
  await writeFile(regionFile(join(cwd, 'morecore-world')), projection)
  return cwd
}

async function launch (cwd) {
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
  servers.push(server)
  server.closed = new Promise(resolve => {
    proc.once('close', (code, signal) => {
      server.done = true
      resolve({ code, signal })
    })
  })
  proc.once('error', error => { server.error = error })
  proc.stdin.on('error', error => { server.error ??= error })
  for (const stream of [proc.stdout, proc.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      server.lines.push(line)
      if (server.lines.length > 100) server.lines.shift()
      const port = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && port) server.port = Number(port[1])
      if (line.includes('Done (')) server.ready = true
    })
  }
  await until(() => server.port && server.ready, `${cwd}: fixture did not bind`, () => problem(server))
  return server
}

async function stop (server, graceful) {
  if (!server.done && !server.error) {
    if (graceful) server.proc.stdin.end('stop\n')
    else server.proc.kill()
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const result = await server.closed
    if (graceful) assert.deepEqual(result, { code: 0, signal: null })
  } finally {
    clearTimeout(timer)
  }
}

function problem (server, state) {
  return state?.error ?? server.error ?? (server.done ? new Error('Retained chest fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], packets: [], fence: 0, sequence: 0, action: 0 }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true, physicsEnabled: false
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${name} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked ${name}: ${JSON.stringify(reason)}`) })
  bot._client.on('position', p => {
    state.positions++
    state.position = [p.x, p.y, p.z]
  })
  for (const name of ['open_window', 'window_items', 'close_window', 'transaction']) {
    const observe = p => state.packets.push({ name, ...p })
    if (name === 'transaction') state.observeTransaction = observe
    bot._client.on(name, observe)
  }
  bot.on('messagestr', text => state.messages.push(text))
  return state
}

function positionPacket (state, at, onGround) {
  const [x, y, z] = at
  state.bot.entity.position.set(x, y, z)
  state.bot.entity.onGround = onGround
  const flags = state.legacy ? { onGround } : { flags: { onGround, hasHorizontalCollision: false } }
  state.bot._client.write('position', { x, y, z, ...flags })
}

const equal = (a, b) => a?.length === b.length && b.every((value, i) => value === a[i])

async function check (server, actor, enabled) {
  const anchor = [4.5, 80, 3.5]
  const filled = new Vec3(4, 80, 5)
  const empty = new Vec3(4, 80, 9)
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor), timeout)
  const sendFence = async () => {
    const marker = `mcretained_${actor.name}_${++actor.fence}`
    actor.bot.chat('/me ' + marker)
    await wait(() => actor.messages.some(m => m.includes(marker)), 'server never processed packet fence')
    await sleep(120)
  }
  const teleport = async at => {
    await wait(() => actor.bot.entity && actor.positions, 'client did not join')
    const previous = actor.positions
    actor.bot.chat('/tp ' + at.join(' '))
    await wait(() => actor.positions > previous && equal(actor.position, at), 'missing fixture teleport')
    const [x, y, z] = at
    await wait(() => actor.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === 'stone',
      'native platform stone not loaded')
    positionPacket(actor, at, true)
    await sendFence()
  }
  await teleport(anchor)
  if (actor.legacy) {
    actor.bot._client.removeAllListeners('transaction')
    actor.bot._client.on('transaction', actor.observeTransaction)
  }
  await wait(() => [filled, empty].every(pos => actor.bot.blockAt(pos)?.name === 'chest'),
    'both original native chest blocks were not replicated')
  const Item = prismarineItem(actor.bot.registry)
  const stone = actor.bot.registry.itemsByName.stone.id
  const planks = actor.bot.registry.itemsByName.oak_planks.id
  const iron = actor.bot.registry.itemsByName.iron_ingot.id
  if (actor.bot.game.gameMode !== 'creative') {
    actor.bot.chat('/gamemode creative')
    await wait(() => actor.bot.game.gameMode === 'creative', 'did not enter creative for player inventory setup')
  }
  actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(new Item(iron, 3)) })
  actor.bot._client.write('held_item_slot', { slotId: 4 })
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'missing survival mode after setup')
  await sendFence()

  const interact = position => actor.bot._client.write('block_place', {
    hand: 0, location: position, direction: 2, cursorX: 0.5, cursorY: 0.5, cursorZ: 0,
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const close = windowId => actor.bot._client.write('close_window', { windowId })
  const contents = (before, id) => actor.packets.slice(before).find(p => p.name === 'window_items' && p.windowId === id)
  const verify = (p, populated) => {
    assert.equal(p.items.length, 63, 'expected 27 native chest + 36 actual player slots')
    const observed = p.items.slice(0, 27).flatMap((item, index) =>
      item?.itemCount ? [[index, item.itemId, item.itemCount]] : [])
    assert.deepEqual(observed, populated ? [[0, stone, 5], [26, planks, 7]] : [])
    assert.deepEqual(p.items.slice(27).flatMap((item, index) =>
      item?.itemCount ? [[index, item.itemId, item.itemCount]] : []), [[27, iron, 3]])
    assert.ok(!p.carriedItem?.itemCount, 'authoritative cursor must remain empty')
  }
  const open = async (position, populated) => {
    const before = actor.packets.length
    interact(position)
    const observed = () => actor.packets.slice(before).find(p => p.name === 'open_window')
    await wait(observed, 'valid native chest interaction did not open a window')
    const p = observed()
    assert.equal(p.inventoryType, 2, 'expected single chest type 2')
    const title = actor.legacy ? JSON.parse(p.windowTitle) : nbt.simplify(p.windowTitle)
    assert.equal(title.translate, 'container.chest', 'expected translated Chest title')
    await wait(() => contents(before, p.windowId), 'window did not get authoritative contents')
    const snapshot = contents(before, p.windowId)
    verify(snapshot, populated)
    return snapshot
  }
  const shift = (window, slot) => {
    const action = ++actor.action
    const base = { windowId: window.windowId, slot, mouseButton: 0, mode: 1 }
    if (actor.legacy) {
      actor.bot._client.write('window_click', { ...base, action, item: { present: false } })
    } else {
      actor.bot._client.write('window_click', {
        ...base, stateId: window.stateId, changedSlots: [],
        cursorItem: actor.version === '1.21.4' ? { itemCount: 0 } : undefined
      })
    }
    return action
  }
  const denied = async (window, slot) => {
    const before = actor.packets.length
    const action = shift(window, slot)
    if (actor.legacy) {
      const ack = () => actor.packets.slice(before).find(p => p.name === 'transaction' &&
        p.windowId === window.windowId && p.action === action)
      await wait(ack, 'legacy shift click did not receive transaction status')
      assert.equal(ack().accepted, false, 'retained chest shift was accepted')
      actor.bot._client.write('transaction', { windowId: window.windowId, action, accepted: true })
    }
    await wait(() => contents(before, window.windowId), 'denied shift did not resync original contents')
    const snapshot = contents(before, window.windowId)
    verify(snapshot, true)
    return snapshot
  }

  if (!enabled) {
    const before = actor.packets.length
    interact(filled)
    await sendFence()
    assert.ok(!actor.packets.slice(before).some(p => p.name === 'open_window'), 'disabled retained chest opened a window')
    console.log(`PASS ${actor.version}: native chest is not accessible without opt-in.`)
    return
  }

  const first = await open(filled, true)
  const unchanged = await denied(first, 0)
  await denied(unchanged, 54)
  close(first.windowId)
  await sendFence()

  const second = await open(filled, true)
  assert.notEqual(second.windowId, first.windowId, 'reopen reused old active session ID')
  const walking = actor.packets.length
  positionPacket(actor, [12.5, 80, 3.5], true)
  await wait(() => actor.packets.slice(walking).some(p => p.name === 'close_window' && p.windowId === second.windowId),
    'out-of-reach movement did not send server close')

  await teleport([4.5, 80, 7.5])
  const emptyWindow = await open(empty, false)
  close(emptyWindow.windowId)
  await sendFence()
  console.log(`PASS ${actor.version}: native filled and empty chest views, exact saved slots, read-only Shift, reopen and range close.`)
}

try {
  const sourceHash = await digest(regionFile(source))
  for (const experimental of [false, true]) {
    const cwd = await initialize(experimental ? 'opt-in' : 'default-off', experimental)
    const copied = regionFile(join(cwd, 'morecore-world'))
    const baseline = await digest(copied)
    for (let boot = 0; boot < (experimental ? 2 : 1); boot++) {
      const server = await launch(cwd)
      await Promise.all(profiles.map(profile => check(server, enter(server, profile), experimental)))
      await stop(server, true)
      assert.equal(await digest(copied), baseline, 'read-only interactions changed copied native terrain')
    }
  }
  assert.equal(await digest(regionFile(source)), sourceHash, 'source world changed during import or testing')
  console.log('PASS both copied terrain and source native region byte-identical after live chest views and restart.')
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
