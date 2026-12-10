// Exercise opt-in comparator analog output into flat dust with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_COMPARATOR_WIRE_BINARY=/path/to/morecore node tools/bots/plain-comparator-wire.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-comparator-wire-'))
const binary = process.env.MC_PLAIN_COMPARATOR_WIRE_BINARY
  ? resolve(process.env.MC_PLAIN_COMPARATOR_WIRE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `CWireActor${index}`, level: 3 },
  { version, index, name: `CWireViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\nexperimental-direct-redstone = true\nexperimental-flat-wire = true\n' +
    (experimental ? 'experimental-comparators = true\nexperimental-chests = true\n' +
      'experimental-chest-transfer = true\nexperimental-ground-items = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Comparator wire fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], fence: 0, sequence: 0, packets: [], action: 0 }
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
  for (const kind of ['open_window', 'window_items', 'transaction']) {
    const observe = p => state.packets.push({ kind, ...p })
    if (kind === 'transaction') state.observeTransaction = observe
    bot._client.on(kind, observe)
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
    const marker = `mccomparewire_${state.name}_${++state.fence}`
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
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 3, 4, 10.5])])
  const comparator = new Vec3(Math.floor(x), 4, 7)
  const input = comparator.offset(0, 0, -1)
  const dust = [1, 2, 3].map(offset => comparator.offset(0, 0, offset))
  const wrongSide = comparator.offset(1, 0, 0)
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const block = (state, position) => state.bot.blockAt(position)
  const both = predicate => states.every(predicate)
  const prop = (position, key, expected) => both(state =>
    String(block(state, position)?.getProperties()?.[key]) === String(expected))
  const powered = expected => prop(comparator, 'powered', expected)
  const voltages = expected => dust.every((position, index) => prop(position, 'power', expected[index]))
  const sidePower = expected => prop(wrongSide, 'power', expected)
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const use = (location, direction, cursor = [0.5, 0.5, 0.5]) => actor.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: cursor[0], cursorY: cursor[1], cursorZ: cursor[2],
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const place = async (name, hotbar, position, placed = name) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    select(hotbar)
    use(position.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => both(state => block(state, position)?.name === placed),
      name + ' placement was not replicated to both clients')
  }
  const dig = async position => {
    actor.bot._client.write('block_dig', { status: 0, location: position, face: 1, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, position)?.name === 'air'), 'source removal missing on both clients')
  }
  const ground = actor.legacy ? { onGround: true } :
    { flags: { onGround: true, hasHorizontalCollision: false } }
  actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
  await place('comparator', 0, comparator)
  assert.ok(prop(comparator, 'facing', 'north') && powered(false), 'unexpected comparator geometry')
  for (const cell of [...dust, wrongSide]) await place('redstone', 1, cell, 'redstone_wire')
  assert.ok(voltages([0, 0, 0]) && sidePower(0), 'unpowered wire did not start at zero')
  await place('redstone_block', 2, input)

  if (!enabled) {
    await sleep(350)
    assert.ok(powered(false) && voltages([0, 0, 0]) && sidePower(0),
      'comparator powered flat dust despite the disabled flag')
    await dig(input)
    await dig(comparator)
    await place('redstone_block', 2, comparator)
    await wait(() => voltages([15, 14, 13]) && sidePower(15),
      'existing flat wire stopped working when the comparator flag was disabled')
    console.log(`PASS ${actor.version}: unflagged comparator remains inert; direct wire propagation still works.`)
    return
  }

  await wait(() => powered(true) && voltages([15, 14, 13]), 'full rear signal did not seed 15→14→13')
  assert.ok(sidePower(0), 'comparator drove dust outside its front face')
  await dig(input)
  await wait(() => powered(false) && voltages([0, 0, 0]), 'wire retained phantom signal after source removal')
  assert.ok(sidePower(0), 'wrong-side dust became powered during shutdown')
  // A directed rear dust line is genuinely analog too. Two input cells yield
  // 14 at the comparator's rear and the front line must not reset that to 15.
  const rearWire = input.offset(0, 0, -1)
  const rearSource = input.offset(0, 0, -2)
  positionPacket(actor, [x + 2, 4, 5.5], true)
  await sendFence()
  await place('redstone', 1, input, 'redstone_wire')
  await place('redstone', 1, rearWire, 'redstone_wire')
  await place('redstone_block', 2, rearSource)
  await wait(() => powered(true) && prop(rearWire, 'power', 15) && prop(input, 'power', 14) &&
    voltages([14, 13, 12]) && sidePower(0),
  'directed rear dust did not propagate its attenuated analog level')
  // Change strength while the comparator's Boolean powered state stays true.
  const boost = input.offset(-1, 0, 0)
  await place('redstone_block', 2, boost)
  await wait(() => powered(true) && prop(input, 'power', 15) && voltages([15, 14, 13]),
    'stronger rear dust did not refresh the output while comparator remained powered')
  await dig(boost)
  await wait(() => powered(true) && prop(input, 'power', 14) && voltages([14, 13, 12]),
    'weaker rear dust did not refresh the output while comparator remained powered')
  await dig(rearSource)
  await dig(rearWire)
  await dig(input)
  await wait(() => powered(false) && voltages([0, 0, 0]), 'cut rear dust retained phantom power')
  positionPacket(actor, anchor, true)
  await sendFence()
  // Ordinary volatile chest inventory is an analog backend, not a power block.
  // Capture observable contents rather than assuming a trusted item was inserted.
  await place('chest', 3, input)
  await sleep(220)
  assert.ok(powered(false) && voltages([0, 0, 0]), 'empty chest emitted a signal')
  select(4)
  const stone = actor.bot.registry.itemsByName.stone.id
  actor.bot.chat('/morecore test-item stone 5')
  await sendFence()
  positionPacket(actor, [x + 2, 4, 5.5], true)
  await wait(() => actor.bot.inventory.slots.some(item => item?.name === 'stone' && item.count === 5),
    'did not collect the trusted analog fixture stock')
  positionPacket(actor, anchor, true)
  await sendFence()
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter chest transfer game mode')
  await sendFence()
  if (actor.legacy) {
    actor.bot._client.removeAllListeners('transaction')
    actor.bot._client.on('transaction', actor.observeTransaction)
  }
  const contents = (mark, id) => actor.packets.slice(mark)
    .find(p => p.kind === 'window_items' && p.windowId === id)
  const opening = actor.packets.length
  use(input, 2, [0.5, 0.5, 0])
  const open = () => actor.packets.slice(opening).find(p => p.kind === 'open_window')
  await wait(open, 'input chest did not open')
  const id = open().windowId
  await wait(() => contents(opening, id), 'input chest did not return slots')
  let window = contents(opening, id)
  assert.equal(window.items.length, 63)
  const stoneCount = item => item?.itemId === stone ? item.itemCount : 0
  const source = window.items.findIndex((item, slot) => slot >= 27 && stoneCount(item) === 5)
  assert.ok(source >= 27 && !window.items.slice(0, 27).some(stoneCount))
  const shift = async slot => {
    const mark = actor.packets.length
    const action = ++actor.action
    const click = { windowId: id, slot, mouseButton: 0, mode: 1 }
    if (actor.legacy) {
      actor.bot._client.write('window_click', { ...click, action, item: { present: false } })
      const ack = () => actor.packets.slice(mark).find(p =>
        p.kind === 'transaction' && p.windowId === id && p.action === action)
      await wait(ack, 'legacy comparator chest click was not acknowledged')
      assert.equal(ack().accepted, true, 'legacy comparator chest Shift was denied')
    } else {
      actor.bot._client.write('window_click', {
        ...click, stateId: window.stateId, changedSlots: [],
        cursorItem: actor.version === '1.21.4' ? { itemCount: 0 } : undefined
      })
    }
    await wait(() => contents(mark, id), 'comparator chest shift never returned contents')
    window = contents(mark, id)
  }
  await shift(source)
  assert.equal(stoneCount(window.items[0]), 5)
  assert.equal(stoneCount(window.items[source]), 0)
  await wait(() => powered(true) && voltages([1, 0, 0]), 'low chest output did not propagate exactly 1→0→0')
  await shift(0)
  assert.equal(stoneCount(window.items[0]), 0)
  assert.equal(window.items.slice(27).reduce((sum, item) => sum + stoneCount(item), 0), 5)
  await wait(() => powered(false) && voltages([0, 0, 0]), 'drained input chest left power in the wire')
  assert.ok(sidePower(0), 'chest analog output drove non-front dust')
  console.log(`PASS ${actor.version}: direct 15→14→13, directed rear dust 14→13→12 and exact low chest 1→0→0, cut/drain to zero, side remains dark; observer agrees.`)
}

try {
  for (const experimental of [false, true]) {
    const server = await launch(experimental ? 'opt-in' : 'default-off', experimental)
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
