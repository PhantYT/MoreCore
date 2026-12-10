// Exercise opt-in read-only single chests with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_CHEST_VIEW_BINARY=/path/to/morecore node tools/bots/plain-chest-view.mjs
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-chest-view-'))
const binary = process.env.MC_PLAIN_CHEST_VIEW_BINARY
  ? resolve(process.env.MC_PLAIN_CHEST_VIEW_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `ChestActor${index}`, level: 3 }))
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

async function launch (label, experimental) {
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\n' +
    (experimental ? 'experimental-chests = true\n' : ''))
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
  await until(() => server.port && server.ready, `${label}: fixture did not bind`, () => problem(server))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Chest-view fixture unexpectedly stopped') : undefined)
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
  const x = 5.5 + Number(actor.name.at(-1)) * 160
  const anchor = [x, 4, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor), timeout)
  const sendFence = async () => {
    const marker = `mcchest_${actor.name}_${++actor.fence}`
    actor.bot.chat('/me ' + marker)
    await wait(() => actor.messages.some(m => m.includes(marker)), 'server never processed packet fence')
    await sleep(120)
  }
  await wait(() => actor.bot.entity && actor.positions, 'client did not join')
  const previous = actor.positions
  actor.bot.chat('/tp ' + anchor.join(' '))
  await wait(() => actor.positions > previous && equal(actor.position, anchor), 'missing fixture teleport')
  await wait(() => actor.bot.blockAt(new Vec3(Math.floor(x), 3, 5))?.name === 'grass_block',
    'flat terrain not loaded')
  positionPacket(actor, anchor, true)
  await sendFence()
  if (actor.legacy) {
    // Mineflayer automatically acknowledges even unknown transactions. Use
    // raw observation and exactly one explicit acknowledgement instead.
    actor.bot._client.removeAllListeners('transaction')
    actor.bot._client.on('transaction', actor.observeTransaction)
  }
  const Item = prismarineItem(actor.bot.registry)
  const stone = actor.bot.registry.itemsByName.stone.id
  const chest = new Vec3(Math.floor(x), 4, 7)
  const enterSlot = (slot, itemId, number) => actor.bot._client.write('set_creative_slot', {
    slot, item: Item.toNotch(new Item(itemId, number))
  })
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const use = (location, direction, cursor = [0.5, 0.5, 0.5]) => actor.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: cursor[0], cursorY: cursor[1], cursorZ: cursor[2],
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  enterSlot(36, stone, 3)
  enterSlot(37, actor.bot.registry.itemsByName.chest.id, 1)
  select(1)
  use(chest.offset(0, -1, 0), 1, [0.5, 1, 0.5])
  await wait(() => actor.bot.blockAt(chest)?.name === 'chest', 'chest fixture not placed')
  select(4)
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'missing survival mode after setup')
  await sendFence()
  const interact = () => use(chest, 2, [0.5, 0.5, 0])
  const close = windowId => actor.bot._client.write('close_window', { windowId })
  const contents = (before, id) => actor.packets.slice(before).find(p => p.name === 'window_items' && p.windowId === id)
  const verify = p => {
    assert.equal(p.items.length, 63, 'expected 27 chest and 36 ordinary inventory slots')
    assert.ok(p.items.slice(0, 27).every(item => !item?.itemCount), 'chest inventory must be empty')
    assert.equal(p.items[54]?.itemId, stone, 'window did not include actual hotbar stone at slot 54')
    assert.equal(p.items[54]?.itemCount, 3, 'window did not preserve actual stone count')
    assert.ok(!p.carriedItem?.itemCount, 'authoritative cursor must remain empty')
  }
  const open = async () => {
    const before = actor.packets.length
    interact()
    const observed = () => actor.packets.slice(before).find(p => p.name === 'open_window')
    await wait(observed, 'valid interaction did not open an actual window')
    const p = observed()
    assert.equal(p.inventoryType, 2, 'expected generic_9x3 type ID 2')
    const title = actor.legacy ? JSON.parse(p.windowTitle) : nbt.simplify(p.windowTitle)
    assert.equal(title.translate, 'container.chest', 'expected translated Chest title')
    await wait(() => contents(before, p.windowId), 'window did not get authoritative contents')
    const snapshot = contents(before, p.windowId)
    verify(snapshot)
    return snapshot
  }
  const forge = (window, slot, mode = 0) => {
    const action = ++actor.action
    const base = { windowId: window.windowId, slot, mouseButton: 0, mode }
    if (actor.legacy) {
      actor.bot._client.write('window_click', {
        ...base, action, item: { present: true, itemId: stone, itemCount: 63 }
      })
    } else {
      const cursorItem = actor.version === '1.21.4'
        ? { itemId: stone, itemCount: 63, addedComponentCount: 0, removedComponentCount: 0, components: [], removeComponents: [] }
        : { itemId: stone, itemCount: 63, components: [], removeComponents: [] }
      actor.bot._client.write('window_click', {
        ...base, stateId: window.stateId, changedSlots: [{ location: 0, item: cursorItem }], cursorItem
      })
    }
    return action
  }
  const denied = async (window, slot, mode = 0) => {
    const before = actor.packets.length
    const action = forge(window, slot, mode)
    if (actor.legacy) {
      const ack = () => actor.packets.slice(before).find(p => p.name === 'transaction' &&
        p.windowId === window.windowId && p.action === action)
      await wait(ack, 'legacy click did not receive transaction status')
      assert.equal(ack().accepted, false, 'read-only legacy chest click was accepted')
      actor.bot._client.write('transaction', { windowId: window.windowId, action, accepted: true })
    }
    await wait(() => contents(before, window.windowId), 'denied click did not receive authoritative contents')
    const snapshot = contents(before, window.windowId)
    verify(snapshot)
    return snapshot
  }

  if (!enabled) {
    const before = actor.packets.length
    interact()
    await sendFence()
    assert.ok(!actor.packets.slice(before).some(p => p.name === 'open_window'), 'disabled chest opened a window')
    console.log(`PASS ${actor.version}: ordinary block interaction alone does not open chests.`)
    return
  }

  const first = await open()
  const distinct = (first.windowId + 22) % 100
  close(distinct)
  await sendFence()
  const secondSnapshot = await denied(first, 0)
  await denied(secondSnapshot, 54, 1)

  close(first.windowId)
  await sendFence()
  const before = actor.packets.length
  forge(first, 0)
  await sendFence()
  assert.ok(!contents(before, first.windowId), 'closed window ID still reconciled as active')

  const second = await open()
  assert.notEqual(second.windowId, first.windowId, 'reopen reused old active session ID')
  const walking = actor.packets.length
  positionPacket(actor, [x, 4, -1.5], true)
  await wait(() => actor.packets.slice(walking).some(p => p.name === 'close_window' && p.windowId === second.windowId),
    'out-of-reach movement did not send server close')
  console.log(`PASS ${actor.version}: real read-only 27+36 slots, forged/shift clicks reconcile, close IDs validated, walking away closes.`)
}

try {
  for (const experimental of [false, true]) {
    const server = await launch(experimental ? 'opt-in' : 'default-off', experimental)
    await Promise.all(profiles.map(profile => check(server, enter(server, profile), experimental)))
    await stop(server, true)
  }
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
