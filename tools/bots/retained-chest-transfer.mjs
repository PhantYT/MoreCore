// Real opt-in durable retained Shift transfers on isolated managed world copies.
// Run: MC_RETAINED_CHEST_WORLD=/path/to/official-1.21.11-world MC_RETAINED_CHEST_BINARY=/path/to/morecore node tools/bots/retained-chest-transfer.mjs
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import { Vec3 } from 'vec3'
import { gunzipSync, inflateSync } from 'node:zlib'
import nbt from 'prismarine-nbt'
import { versions } from './local-client.mjs'

assert.ok(process.env.MC_RETAINED_CHEST_WORLD, 'Set MC_RETAINED_CHEST_WORLD to the official save directory')
const source = resolve(process.env.MC_RETAINED_CHEST_WORLD)
const root = await mkdtemp(join(tmpdir(), 'mc-local-retained-chest-transfer-'))
const regionFile = cwd => join(cwd, 'region', 'r.0.0.mca')
const digest = async path => createHash('sha256').update(await readFile(path)).digest('hex')
const binary = process.env.MC_RETAINED_CHEST_BINARY
  ? resolve(process.env.MC_RETAINED_CHEST_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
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

async function initialize (label, experimental, profiles) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=survival', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  await writeFile(join(cwd, 'morecore.toml'),
    '[world]\npersistent = true\nexperimental-retained-chest-view = true\n' +
    (experimental ? 'experimental-retained-chest-transfer = true\n' : ''))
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
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: process.env.MC_RETAINED_CHEST_RUST_LOG ?? 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined, checkpoints: 0 }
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
      if (line.includes('Save checkpoint completed:')) server.checkpoints++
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

const chestPos = new Vec3(4, 80, 5)
const anchor = [4.5, 80, 3.5]
const initiallyFilled = [[0, 'stone', 5], [26, 'oak_planks', 7]]
const afterWithdrawal = [[26, 'oak_planks', 7]]
const mountedModes = process.env.MC_RETAINED_CHEST_READONLY_ONLY === '1' ? [false] : [false, true]
const withdrawnInventory = [[0, 'stone', 5]]

