// Exercise opt-in directional redstone repeater side locks with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_REPEATER_LOCK_BINARY=/path/to/morecore node tools/bots/plain-repeater-lock.mjs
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

const hopperFixture = process.env.MC_PLAIN_REPEATER_HOPPER_LOCK === '1'
const rearFixture = process.env.MC_PLAIN_REPEATER_REAR_COMPARATOR === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-repeater-lock-'))
const binary = process.env.MC_PLAIN_REPEATER_LOCK_BINARY
  ? resolve(process.env.MC_PLAIN_REPEATER_LOCK_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `LockActor${index}`, level: 3 },
  { version, index, name: `LockViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\nexperimental-direct-redstone = true\nexperimental-flat-wire = true\nexperimental-comparators = true\n' +
    ((experimental || hopperFixture) ? 'experimental-repeaters = true\n' : '') +
    (experimental && hopperFixture ? 'experimental-direct-hopper-lock = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Repeater lock fixture unexpectedly stopped') : undefined)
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
  const x = 5.5 + Number(actor.name.at(-1)) * 160
  const anchor = [rearFixture ? x - 1.5 : x, 4, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mclock_${state.name}_${++state.fence}`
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
  const repeater = new Vec3(Math.floor(x), 4, 7)
  const input = repeater.offset(0, 0, -1)
  const output = repeater.offset(0, 0, 1)
  const side = repeater.offset(1, 0, 0)
  const sideInput = side.offset(1, 0, 0)
  const parallelInput = side.offset(0, 0, -1)
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const block = (state, position) => state.bot.blockAt(position)
  const both = predicate => states.every(predicate)
  const prop = (position, key, expected) => both(state =>
    String(block(state, position)?.getProperties()?.[key]) === String(expected))
  const powered = expected => prop(repeater, 'powered', expected)
  const lit = expected => prop(output, 'lit', expected)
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
  const look = yaw => actor.bot._client.write('look', { yaw, pitch: 0, ...ground })
  const locked = expected => prop(repeater, 'locked', expected)
  const sidePowered = expected => prop(side, 'powered', expected)

  look(0)
  await place('repeater', 0, repeater)
  assert.ok(prop(repeater, 'facing', 'north') && prop(repeater, 'delay', 1) &&
    locked(false) && powered(false), 'unexpected target repeater geometry, lock or delay')
  if (hopperFixture) {
    await place('hopper', 1, output)
    await place('hopper', 1, side)
    const ready = (pos, expected) => both(state => block(state, pos)?.name === 'hopper') &&
      prop(pos, 'enabled', expected) && prop(pos, 'facing', 'down')
    assert.ok(ready(output, true) && ready(side, true), 'unpowered repeater changed hopper')
    await place('redstone_block', 2, input)
    await wait(() => powered(true), 'actual north-facing repeater did not power on schedule')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual delayed repeater emits south into one hopper with a simultaneous side hopper.`)
    await wait(() => ready(output, !enabled) && ready(side, true),
      'only the output-facing hopper should lock', 2500)
    await dig(input)
    await wait(() => powered(false) && ready(output, true) && ready(side, true),
      'scheduled falling edge did not release its hopper')
    console.log(`PASS ${actor.version}: only aimed repeater locks on its scheduled edge without changing hopper facing (flag ${enabled}).`)
    return
  }
  await place('redstone_lamp', 1, output)
  assert.ok(lit(false))

  if (rearFixture) {
    // North-facing comparator sends south into the repeater's rear (north)
    // input. A complete cake source provides strength 14, not just 15.
    const cake = input.offset(0, 0, -1)
    await place('comparator', 3, input)
    assert.ok(prop(input, 'facing', 'north'))
    await place('cake', 2, cake)
    await wait(() => prop(input, 'powered', true), 'aligned cake comparator did not become active')
    if (enabled) {
      await wait(() => powered(true) && lit(true),
        'aligned rear analog comparator did not power repeater and its lamp')
    } else {
      await sendFence()
      assert.ok(powered(false) && lit(false), 'comparator activated a default-off repeater')
    }
    await dig(cake)
    await wait(() => prop(input, 'powered', false) && powered(false) && lit(false),
      'repeater or lamp kept power after rear comparator fell to zero')
    await dig(input)
    look(90)
    await place('comparator', 3, input)
    assert.ok(prop(input, 'facing', 'east'))
    await place('redstone_block', 2, input.offset(1, 0, 0))
    await wait(() => prop(input, 'powered', true), 'sideways comparator control never powered')
    await sendFence()
    assert.ok(locked(false) && powered(false) && lit(false),
      'sideways comparator must not act as a rear source')
    console.log(`PASS ${actor.version}: rear repeater reads only aligned sampled comparator output, not perpendicular power (repeater flag ${enabled}).`)
    return
  }
  if (!enabled) {
    // A powered, correctly oriented comparator is allowed in this fixture;
    // it must not enable an otherwise default-off repeater or its side lock.
    look(90)
    await place('comparator', 3, side)
    assert.ok(prop(side, 'facing', 'east'))
    await place('redstone_block', 2, sideInput)
    await wait(() => sidePowered(true), 'default-off control side comparator did not power')
    await place('redstone_block', 2, input)
    await sleep(280)
    assert.ok(locked(false) && powered(false) && lit(false), 'disabled target changed despite opt-in being absent')
    console.log(`PASS ${actor.version}: a correctly pointed comparator does not enable default-off repeaters.`)
    return
  }

  await place('redstone_block', 2, side)
  await sleep(160)
  assert.ok(locked(false) && powered(false), 'redstone block must not side-lock')
  await dig(side)
  await place('redstone', 3, side, 'redstone_wire')
  await place('redstone_block', 2, sideInput)
  await wait(() => prop(side, 'power', 15), 'control dust never powered')
  assert.ok(locked(false) && powered(false), 'powered dust must not side-lock')
  await dig(sideInput)
  await dig(side)

  look(0)
  await place('repeater', 0, side)
  assert.ok(prop(side, 'facing', 'north'), 'control repeater is not parallel')
  await place('redstone_block', 2, parallelInput)
  await wait(() => sidePowered(true), 'parallel control repeater never powered')
  assert.ok(locked(false) && powered(false), 'parallel powered repeater must not side-lock')
  await dig(parallelInput)
  await dig(side)

  look(90)
  await place('repeater', 0, side)
  assert.ok(prop(side, 'facing', 'east'), 'locking repeater does not output West toward target')
  await place('redstone_block', 2, sideInput)
  await wait(() => sidePowered(true) && locked(true), 'perpendicular repeater never locked target off')
  assert.ok(powered(false) && lit(false))
  await place('redstone_block', 2, input)
  await sleep(280)
  assert.ok(locked(true) && powered(false) && lit(false), 'locked-off target followed new rear input')
  await dig(sideInput)
  await wait(() => sidePowered(false) && locked(false) && powered(true) && lit(true),
    'unlocked target did not process its waiting rear signal')

  await place('redstone_block', 2, sideInput)
  await wait(() => sidePowered(true) && locked(true), 'perpendicular repeater never locked target on')
  await dig(input)
  await sleep(280)
  assert.ok(locked(true) && powered(true) && lit(true), 'locked-on target dropped rear signal')
  await dig(sideInput)
  await wait(() => sidePowered(false) && locked(false) && powered(false) && lit(false),
    'unlocked target did not release its previous power')

  // A known positive, correctly pointed comparator is a lock source too.
  await dig(side)
  look(90)
  await place('comparator', 3, side)
  assert.ok(prop(side, 'facing', 'east'))
  await place('redstone_block', 2, sideInput)
  await wait(() => sidePowered(true) && locked(true), 'correctly pointed comparator did not lock target')
  assert.ok(powered(false) && lit(false))
  await dig(sideInput)
  await wait(() => sidePowered(false) && locked(false), 'comparator off did not release target lock')
  console.log(`PASS ${actor.version}: both lock polarities hold until perpendicular repeater releases; directed comparator locks too, parallel repeater/dust/block do not; actor and observer agree.`)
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
