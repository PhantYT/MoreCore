// Exercise opt-in flat redstone wire with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_WIRE_BINARY=/path/to/morecore node tools/bots/plain-wire.mjs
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

const slabFloorFixture = process.env.MC_PLAIN_WIRE_SLAB_FLOOR === '1'
const supportFixture = slabFloorFixture || process.env.MC_PLAIN_WIRE_STONE_FLOOR === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-wire-'))
const binary = process.env.MC_PLAIN_WIRE_BINARY
  ? resolve(process.env.MC_PLAIN_WIRE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `WireActor${index}`, level: 3 },
  { version, index, name: `WireViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\nexperimental-direct-redstone = true\n' +
    (experimental || supportFixture ? 'experimental-flat-wire = true\n' : '') +
    (supportFixture && experimental ? 'experimental-neighbor-connections = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Wire fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], fence: 0, sequence: 0 }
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
  const x = 15.5 + Number(actor.name.at(-1)) * 160
  const anchor = [x, 4, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mcwire_${state.name}_${++state.fence}`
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
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 5, 4, 9.5])])
  const first = new Vec3(Math.floor(x), supportFixture ? 5 : 4, 7)
  const source = first.offset(-1, 0, 0)
  const middle = first.offset(1, 0, 0)
  const end = first.offset(2, 0, 0)
  const lamp = first.offset(3, 0, 0)
  assert.notEqual(first.x >> 4, middle.x >> 4, 'wire must cross an actual chunk seam')
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const block = (state, position) => state.bot.blockAt(position)
  const both = predicate => states.every(predicate)
  const prop = (position, key, expected) => both(state =>
    String(block(state, position)?.getProperties()?.[key]) === String(expected))
  const powered = (position, expected) => prop(position, 'power', expected)
  const lit = expected => prop(lamp, 'lit', expected)
  const place = async (itemName, hotbar, position, blockName = itemName) => {
    const item = new Item(actor.bot.registry.itemsByName[itemName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: hotbar })
    actor.bot._client.write('block_place', {
      hand: 0, location: position.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
    await wait(() => both(state => block(state, position)?.name === blockName),
      blockName + ' placement was not replicated to both clients')
  }
  const wire = position => place('redstone', 1, position, 'redstone_wire')
  const dig = async position => {
    actor.bot._client.write('block_dig', { status: 0, location: position, face: 1, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, position)?.name === 'air'), 'wire removal missing on both clients')
  }

  if (supportFixture) {
    const below = pos => pos.offset(0, -1, 0)
    const has = (pos, b) => both(state => block(state, pos)?.name === b)
    const flank = below(middle).offset(0, 0, -1)
    const fullSignal = () => powered(first, 15) && powered(middle, 14) && powered(end, 13)
    const middleFloor = async () => {
      const floor = below(middle)
      if (!slabFloorFixture) return place('stone', 0, floor)
      await place('stone_slab', 0, floor)
      actor.bot._client.write('block_place', {
        hand: 0, location: floor, direction: 1, cursorX: 0.5, cursorY: 0.5, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
      })
      await wait(() => prop(floor, 'type', 'double') && prop(floor, 'waterlogged', false),
        'native middle floor did not merge into a dry double slab')
    }
    for (const pos of [source, first, end, lamp]) await place('stone', 0, below(pos))
    await middleFloor()
    await place('stone', 0, flank)
    await place('redstone_block', 0, source)
    for (const pos of [first, middle, end]) await wire(pos)
    await place('redstone_lamp', 2, lamp)
    await wait(() => fullSignal() && lit(true), 'missing energized 15→14→13 circuit on exact floors')
    await dig(flank)
    await sendFence()
    assert.ok(fullSignal() && lit(true), 'side edit interrupted a circuit with all its floors')
    await dig(below(middle))
    console.log(`CONTROL ${actor.version}: actual middle ${slabFloorFixture ? 'double slab' : 'stone'} floor broke in energized dust circuit.`)
    await sendFence()
    if (enabled) {
      await wait(() => has(middle, 'air') && powered(first, 15) && powered(end, 0) && lit(false),
        'middle floor loss left ghost dust or downstream power')
      assert.ok(has(source, 'redstone_block') && has(below(first), 'stone') && has(below(end), 'stone'))
      await middleFloor()
      await wire(middle)
      await wait(() => fullSignal() && lit(true), 'restoring both floor and dust did not repair the circuit')
    } else {
      assert.ok(fullSignal() && lit(true), 'wire support rule unexpectedly active without its opt-in')
    }
    console.log(`PASS ${actor.version}: exact dust floor removal, circuit release and repair (support option ${enabled}).`)
    return
  }
  await place('redstone_block', 0, source)
  await wire(first)
  await wire(middle)
  await wire(end)
  await place('redstone_lamp', 2, lamp)
  if (!enabled) {
    await sendFence()
    assert.ok(powered(first, 0) && powered(middle, 0) && powered(end, 0),
      'wire propagated despite flat-wire flag not being set')
    assert.ok(lit(false), 'direct-only control should not pass signal through three wires')
    console.log(`PASS ${actor.version}: direct redstone alone does not propagate flat wire.`)
    return
  }

  const fullSignal = () => powered(first, 15) && powered(middle, 14) && powered(end, 13)
  await wait(() => fullSignal() && lit(true), 'missing 15→14→13 gradient or powered lamp')
  await dig(middle)
  await wait(() => powered(first, 15) && powered(end, 0), 'cut did not recalculate both powered and disconnected components')
  const cut = performance.now()
  assert.ok(lit(true), 'cut switched lamp off immediately instead of delaying')
  await wait(() => lit(false), 'disconnected lamp failed to turn off', 750)
  assert.ok(performance.now() - cut >= 90, 'lamp went dark before several ticks')
  await wire(middle)
  await wait(() => fullSignal() && lit(true), 'repair did not restore both wire gradient and lamp')
  console.log(`PASS ${actor.version}: power 15→14→13 across chunk seam, cut drops isolated wire and delays lamp-off, repair restores signal for both clients.`)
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