function helper (server, state) {
  const wait = (ready, message, timeout) => until(ready, state.version + ' ' + state.name + ': ' + message,
    () => problem(server, state), timeout)
  const fence = async () => {
    const marker = `mcdurable_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(m => m.includes(marker)), 'server did not process packet fence')
  }
  const contents = (before, id, verify = () => true) =>
    state.packets.slice(before).find(p => p.name === 'window_items' && p.windowId === id && verify(p))
  const unpack = items => items.flatMap((item, index) => item?.itemCount
    ? [[index, state.bot.registry.items[item.itemId]?.name, item.itemCount]]
    : [])
  const verify = (packet, chest, inventory) => {
    assert.equal(packet.items.length, 63, 'expected single chest and 36 ordinary slots')
    assert.deepEqual(unpack(packet.items.slice(0, 27)), chest, 'chest amounts/slots')
    assert.deepEqual(unpack(packet.items.slice(27)), inventory, 'player amounts/slots')
    assert.ok(!packet.carriedItem?.itemCount, 'authoritative cursor must remain empty')
  }

  return {
    wait, fence, contents, verify,
    async prepare () {
      await wait(() => state.bot.entity && state.positions, 'client did not join')
      if (state.legacy) {
        state.bot._client.removeAllListeners('transaction')
        state.bot._client.on('transaction', state.observeTransaction)
      }
      const previous = state.positions
      state.bot.chat('/tp ' + anchor.join(' '))
      await wait(() => state.positions > previous && equal(state.position, anchor), 'missing fixture teleport')
      await wait(() => state.bot.blockAt(chestPos)?.name === 'chest' &&
        state.bot.blockAt(new Vec3(4, 79, 3))?.name === 'stone', 'native fixture not replicated')
      assert.equal(state.bot.game.gameMode, 'survival')
      positionPacket(state, anchor, true)
      await fence()
    },
    async open (expectChest, expectedInventory) {
      const before = state.packets.length
      state.bot._client.write('block_place', {
        hand: 0, location: chestPos, direction: 2, cursorX: 0.5, cursorY: 0.5, cursorZ: 0,
        insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
      })
      const opened = () => state.packets.slice(before).find(p => p.name === 'open_window')
      await wait(opened, 'retained chest interaction did not open a window')
      const screen = opened()
      assert.equal(screen.inventoryType, 2)
      const title = state.legacy ? JSON.parse(screen.windowTitle) : nbt.simplify(screen.windowTitle)
      assert.equal(title.translate, 'container.chest')
      await wait(() => contents(before, screen.windowId), 'window did not get initial contents')
      const snapshot = contents(before, screen.windowId)
      verify(snapshot, expectChest, expectedInventory)
      return snapshot
    },
    close (window) {
      state.bot._client.write('close_window', { windowId: window.windowId })
    },
    shift (window, slot, stateId = window.stateId) {
      const action = ++state.action
      const base = { windowId: window.windowId, slot, mouseButton: 0, mode: 1 }
      if (state.legacy) {
        state.bot._client.write('window_click', { ...base, action, item: { present: false } })
      } else {
        state.bot._client.write('window_click', {
          ...base, stateId, changedSlots: [],
          cursorItem: state.version === '1.21.4' ? { itemCount: 0 } : undefined
        })
      }
      return action
    },
    async ack (before, window, action, accepted) {
      if (!state.legacy) return
      const ack = () => state.packets.slice(before).find(p => p.name === 'transaction' &&
        p.windowId === window.windowId && p.action === action)
      await wait(ack, 'legacy shift click did not receive transaction status')
      assert.equal(ack().accepted, accepted, 'legacy transaction accepted/rejected incorrectly')
      if (!accepted) {
        state.bot._client.write('transaction', { windowId: window.windowId, action, accepted: true })
      }
    },
    async snapshot (before, window, expectChest, expectInventory, awaitPost = false) {
      const match = p => !awaitPost || (p.items.length === 63 &&
        JSON.stringify(unpack(p.items.slice(0, 27))) === JSON.stringify(expectChest) &&
        JSON.stringify(unpack(p.items.slice(27))) === JSON.stringify(expectInventory))
      await wait(() => contents(before, window.windowId, match), 'did not receive authoritative slot sync')
      const next = contents(before, window.windowId, match)
      verify(next, expectChest, expectInventory)
      if (!state.legacy) assert.notEqual(next.stateId, window.stateId, 'screen state did not advance')
      return next
    }
  }
}

async function saveAll (server) {
  // The checkpoint log is distinct from merely enqueueing the save.
  const before = server.checkpoints
  server.proc.stdin.write('save-all\n')
  await until(() => server.checkpoints > before,
    'save-all never confirmed completion', () => problem(server))
}

function nativeChestItems (region) {
  const offset = region.readUIntBE(0, 3) * 4096
  const length = region.readUInt32BE(offset)
  assert.equal(region[offset + 4], 2, 'expected inline zlib Anvil payload')
  const chunk = nbt.simplify(nbt.parseUncompressed(inflateSync(region.subarray(offset + 5, offset + 4 + length))))
  const chests = chunk.block_entities.filter(record => record.id === 'minecraft:chest' &&
    record.x === chestPos.x && record.y === chestPos.y && record.z === chestPos.z)
  assert.equal(chests.length, 1, 'unique original native chest record')
  assert.ok(Array.isArray(chests[0].Items), 'native chest is missing Items')
  return chests[0].Items.map(item => [item.Slot, item.id, item.count])
}

async function recorded (cwd, name, moved, ownsStone = moved) {
  const world = join(cwd, 'morecore-world')
  const playerFile = join(world, 'playerdata', uuid(name) + '.dat')
  const player = nbt.simplify(nbt.parseUncompressed(gunzipSync(await readFile(playerFile))))
  const stones = player.Inventory.filter(item => item.id === 'minecraft:stone')
  assert.deepEqual(stones.map(item => [item.Slot, item.count]), ownsStone ? [[9, 5]] : [], 'on-disk player stones')

  assert.deepEqual(nativeChestItems(await readFile(regionFile(world))), moved
    ? [[26, 'minecraft:oak_planks', 7]]
    : [[0, 'minecraft:stone', 5], [26, 'minecraft:oak_planks', 7]])
  await assert.rejects(() => stat(join(world, 'morecore-chest-transfer.pending')), { code: 'ENOENT' })
}

async function run (version, index) {
  const profiles = [
    { name: `RetainActor${index}`, version, level: 3 },
    { name: `RetainWatch${index}`, version, level: 3 }
  ]
  for (const enabled of mountedModes) {
    const cwd = await initialize(`${index}-${enabled ? 'durable' : 'readonly'}`, enabled, profiles)
    const nativeHash = await digest(regionFile(join(cwd, 'morecore-world')))
    const server = await launch(cwd)
    const [actor, observer] = profiles.map(profile => enter(server, profile))
    const [a, o] = [helper(server, actor), helper(server, observer)]
    await a.prepare()
    await o.prepare()
    await saveAll(server) // Establish the joining default player save before the shift.
    await recorded(cwd, actor.name, false)
    let [aw, ow] = [await a.open(initiallyFilled, []), await o.open(initiallyFilled, [])]

    const denied = async (window, slot, chest, inventory, stateId) => {
      const before = actor.packets.length
      const action = a.shift(window, slot, stateId)
      await a.ack(before, window, action, false)
      const snapshot = await a.snapshot(before, window, chest, inventory)
      await a.fence()
      return snapshot
    }
    if (!enabled) {
      const observerMark = observer.packets.length
      await denied(aw, 0, initiallyFilled, [])
      assert.ok(!o.contents(observerMark, ow.windowId), 'denied Shift was broadcast as a transfer')
      await recorded(cwd, actor.name, false)
      await stop(server, true)
      assert.equal(await digest(regionFile(join(cwd, 'morecore-world'))), nativeHash)
      console.log(`PASS ${version}: durable transfer off by default; retained view remains read-only.`)
      continue
    }

    aw = await denied(aw, 63, initiallyFilled, [])
    if (!actor.legacy) aw = await denied(aw, 0, initiallyFilled, [], (aw.stateId + 1) & 0x7fff)
    const old = aw
    a.close(old)
    await a.fence()
    aw = await a.open(initiallyFilled, [])
    assert.notEqual(aw.windowId, old.windowId)
    const oldMark = actor.packets.length
    a.shift(old, 0)
    await a.fence()
    assert.ok(!a.contents(oldMark, aw.windowId), 'stale old window changed the live current window')

    async function move (slot, chest, inventory, fenceAfter = true) {
      const start = actor.packets.length
      const watch = observer.packets.length
      const action = a.shift(aw, slot)
      await a.ack(start, aw, action, true)
      const next = await a.snapshot(start, aw, chest, inventory, true)
      const watched = await o.snapshot(watch, ow, chest, [], true)
      aw = next
      ow = watched
      // Only a completed durable operation should ever send the authoritative
      // moved count; confirm disk immediately, before a manual save checkpoint.
      await recorded(cwd, actor.name, inventory.length !== 0)
      if (!fenceAfter) return
      // Observe quiescent state too, not only the completion packet.
      const revisionMark = actor.packets.length
      await a.fence()
      const latest = actor.packets.slice(revisionMark).filter(p =>
        p.name === 'window_items' && p.windowId === aw.windowId).at(-1)
      if (latest) {
        a.verify(latest, chest, inventory)
        aw = latest
      }
    }
    // The next Shift uses the completion window directly, with no command/tick fence.
    await move(0, afterWithdrawal, withdrawnInventory, false)
    await move(27, initiallyFilled, [])
    await move(0, afterWithdrawal, withdrawnInventory)
    await saveAll(server)
    await recorded(cwd, actor.name, true)
    await stop(server, true)
    await recorded(cwd, actor.name, true)

    const restarted = await launch(cwd)
    const [playerAgain, witnessAgain] = profiles.map(profile => enter(restarted, profile))
    const [ra, ro] = [helper(restarted, playerAgain), helper(restarted, witnessAgain)]
    await ra.prepare()
    await ro.prepare()
    await ra.open(afterWithdrawal, withdrawnInventory)
    await ro.open(afterWithdrawal, [])
    await recorded(cwd, actor.name, true)
    await recorded(cwd, observer.name, true, false)
    await stop(restarted, true)
    console.log(`PASS ${version}: invalid/stale Shift denied, withdraw/deposit/withdraw exact for both windows and disk, restart conserved items once.`)
  }
}

try {
  const sourceHash = await digest(regionFile(source))
  assert.deepEqual(nativeChestItems(await readFile(regionFile(source))),
    [[0, 'minecraft:stone', 5], [26, 'minecraft:oak_planks', 7]], 'wrong official chest fixture')
  for (const [index, version] of versions.entries()) await run(version, index)
  assert.equal(await digest(regionFile(source)), sourceHash, 'official source Anvil file changed')
  console.log('PASS source official Anvil bytes unchanged.')
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
