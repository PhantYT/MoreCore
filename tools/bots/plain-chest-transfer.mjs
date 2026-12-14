// Exercise opt-in trusted shared chest transfer with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_CHEST_TRANSFER_BINARY=/path/to/morecore node tools/bots/plain-chest-transfer.mjs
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
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-chest-transfer-'))
const binary = process.env.MC_PLAIN_CHEST_TRANSFER_BINARY
  ? resolve(process.env.MC_PLAIN_CHEST_TRANSFER_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testChestHotbar = process.env.MC_PLAIN_CHEST_HOTBAR === '1'
const testChestOffhand = process.env.MC_PLAIN_CHEST_OFFHAND === '1'
const testChestPartialShift = process.env.MC_PLAIN_CHEST_PARTIAL_SHIFT === '1'
const testChestPartialWithdraw = process.env.MC_PLAIN_CHEST_PARTIAL_WITHDRAW === '1'
const testChestWithdrawOrder = process.env.MC_PLAIN_CHEST_WITHDRAW_ORDER === '1'
const testChestDirect = testChestHotbar || testChestOffhand
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `Deposit${index}`, level: 3 },
  { version, index, name: `Withdraw${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\nexperimental-chests = true\nexperimental-ground-items = true\n' +
    (experimental ? 'experimental-chest-transfer = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Chest-transfer fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], packets: [], drops: [], removals: [], held: null, inventorySlots: [], fence: 0, sequence: 0, action: 0 }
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
    if (p.windowId === 0 || p.windowId === -2) state.inventorySlots[p.slot] = p.item
    if ((p.windowId === 0 || p.windowId === -2) && p.slot === 36) state.held = p.item
    if ((p.windowId === 0 || p.windowId === -2) && p.slot === 45) state.offhand = p.item
  })
  for (const name of ['open_window', 'window_items', 'close_window', 'transaction']) {
    const observe = p => {
      if (name === 'window_items' && p.windowId === 0) {
        state.offhand = p.items[45]
        state.inventorySlots = p.items.slice()
      }
      state.packets.push({ name, ...p })
    }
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
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const use = (state, location, direction, cursor = [0.5, 0.5, 0.5]) => state.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: cursor[0], cursorY: cursor[1], cursorZ: cursor[2],
    insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
  })
  actor.bot._client.write('set_creative_slot', {
    slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.chest.id, 1))
  })
  select(1)
  use(actor, chest.offset(0, -1, 0), 1, [0.5, 1, 0.5])
  await wait(() => [actor, viewer].every(state => state.bot.blockAt(chest)?.name === 'chest'), 'chest fixture not placed')
  if (testChestDirect) {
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
  const dirt = actor.bot.registry.itemsByName.dirt.id
  if (testChestDirect) {
    viewer.bot.chat('/give @s minecraft:dirt 2')
    await wait(() => viewer.held?.itemId === dirt && viewer.held.itemCount === 2, 'viewer dirt fixture missing')
  }
  if (testChestOffhand) {
    for (const [state, expected, count] of [[actor, stone, 5], [viewer, dirt, 2]]) {
      state.bot._client.write('held_item_slot', { slotId: 0 })
      state.bot._client.write('block_dig', { status: 6, location: chest, face: 0, sequence: ++state.sequence })
      await wait(() => state.offhand?.itemId === expected && state.offhand.itemCount === count,
        'trusted stack was not staged in the real offhand')
    }
  }
  if (testChestPartialWithdraw) {
    viewer.bot.chat('/give @s minecraft:stone 62')
    await wait(() => viewer.inventorySlots[36]?.itemId === stone && viewer.inventorySlots[36].itemCount === 62,
      'claimant matching 62-stone stack not visible')
    const dirtSlots = () => viewer.inventorySlots.slice(9, 45).filter(item => item?.itemId === dirt && item.itemCount === 64).length
    for (let count = 1; count <= 35; count++) {
      viewer.bot.chat('/give @s minecraft:dirt 64')
      await wait(() => dirtSlots() === count, 'claimant inventory fill did not reach slot ' + count)
    }
  }
  const contents = (state, mark, id) => state.packets.slice(mark)
    .filter(p => p.name === 'window_items' && p.windowId === id).at(-1)
  const open = async state => {
    const before = state.packets.length
    use(state, chest, 2, [0.5, 0.5, 0])
    const opened = () => state.packets.slice(before).find(p => p.name === 'open_window')
    await wait(opened, state.name + ': chest did not open')
    const id = opened().windowId
    await wait(() => contents(state, before, id), 'no initial window contents')
    return contents(state, before, id)
  }
  const snapshot = (p, chestCount, playerCount, role) => {
    assert.equal(p.items.length, 63, role + ': bad slot count')
    const stoneCount = items => items.filter(item => item?.itemId === stone)
      .reduce((sum, item) => sum + item.itemCount, 0)
    assert.equal(stoneCount(p.items.slice(0, 27)), chestCount, role + ': wrong chest stone count')
    assert.equal(stoneCount(p.items.slice(27)), playerCount, role + ': wrong player stone count')
    assert.equal(p.items[0]?.itemCount || 0, chestCount, role + ': stone not in first chest slot')
    assert.ok(!p.carriedItem?.itemCount, role + ': shift click left an item on cursor')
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

  async function itemCondition (line, expected) {
    const packets = []
    function onPacket (body, meta) {
      if (['chat', 'system_chat'].includes(meta.name)) packets.push(JSON.stringify(body))
    }
    viewer.bot._client.on('packet', onPacket)
    try {
      viewer.bot.chat(line)
      await wait(() => packets.some(p => expected.test(p)), 'missing chest item condition result: ' + line, 3500)
      return packets.find(p => expected.test(p))
    } finally {
      viewer.bot._client.off('packet', onPacket)
    }
  }
  const chestCoords = [chest.x, chest.y, chest.z].join(' ')
  const blockQuery = '/minecraft:data get block ' + chestCoords + ' '
  const actorData = []
  function catchBroadcast (body, meta) {
    if (['chat', 'system_chat'].includes(meta.name) &&
        /commands\.(data\.block\.(query|get)|execute\.conditional)/.test(JSON.stringify(body))) actorData.push(body)
  }
  actor.bot._client.on('packet', catchBroadcast)
  try {
    const query = (await itemCondition(blockQuery + 'x', /commands\.data\.block\.query/)).replaceAll('\\', '')
    for (const value of [chest.x, chest.y, chest.z]) assert.ok(query.includes(JSON.stringify(String(value))), query)
    const scaled = (await itemCondition('/data get block ~-3 ~ ~ z -0.4', /commands\.data\.block\.get/)).replaceAll('\\', '')
    assert.ok(scaled.includes('"-0.40"') && scaled.includes('"-3"'), scaled)
    await itemCondition(blockQuery + 'Items[0]', /Unsupported block data path/)
    await itemCondition(blockQuery + 'x NaN', /Expected finite decimal scale/)
    await itemCondition(blockQuery + 'x 2147483647', /signed 32-bit result/)
    await itemCondition('/data get block 123456 4 123456 x', /requires a loaded ordinary single chest/)
    await itemCondition('/data get block ' + [chest.x, chest.y - 1, chest.z].join(' ') + ' x',
      /requires a loaded ordinary single chest/)
    const conditional = (mode, path, coords = chestCoords) => `/minecraft:execute ${mode} data block ${coords} ${path}`
    await itemCondition(conditional('if', 'x'), /commands\.execute\.conditional\.pass_count/)
    await itemCondition(conditional('unless', 'z', '~-3 ~ ~'), /commands\.execute\.conditional\.fail_count/)
    await itemCondition(conditional('unless', 'Items[]'), /Unsupported block data condition path/)
    await itemCondition(conditional('unless', 'x', '123456 4 123456'), /requires a loaded ordinary single chest/)
    await sendFence(viewer)
    assert.deepEqual(actorData, [], 'block data result leaked to another connected player')
  } finally {
    actor.bot._client.off('packet', catchBroadcast)
  }
  const items = (condition, slot = 'container.0', item = 'stone', coords = chestCoords) =>
    `/minecraft:execute ${condition} items block ${coords} ${slot} ${item}`
  if (enabled) {
    await itemCondition(items('unless'), /commands\.execute\.conditional\.pass\b/)
    await itemCondition(items('unless', 'container.*'), /Expected one exact chest slot/)
    await itemCondition(items('unless', 'container.0', 'stone[foo]'), /Expected a known item/)
    await itemCondition(items('unless', 'container.0', 'stone', '123456 4 123456'), /requires a loaded ordinary single chest/)
    await itemCondition(items('unless', 'container.0', 'stone', [chest.x, chest.y - 1, chest.z].join(' ')),
      /requires a loaded ordinary single chest/)
  } else {
    await itemCondition(items('unless'), /requires experimental chest transfer in a volatile world/)
  }

  const [send, receive] = await Promise.all([open(actor), open(viewer)])
  snapshot(send, 0, testChestOffhand ? 0 : 5, 'initial depositor')
  snapshot(receive, 0, testChestPartialWithdraw ? 62 : 0, 'initial receiver')
  if (!testChestOffhand) assert.equal(send.items[54]?.itemCount, 5, 'fixture stone must occupy the chest-view hotbar slot')
  const sentMark = actor.packets.length
  const seenMark = viewer.packets.length
  const directButton = testChestOffhand ? 40 : 0
  const deposit = testChestDirect ? shift(actor, send, 0, 2, directButton) : shift(actor, send, 54)
  await legacyAck(actor, sentMark, send.windowId, deposit, enabled)
  await wait(() => contents(actor, sentMark, send.windowId), 'depositor did not get reconciled')
  if (!enabled) {
    await sendFence(actor)
    snapshot(contents(actor, sentMark, send.windowId), 0, testChestOffhand ? 0 : 5, 'read-only control')
    if (testChestOffhand) assert.equal(actor.offhand?.itemCount, 5)
    assert.equal(contents(viewer, seenMark, receive.windowId), undefined, 'read-only control changed another viewer')
    console.log(`PASS ${actor.version}: both chest windows remain read-only without transfer opt-in.`)
    return
  }

  await wait(() => contents(viewer, seenMark, receive.windowId), 'recipient viewer did not see deposit')
  snapshot(contents(actor, sentMark, send.windowId), 5, 0, 'after deposit: actor')
  const observed = contents(viewer, seenMark, receive.windowId)
  snapshot(observed, 5, testChestPartialWithdraw ? 62 : 0, 'after deposit: viewer')
  if (testChestDirect) {
    const badMark = viewer.packets.length
    const invalid = shift(viewer, viewer.legacy ? observed : receive, 0, 2, viewer.legacy ? 39 : directButton)
    await legacyAck(viewer, badMark, receive.windowId, invalid, false)
    await wait(() => contents(viewer, badMark, receive.windowId), 'invalid or stale hotbar swap did not resync')
    const visible = contents(viewer, badMark, receive.windowId)
    snapshot(visible, 5, 0, 'after refused hotbar swap')
    assert.equal((testChestOffhand ? viewer.offhand : visible.items[54])?.itemId, dirt)

    const viewMark = viewer.packets.length
    const actMark = actor.packets.length
    const trade = shift(viewer, visible, 0, 2, directButton)
    await legacyAck(viewer, viewMark, receive.windowId, trade, true)
    await wait(() => contents(viewer, viewMark, receive.windowId) && contents(actor, actMark, send.windowId),
      'occupied-to-occupied swap was not synchronized')
    const viewed = contents(viewer, viewMark, receive.windowId)
    const acting = contents(actor, actMark, send.windowId)
    for (const window of [acting, viewed]) {
      assert.equal(window.items[0]?.itemId, dirt)
      assert.equal(window.items[0]?.itemCount, 2)
      assert.ok(!window.carriedItem?.itemCount)
    }
    const received = testChestOffhand ? viewer.offhand : viewed.items[54]
    assert.equal(received?.itemId, stone)
    assert.equal(received?.itemCount, 5)
    assert.ok(!(testChestOffhand ? actor.offhand : acting.items[54])?.itemCount)
    const lastMark = actor.packets.length
    const sawLast = viewer.packets.length
    const retrieve = shift(actor, acting, 0, 2, directButton)
    await legacyAck(actor, lastMark, send.windowId, retrieve, true)
    await wait(() => contents(actor, lastMark, send.windowId) && contents(viewer, sawLast, receive.windowId),
      'retrieval into empty hotbar did not reach both viewers')
    const inventory = contents(actor, lastMark, send.windowId)
    const observation = contents(viewer, sawLast, receive.windowId)
    assert.ok(!inventory.items[0]?.itemCount)
    assert.ok(!observation.items[0]?.itemCount)
    const actorHeld = testChestOffhand ? actor.offhand : inventory.items[54]
    const viewerHeld = testChestOffhand ? viewer.offhand : observation.items[54]
    assert.equal(actorHeld?.itemId, dirt)
    assert.equal(actorHeld?.itemCount, 2)
    assert.equal(viewerHeld?.itemId, stone)
    assert.equal(viewerHeld?.itemCount, 5)
    console.log(`PASS ${actor.version}: ${testChestOffhand ? 'Offhand' : 'Number key'} deposits, exchanges occupied stacks and withdraws with exact shared reconciliation.`)
    return
  }
  if (testChestPartialWithdraw) {
    const first = viewer.packets.length
    const seen = actor.packets.length
    const withdrawal = shift(viewer, observed, 0)
    await legacyAck(viewer, first, receive.windowId, withdrawal, true)
    await wait(() => contents(viewer, first, receive.windowId)?.items[54]?.itemCount === 64 &&
      contents(actor, seen, send.windowId)?.items[0]?.itemCount === 3,
      'partial withdrawal did not reconcile the exact player and chest remainders')
    const after = contents(viewer, first, receive.windowId)
    snapshot(after, 3, 64, 'two stones moved, three remain in storage')
    assert.equal(after.items.slice(27).filter(item => item?.itemId === dirt && item.itemCount === 64).length, 35)
    const blocked = viewer.packets.length
    const unchanged = actor.packets.length
    const retry = shift(viewer, after, 0)
    await legacyAck(viewer, blocked, receive.windowId, retry, false)
    await wait(() => contents(viewer, blocked, receive.windowId), 'full inventory denial did not resync')
    await sendFence(viewer)
    assert.equal(contents(actor, unchanged, send.windowId), undefined, 'fully rejected receipt changed the other viewer')
    snapshot(contents(viewer, blocked, receive.windowId), 3, 64, 'no room means no debit')
    console.log(`PASS ${actor.version}: fully occupied backpack accepts only two matching stones and the next retry leaves three in chest.`)
    return
  }
  if (testChestWithdrawOrder) {
    const took = viewer.packets.length
    const saw = actor.packets.length
    const withdrawal = shift(viewer, observed, 0)
    await legacyAck(viewer, took, receive.windowId, withdrawal, true)
    await wait(() => contents(viewer, took, receive.windowId) && contents(actor, saw, send.windowId),
      'both viewers must receive an exact post-withdrawal image')
    const after = contents(viewer, took, receive.windowId)
    snapshot(after, 0, 5, 'reverse quick-move order')
    assert.equal(after.items[62]?.itemId, stone)
    assert.equal(after.items[62]?.itemCount, 5, 'the first empty destination must be hotbar key 9')
    assert.ok(after.items.slice(27, 62).every(item => !item?.itemCount))
    snapshot(contents(actor, saw, send.windowId), 0, 0, 'observed empty storage')
    console.log(`PASS ${actor.version}: Shift withdrawal fills the last hotbar slot first without duplicating any viewer inventory.`)
    return
  }
  if (testChestPartialShift) {
    const loadSource = async (previous, item, count) => {
      const first = actor.packets.length
      actor.bot._client.write('close_window', { windowId: previous.windowId })
      await wait(() => contents(actor, first, 0), 'inventory was not reconciled after closing the fill window')
      actor.bot.chat(`/give @s minecraft:${item} ${count}`)
      const id = actor.bot.registry.itemsByName[item].id
      await wait(() => actor.held?.itemId === id && actor.held.itemCount === count, 'trusted fill stack missing')
      const reopened = await open(actor)
      assert.equal(reopened.items[54]?.itemCount, count)
      return reopened
    }
    const depositFullDirt = async (previous, slot) => {
      const source = await loadSource(previous, 'dirt', 64)
      const first = actor.packets.length
      const actionId = shift(actor, source, 54)
      await legacyAck(actor, first, source.windowId, actionId, true)
      const read = () => contents(actor, first, source.windowId)
      await wait(() => read() && !read().items[54]?.itemCount &&
        read().items[slot]?.itemId === dirt && read().items[slot].itemCount === 64,
        'could not completely fill the exact backing slot')
      return read()
    }
    let previous = contents(actor, sentMark, send.windowId)
    for (let slot = 1; slot < 27; slot++) previous = await depositFullDirt(previous, slot)
    const source = await loadSource(previous, 'stone', 64)
    const first = actor.packets.length
    const seen = viewer.packets.length
    const partial = shift(actor, source, 54)
    await legacyAck(actor, first, source.windowId, partial, true)
    await wait(() => contents(actor, first, source.windowId)?.items[54]?.itemCount === 5 &&
      contents(viewer, seen, receive.windowId)?.items[0]?.itemCount === 64,
      'partial deposit did not reconcile source remainder and both chest snapshots')
    const after = contents(actor, first, source.windowId)
    snapshot(after, 64, 5, 'partial transfer after 59 accepted')
    for (const cell of after.items.slice(1, 27)) {
      assert.equal(cell?.itemId, dirt)
      assert.equal(cell?.itemCount, 64)
    }
    const blockedMark = actor.packets.length
    const observerMark = viewer.packets.length
    const blocked = shift(actor, after, 54)
    await legacyAck(actor, blockedMark, source.windowId, blocked, false)
    await wait(() => contents(actor, blockedMark, source.windowId), 'full chest did not resync denied second transfer')
    await sendFence(actor)
    assert.equal(contents(viewer, observerMark, receive.windowId), undefined, 'fully rejected transfer changed the viewer')
    snapshot(contents(actor, blockedMark, source.windowId), 64, 5, 'full requires zero debit')
    console.log(`PASS ${actor.version}: a full chest accepts only 59 matching stones, leaves five attested, and then rejects the no-space retry.`)
    return
  }
  const count = await itemCondition(items('if', 'container.0', 'minecraft:stone'),
    /commands\.execute\.conditional\.pass_count/)
  assert.match(count, /"5\\*"/, 'chest condition did not return five matching items')
  await itemCondition(items('unless'), /commands\.execute\.conditional\.fail_count/)
  await itemCondition(items('if', 'container.1'), /commands\.execute\.conditional\.fail\b/)
  await itemCondition(items('if', 'container.0', 'dirt'), /commands\.execute\.conditional\.fail\b/)

  const dig = () => actor.bot._client.write('block_dig', {
    status: 0, location: chest, face: 1, sequence: ++actor.sequence
  })
  const closeActor = window => actor.bot._client.write('close_window', { windowId: window.windowId })
  closeActor(send)
  await sendFence()
  await mode(actor, 'creative')
  dig()
  await sendFence()
  assert.ok([actor, viewer].every(state => state.bot.blockAt(chest)?.name === 'chest'),
    'filled chest could be broken with five stones still inside')
  await mode(actor, 'survival')
  const reopened = await open(actor)
  snapshot(reopened, 5, 0, 'after attempted filled-chest break')

  const rejectedMark = viewer.packets.length
  const invalid = viewer.legacy ? shift(viewer, observed, 63) : shift(viewer, receive, 0)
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
  await itemCondition(items('unless'), /commands\.execute\.conditional\.pass\b/)
  closeActor(reopened)
  await sendFence()
  await mode(actor, 'creative')
  dig()
  await wait(() => [actor, viewer].every(state => state.bot.blockAt(chest)?.name === 'air'),
    'empty chest could not be broken after withdrawal')
  console.log(`PASS ${actor.version}: first viewer deposits 5 and second withdraws 5, windows synchronize, stale clicks and filled-chest breaking refused.`)
}

try {
  for (const experimental of [false, true]) {
    const server = await launch(experimental ? 'opt-in' : 'readonly', experimental)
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
