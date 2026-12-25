// Exercise opt-in shared double-chest transfer with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_DOUBLE_CHEST_BINARY=/path/to/morecore node tools/bots/plain-double-chest.mjs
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

const sneakPlacementFixture = process.env.MC_PLAIN_CHEST_SNEAK_PLACE === '1'
const stainedCoverFixture = process.env.MC_PLAIN_CHEST_STAINED_GLASS === '1'
const iceTintedCoverFixture = process.env.MC_PLAIN_CHEST_ICE_TINTED_COVER === '1'
const glassCoverFixture = iceTintedCoverFixture || stainedCoverFixture || process.env.MC_PLAIN_CHEST_GLASS_COVER === '1'
const coverMode = process.env.MC_PLAIN_CHEST_GLASS_ONLY
if (coverMode && (!glassCoverFixture || !['single', 'double'].includes(coverMode))) {
  throw new Error('MC_PLAIN_CHEST_GLASS_ONLY requires the glass fixture and single or double')
}

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-double-chest-'))
const binary = process.env.MC_PLAIN_DOUBLE_CHEST_BINARY
  ? resolve(process.env.MC_PLAIN_DOUBLE_CHEST_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testPairHotbar = process.env.MC_PLAIN_DOUBLE_CHEST_HOTBAR === '1'
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `DoubleIn${index}`, level: 3 },
  { version, index, name: `DoubleOut${index}`, level: 3 }
])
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\nexperimental-chests = true\nexperimental-chest-transfer = true\nexperimental-ground-items = true\n' +
    (experimental ? 'experimental-double-chests = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Double-chest fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], packets: [], drops: [], removals: [], held: null, fence: 0, sequence: 0, action: 0 }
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
  bot._client.on('spawn_entity', p => {
    if (p.type === bot.registry.entitiesByName.item.id) state.drops.push(p)
  })
  bot._client.on('entity_destroy', p => state.removals.push(...p.entityIds))
  bot._client.on('set_slot', p => {
    if ((p.windowId === 0 || p.windowId === -2) && p.slot === 36) state.held = p.item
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

async function check (server, actor, viewer, enabled) {
  const x = 5.5 + Number(actor.name.at(-1)) * 160
  const anchor = [x, 4, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mctransfer_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(m => m.includes(marker)), 'server never processed packet fence')
    await sleep(120)
  }
  const teleport = async (state, at) => {
    await wait(() => state.bot.entity && state.positions, 'client did not join')
    const previous = state.positions
    state.bot.chat('/tp ' + at.join(' '))
    await wait(() => state.positions > previous && equal(state.position, at), state.name + ': missing fixture teleport')
    const [x, y, z] = at
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === 'grass_block',
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 4, 4, 9.5])])
  for (const state of [actor, viewer]) {
    if (state.legacy) {
      // Only the fixture, not Mineflayer, acknowledges raw rejections.
      state.bot._client.removeAllListeners('transaction')
      state.bot._client.on('transaction', state.observeTransaction)
    }
  }

  const Item = prismarineItem(actor.bot.registry)
  const stone = actor.bot.registry.itemsByName.stone.id
  actor.bot.chat('/morecore test-item stone 5')
  const fixture = () => actor.drops.find(p => Math.abs(p.x - (x + 2)) < 0.1 && Math.abs(p.z - 5.5) < 0.1)
  await wait(fixture, 'trusted stone fixture did not appear')
  positionPacket(actor, [x + 2, 4, 5.5], true)
  await wait(() => actor.held?.itemId === stone && actor.held.itemCount === 5 &&
    actor.removals.includes(fixture().entityId), 'did not pick up exactly five trusted stones')
  positionPacket(actor, anchor, true)
  await sendFence()

  const chest = new Vec3(Math.floor(x), 4, 7)
  const partner = chest.offset(1, 0, 0)
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const use = (state, location, direction, cursor = [0.5, 0.5, 0.5]) => state.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: cursor[0], cursorY: cursor[1], cursorZ: cursor[2],
    insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
  })
  actor.bot._client.write('set_creative_slot', {
    slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.chest.id, 1))
  })
  select(1)
  const ground = actor.legacy ? { onGround: true } :
    { flags: { onGround: true, hasHorizontalCollision: false } }
  actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
  use(actor, chest.offset(0, -1, 0), 1, [0.5, 1, 0.5])
  use(actor, partner.offset(0, -1, 0), 1, [0.5, 1, 0.5])
  const type = (state, position) => state.bot.blockAt(position)?.getProperties()?.type
  await wait(() => [actor, viewer].every(state =>
    [chest, partner].every(pos => state.bot.blockAt(pos)?.name === 'chest')), 'chest pair not placed on both clients')
  await wait(() => [actor, viewer].every(state =>
    [chest, partner].every(pos => state.bot.blockAt(pos)?.getProperties()?.facing === 'north') &&
    [type(state, chest), type(state, partner)].sort().join(',') === (enabled ? 'left,right' : 'single,single')),
  'chest half states did not join/split as expected')
  if (sneakPlacementFixture) {
    const front = chest.offset(0, 0, -1)
    const next = front.offset(1, 0, 0)
    const sneak = value => {
      if (actor.legacy) {
        actor.bot._client.write('entity_action', {
          entityId: actor.bot.entity.id, actionId: value ? 'start_sneaking' : 'stop_sneaking', jumpBoost: 0
        })
      } else {
        actor.bot._client.write('player_input', { inputs: { shift: value } })
      }
    }
    use(actor, front.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => [actor, viewer].every(state => type(state, front) === 'single'),
      'first ordinary chest not visible')
    sneak(true)
    use(actor, next.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    sneak(false)
    await sendFence()
    await wait(() => [actor, viewer].every(state => [front, next].every(pos =>
      state.bot.blockAt(pos)?.name === 'chest' && type(state, pos) === 'single')),
    'sneaking over the floor did not preserve two independent chests')
    console.log(`PASS ${actor.version}: sneaking over the floor preserves two single chests (double chests ${enabled ? 'on' : 'off'}).`)
    return
  }
  if (testPairHotbar) {
    actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(null) })
    await sendFence()
  }
  select(4)
  const mode = async (state, name) => {
    state.bot.chat('/gamemode ' + name)
    await wait(() => state.bot.game.gameMode === name, state.name + ': did not enter ' + name)
    await sendFence(state)
  }
  await Promise.all([mode(actor, 'survival'), mode(viewer, 'survival')])
  positionPacket(viewer, [x + 2.5, 4, 7.5], true)
  await sendFence(viewer)
  const contents = (state, mark, id) => state.packets.slice(mark)
    .filter(p => p.name === 'window_items' && p.windowId === id).at(-1)
  const open = async (state, position, double = enabled) => {
    const before = state.packets.length
    use(state, position, 2, [0.5, 0.5, 0])
    const opened = () => state.packets.slice(before).find(p => p.name === 'open_window')
    await wait(opened, state.name + ': chest did not open')
    const packet = opened()
    assert.equal(packet.inventoryType, double ? 5 : 2, 'wrong single/double chest window type')
    const title = state.legacy ? JSON.parse(packet.windowTitle) : nbt.simplify(packet.windowTitle)
    assert.equal(title.translate, double ? 'container.chestDouble' : 'container.chest', 'wrong chest title')
    const id = packet.windowId
    await wait(() => contents(state, before, id), 'no initial window contents')
    return contents(state, before, id)
  }
  const snapshot = (p, chestCount, playerCount, role, double = enabled) => {
    const slots = double ? 54 : 27
    assert.equal(p.items.length, slots + 36, role + ': bad slot count')
    const stoneCount = items => items.filter(item => item?.itemId === stone)
      .reduce((sum, item) => sum + item.itemCount, 0)
    assert.equal(stoneCount(p.items.slice(0, slots)), chestCount, role + ': wrong chest stone count')
    assert.equal(stoneCount(p.items.slice(slots)), playerCount, role + ': wrong player stone count')
    assert.equal(p.items[0]?.itemCount || 0, chestCount, role + ': stone not in first chest slot')
    assert.ok(!p.carriedItem?.itemCount, role + ': shift click left an item on cursor')
  }
  if (glassCoverFixture) {
    const cap = partner.offset(0, 1, 0)
    const covered = enabled ? chest : partner
    const cover = async name => {
      actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} ${name}`)
      await wait(() => [actor, viewer].every(state => state.bot.blockAt(cap)?.name === name),
        'exact cover placement did not replicate')
      await sendFence()
    }
    const clearStained = async builder => {
      await mode(builder, 'creative')
      // Colored glass is intentionally outside /setblock's plain-block allowlist.
      builder.bot._client.write('block_dig', {
        status: 0, location: cap, face: 2, sequence: ++builder.sequence
      })
      await wait(() => [actor, viewer].every(state => state.bot.blockAt(cap)?.name === 'air'),
        'actual stained glass break did not replicate')
      await sendFence(builder)
    }
    const coverStained = async (builder, name) => {
      const fixtureBacking = cap.offset(0, 0, 1)
      builder.bot.chat(`/setblock ${fixtureBacking.x} ${fixtureBacking.y} ${fixtureBacking.z} stone`)
      await wait(() => [actor, viewer].every(state => state.bot.blockAt(fixtureBacking)?.name === 'stone'),
        'stained glass side backing was not available')
      if (actor.bot.blockAt(cap)?.name.endsWith('_stained_glass')) {
        await clearStained(builder)
      } else {
        await cover('air')
        await mode(builder, 'creative')
      }
      builder.bot._client.write('set_creative_slot', {
        slot: 38, item: Item.toNotch(new Item(builder.bot.registry.itemsByName[name].id, 1))
      })
      builder.bot._client.write('held_item_slot', { slotId: 2 })
      use(builder, fixtureBacking, 2, [0.5, 0.5, 0])
      await wait(() => [actor, viewer].every(state => state.bot.blockAt(cap)?.name === name),
        'actual test cover placement did not replicate')
      builder.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(null) })
      builder.bot._client.write('held_item_slot', { slotId: 4 })
      await mode(builder, 'survival')
    }
    const removePlacedCover = async builder => {
      await mode(builder, 'creative')
      builder.bot._client.write('held_item_slot', { slotId: 4 })
      builder.bot._client.write('block_dig', { status: 0, location: cap, face: 1, sequence: ++builder.sequence })
      await wait(() => [actor, viewer].every(state => state.bot.blockAt(cap)?.name === 'air'),
        'genuine Creative dig did not remove the test cover')
      await mode(builder, 'survival')
    }
    const interact = (state, pos) => use(state, pos, 2, [0.5, 0.5, 0])
    const close = async (state, window) => {
      state.bot._client.write('close_window', { windowId: window.windowId })
      await sendFence(state)
    }
    const blockedClick = async (state, pos) => {
      const before = state.packets.length
      interact(state, pos)
      await sendFence(state)
      assert.ok(!state.packets.slice(before).some(p => p.name === 'open_window'), 'stone cap allowed a chest to open')
    }
    const normal = await open(actor, covered)
    snapshot(normal, 0, 5, 'before lid coverage')
    await close(actor, normal)
    await cover('stone')
    await blockedClick(actor, covered)
    if (enabled) {
      // The stone is above the other half, which must also be refused if clicked.
      await blockedClick(viewer, partner)
    } else {
      const untouched = await open(actor, chest, false)
      snapshot(untouched, 0, 5, 'uncovered independent chest')
      await close(actor, untouched)
    }
    await cover('glass')
    console.log(`CONTROL ${actor.version}: installed plain glass above the real ${enabled ? 'double' : 'single'} chest.`)
    const passed = await open(actor, covered)
    snapshot(passed, 0, 5, 'plain glass-cap chest')
    if (stainedCoverFixture) {
      const since = actor.packets.length
      await coverStained(viewer, 'red_stained_glass')
      console.log(`CONTROL ${actor.version}: actual red stained glass placed above ${enabled ? 'paired' : 'single'} chest with a valid plain-glass view open.`)
      await sleep(250)
      assert.ok(!actor.packets.slice(since).some(p => p.name === 'close_window' && p.windowId === passed.windowId),
        'stained glass incorrectly closed a valid active chest window')
    }
    const coverName = iceTintedCoverFixture && (actor.bot.registry.itemsByName.tinted_glass ? 'tinted_glass' : 'ice')
    if (coverName) {
      const since = actor.packets.length
      await coverStained(viewer, coverName)
      console.log(`CONTROL ${actor.version}: installed actual ${coverName} above an active ${enabled ? 'double' : 'single'} chest window.`)
      await sleep(250)
      assert.ok(!actor.packets.slice(since).some(p => p.name === 'close_window' && p.windowId === passed.windowId),
        `${coverName} incorrectly closed a valid active chest window`)
    }
    await close(actor, passed)
    const other = await open(viewer, partner)
    snapshot(other, 0, 0, 'same glass-cap chest from the other viewer')
    if (stainedCoverFixture) {
      const since = viewer.packets.length
      await coverStained(actor, 'blue_stained_glass')
      assert.ok(!viewer.packets.slice(since).some(p => p.name === 'close_window' && p.windowId === other.windowId),
        'changing stained glass color incorrectly closed the active chest window')
    }
    if (coverName) {
      const since = viewer.packets.length
      await removePlacedCover(actor)
      await sendFence(viewer)
      assert.ok(!viewer.packets.slice(since).some(p => p.name === 'close_window' && p.windowId === other.windowId),
        'removing the nonblocking cover unexpectedly closed the active view')
    }
    // Changing to a stone cap must also close an active exact window.
    if (stainedCoverFixture) {
      const prior = viewer.packets.length
      await clearStained(actor)
      await mode(actor, 'survival')
      assert.ok(!viewer.packets.slice(prior).some(p => p.name === 'close_window' && p.windowId === other.windowId),
        'removing stained glass incorrectly closed an active chest window')
    }
    const since = viewer.packets.length
    await cover('stone')
    await wait(() => viewer.packets.slice(since).some(p => p.name === 'close_window' && p.windowId === other.windowId),
      'new opaque cap did not close the active chest view')
    await cover('air')
    const reopened = await open(actor, covered)
    snapshot(reopened, 0, 5, 'reopened after clearing the cap')
    await close(actor, reopened)
    console.log(`PASS ${actor.version}: ${enabled ? 'both joined lids' : 'single lid'} recognize ${coverName || (stainedCoverFixture ? 'plain and stained glass' : 'plain glass')}, refuse stone and reopen after clearing.`)
    return
  }
  const shift = (state, window, slot, mode = 1, mouseButton = 0) => {
    const action = ++state.action
    const base = { windowId: window.windowId, slot, mouseButton, mode }
    if (state.legacy) {
      state.bot._client.write('window_click', { ...base, action, item: { present: false } })
    } else {
      state.bot._client.write('window_click', {
        ...base, stateId: window.stateId, changedSlots: [],
        cursorItem: state.version === '1.21.4' ? { itemCount: 0 } : undefined
      })
    }
    return action
  }
  const legacyAck = async (state, mark, id, action, accepted) => {
    if (!state.legacy) return
    const ack = () => state.packets.slice(mark).find(p => p.name === 'transaction' &&
      p.windowId === id && p.action === action)
    await wait(ack, 'legacy shift click did not receive transaction status')
    assert.equal(ack().accepted, accepted, 'legacy transaction disposition')
    if (!accepted) state.bot._client.write('transaction', { windowId: id, action, accepted: true })
  }

  const [send, receive] = await Promise.all([open(actor, chest), open(viewer, partner)])
  snapshot(send, 0, 5, 'initial depositor')
  snapshot(receive, 0, 0, 'initial receiver')
  const hotbar = enabled ? 81 : 54
  assert.equal(send.items[hotbar]?.itemCount, 5, 'fixture stone must occupy the chest-view hotbar slot')
  if (testPairHotbar) {
    const depositMark = actor.packets.length
    const observedMark = viewer.packets.length
    const deposit = shift(actor, send, 53, 2, 0)
    await legacyAck(actor, depositMark, send.windowId, deposit, enabled)
    await wait(() => contents(actor, depositMark, send.windowId), 'last backing chest slot not reconciled')
    if (!enabled) {
      await sendFence(actor)
      snapshot(contents(actor, depositMark, send.windowId), 0, 5, 'independent single chest')
      assert.equal(contents(viewer, observedMark, receive.windowId), undefined, 'single-window backpack write leaked to neighbor')
      return
    }
    await wait(() => contents(viewer, observedMark, receive.windowId), 'last right-half slot not broadcast')
    const afterDeposit = contents(viewer, observedMark, receive.windowId)
    assert.equal(afterDeposit.items[53]?.itemId, stone)
    assert.equal(afterDeposit.items[53]?.itemCount, 5)
    assert.ok(afterDeposit.items.slice(0, 53).every(item => !item?.itemCount))
    assert.ok(!contents(actor, depositMark, send.windowId).items[81]?.itemCount)

    const rejectedMark = viewer.packets.length
    const invalid = shift(viewer, viewer.legacy ? afterDeposit : receive, viewer.legacy ? 54 : 53, 2, 8)
    await legacyAck(viewer, rejectedMark, receive.windowId, invalid, false)
    await wait(() => contents(viewer, rejectedMark, receive.windowId), 'invalid or stale Number key was not reconciled')
    const current = contents(viewer, rejectedMark, receive.windowId)
    assert.equal(current.items[53]?.itemCount, 5)
    assert.ok(!current.items[89]?.itemCount)

    const tookMark = viewer.packets.length
    const sawMark = actor.packets.length
    const retrieve = shift(viewer, current, 53, 2, 8)
    await legacyAck(viewer, tookMark, receive.windowId, retrieve, true)
    await wait(() => contents(viewer, tookMark, receive.windowId) && contents(actor, sawMark, send.windowId),
      'partner withdrawal did not reach both open windows')
    const final = contents(viewer, tookMark, receive.windowId)
    assert.ok(final.items.slice(0, 54).every(item => !item?.itemCount))
    assert.ok(contents(actor, sawMark, send.windowId).items.slice(0, 54).every(item => !item?.itemCount))
    assert.equal(final.items[89]?.itemId, stone)
    assert.equal(final.items[89]?.itemCount, 5)
    assert.ok(!final.carriedItem?.itemCount)
    assert.equal(actor.drops.length, 1, 'swapping must not spawn extra ground items')
    console.log(`PASS ${actor.version}: Number keys target the last right-half storage slot from either lid, and never reach backpack slots by container index.`)
    return
  }
  const sentMark = actor.packets.length
  const seenMark = viewer.packets.length
  const deposit = shift(actor, send, hotbar)
  await legacyAck(actor, sentMark, send.windowId, deposit, true)
  await wait(() => contents(actor, sentMark, send.windowId), 'depositor did not get reconciled')
  if (!enabled) {
    await sendFence(actor)
    snapshot(contents(actor, sentMark, send.windowId), 5, 0, 'single chest control')
    assert.equal(contents(viewer, seenMark, receive.windowId), undefined, 'independent adjacent chest received contents')
    snapshot(receive, 0, 0, 'independent single chest')
    console.log(`PASS ${actor.version}: transfer works but adjacent chests stay independent without double-chest opt-in.`)
    return
  }

  await wait(() => contents(viewer, seenMark, receive.windowId), 'recipient viewer did not see deposit')
  snapshot(contents(actor, sentMark, send.windowId), 5, 0, 'after deposit: actor')
  const observed = contents(viewer, seenMark, receive.windowId)
  snapshot(observed, 5, 0, 'after deposit: viewer')

  const dig = position => actor.bot._client.write('block_dig', {
    status: 0, location: position, face: 1, sequence: ++actor.sequence
  })
  const closeActor = window => actor.bot._client.write('close_window', { windowId: window.windowId })

  // Combined snapshot slot 0 belongs to the left half, so the right half
  // has no stored items even though the pair is not empty.
  const emptyHalf = [chest, partner].find(pos => type(actor, pos) === 'right')
  const survivingHalf = [chest, partner].find(pos => type(actor, pos) === 'left')
  assert.ok(emptyHalf && survivingHalf, 'expected explicit left/right halves')
  const filledBreakMark = viewer.packets.length
  closeActor(send)
  await sendFence(actor)
  await mode(actor, 'creative')
  dig(emptyHalf)
  await sendFence(actor)
  assert.ok([actor, viewer].every(state => state.bot.blockAt(emptyHalf)?.name === 'chest' &&
    type(state, emptyHalf) === 'right' && type(state, survivingHalf) === 'left'),
  'empty right half must stay protected while the left half stores stone')
  assert.ok(!viewer.packets.slice(filledBreakMark).some(p => p.name === 'close_window' && p.windowId === receive.windowId),
    'refused break unexpectedly closed the other viewer')
  await mode(actor, 'survival')
  const reopened = await open(actor, chest)
  snapshot(reopened, 5, 0, 'after refused break on empty half')

  const rejectedMark = viewer.packets.length
  const invalid = viewer.legacy ? shift(viewer, observed, 90) : shift(viewer, receive, 0)
  await legacyAck(viewer, rejectedMark, receive.windowId, invalid, false)
  if (!viewer.legacy) assert.notEqual(observed.stateId, receive.stateId, 'deposit did not advance viewer state')
  await wait(() => contents(viewer, rejectedMark, receive.windowId), 'rejected stale/invalid withdrawal did not resync')
  const current = contents(viewer, rejectedMark, receive.windowId)
  snapshot(current, 5, 0, 'after stale/invalid withdrawal')

  const withdrewMark = viewer.packets.length
  const synchronizedMark = actor.packets.length
  const withdrawal = shift(viewer, current, 0)
  await legacyAck(viewer, withdrewMark, receive.windowId, withdrawal, true)
  await wait(() => contents(viewer, withdrewMark, receive.windowId) &&
    contents(actor, synchronizedMark, reopened.windowId), 'withdrawal did not synchronize both sessions')
  await sendFence(viewer)
  snapshot(contents(viewer, withdrewMark, receive.windowId), 0, 5, 'after withdrawal: viewer')
  snapshot(contents(actor, synchronizedMark, reopened.windowId), 0, 0, 'after withdrawal: actor')
  closeActor(reopened)
  await sendFence()
  await mode(actor, 'creative')
  const closeMark = viewer.packets.length
  dig(emptyHalf)
  await wait(() => [actor, viewer].every(state => state.bot.blockAt(emptyHalf)?.name === 'air' &&
    state.bot.blockAt(survivingHalf)?.name === 'chest' && type(state, survivingHalf) === 'single'),
  'breaking empty half did not turn the surviving chest into a single')
  await wait(() => viewer.packets.slice(closeMark).some(p => p.name === 'close_window' && p.windowId === receive.windowId),
    'broken double chest failed to close existing viewer')
  const single = await open(viewer, survivingHalf, false)
  snapshot(single, 0, 5, 'surviving single', false)
  console.log(`PASS ${actor.version}: shared 54 slots from opposite halves, exact deposit/withdrawal, stale click refused, even empty half protected while pair holds items, then breaks to a single.`)
}

try {
  for (const experimental of coverMode ? [coverMode === 'double'] : [false, true]) {
    const server = await launch(experimental ? 'opt-in' : 'independent-singles', experimental)
    await Promise.all(versions.map((_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), experimental)))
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
