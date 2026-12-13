// Exercise opt-in minimum-width repeater pulses with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_REPEATER_PULSE_BINARY=/path/to/morecore node tools/bots/plain-repeater-pulse.mjs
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

const repeaterBellFixture = process.env.MC_PLAIN_REPEATER_BELL === '1'
const delayEditFixture = process.env.MC_PLAIN_REPEATER_DELAY_EDIT === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-repeater-pulse-'))
const binary = process.env.MC_PLAIN_REPEATER_PULSE_BINARY
  ? resolve(process.env.MC_PLAIN_REPEATER_PULSE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `PulseActor${index}`, level: 3 },
  { version, index, name: `PulseViewer${index}`, level: 3 }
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
    ((experimental || repeaterBellFixture) ? 'experimental-repeaters = true\n' : '') +
    (experimental && repeaterBellFixture ? 'experimental-floor-bell-ring = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Repeater pulse fixture unexpectedly stopped') : undefined)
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
  const anchor = [x, 4, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mcpulse_${state.name}_${++state.fence}`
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
  const clickRepeater = () => {
    select(4)
    use(repeater, 1, [0.5, 1, 0.5])
  }
  const place = async (name, hotbar, position) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    select(hotbar)
    use(position.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => both(state => block(state, position)?.name === name),
      name + ' placement was not replicated to both clients')
  }
  const dig = async position => {
    actor.bot._client.write('block_dig', { status: 0, location: position, face: 1, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, position)?.name === 'air'), 'source removal missing on both clients')
  }
  const ground = actor.legacy ? { onGround: true } :
    { flags: { onGround: true, hasHorizontalCollision: false } }
  const look = yaw => actor.bot._client.write('look', { yaw, pitch: 0, ...ground })
  look(0)
  await place('repeater', 0, repeater)
  assert.ok(prop(repeater, 'facing', 'north') && prop(repeater, 'delay', 1) &&
    prop(repeater, 'locked', false) && powered(false), 'unexpected target repeater geometry or delay')
  if (repeaterBellFixture) {
    for (const bell of [output, side]) {
      const floor = bell.offset(0, -1, 0)
      await dig(floor)
      await place('stone', 1, floor)
      await place('bell', 1, bell)
      assert.ok(prop(bell, 'attachment', 'floor') && prop(bell, 'facing', 'south'))
    }
    await place('lever', 3, input)
    for (const delay of [2, 3, 4]) {
      clickRepeater()
      await wait(() => prop(repeater, 'delay', delay), 'repeater delay was not set')
    }
    const actions = states.map(() => [])
    const sounds = states.map(() => [])
    for (const [i, state] of states.entries()) {
      state.bot._client.on('block_action', event => {
        if (output.equals(event.location) || side.equals(event.location)) actions[i].push(event)
      })
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') sounds[i].push(event)
        })
      }
    }
    const rings = n => actions.every(list => list.length === n) && sounds.every(list => list.length === n)
    const bellOn = value => prop(output, 'powered', value) && prop(side, 'powered', false)
    const toggle = () => { select(4); use(input, 1, [0.5, 1, 0.5]) }
    for (const count of [1, 2]) {
      assert.ok(powered(false) && bellOn(false) && rings(enabled ? count - 1 : 0))
      toggle()
      await wait(() => prop(input, 'powered', true), 'physical lever did not activate')
      assert.ok(powered(false) && bellOn(false), 'bell/repeater changed before eight-tick repeater delay')
      await wait(() => powered(true), 'committed delayed repeater rise was not replicated')
      console.log(`CONTROL ${actor.version}: actual delayed repeater output reached both clients (bell flag ${enabled}, edge ${count}).`)
      await wait(() => bellOn(enabled) && rings(enabled ? count : 0), 'aimed bell did not have the exact rising-edge outcome')
      await sendFence(actor)
      assert.ok(rings(enabled ? count : 0))
      toggle()
      await wait(() => powered(false) && bellOn(false), 'scheduled fall did not reset the bell latch')
      await sendFence(actor)
      assert.ok(rings(enabled ? count : 0), 'fall caused a ring')
    }
    assert.ok(actions.every(list => list.every(packet => output.equals(packet.location) && packet.byte1 === 1 && packet.byte2 === 3)),
      'side bell rang or wrong strike direction sent')
    console.log(`PASS ${actor.version}: only the aimed floor bell responds to committed repeater rises (bell flag ${enabled}).`)
    return
  }
  await place('redstone_lamp', 1, output)
  await place('lever', 3, input)
  assert.ok(prop(input, 'powered', false) && lit(false))

  const transitions = []
  actor.bot.on('blockUpdate', (_prev, next) => {
    if (next?.position.equals(repeater) && next.name === 'repeater') {
      transitions.push({ on: String(next.getProperties().powered) === 'true', at: performance.now() })
    }
  })
  const lever = () => {
    select(4)
    use(input, 1, [0.5, 1, 0.5])
  }
  const edge = (position, on) => new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      actor.bot.off('blockUpdate', listener)
      reject(new Error(`missing ${on ? 'on' : 'off'} edge at ${position}`))
    }, 3_000)
    function listener (prev, next) {
      if (!next?.position.equals(position) ||
          String(next.getProperties().powered) !== String(on) ||
          String(prev?.getProperties().powered) === String(on)) return
      clearTimeout(timeout)
      actor.bot.off('blockUpdate', listener)
      resolve(performance.now())
    }
    actor.bot.on('blockUpdate', listener)
  })
  const shortPulse = async () => {
    const rising = edge(input, true)
    lever()
    const begin = await rising
    const falling = edge(input, false)
    lever()
    const finish = await falling
    assert.ok(finish - begin < 190,
      'input was not shorter than target delay: ' + Math.round(finish - begin) + ' ms')
    return [begin, finish]
  }

  if (!enabled) {
    await shortPulse()
    await sleep(500)
    assert.ok(powered(false) && lit(false) && transitions.every(entry => !entry.on),
      'default-off repeater emitted a pulse')
    console.log(`PASS ${actor.version}: direct lever and lamp flags alone do not enable repeater pulses.`)
    return
  }

  for (const delay of [2, 3]) {
    clickRepeater()
    await wait(() => prop(repeater, 'delay', delay), 'wrong delay after click: expected ' + delay)
  }
  if (delayEditFixture) {
    const on = edge(repeater, true).catch(error => error)
    const off = edge(repeater, false).catch(error => error)
    const start = edge(input, true)
    const end = edge(input, false)
    // All packet writes are ordered: arm a rise with delay 3, drop its rear
    // input, then choose delay 4 before the scheduled high can occur.
    lever()
    lever()
    clickRepeater()
    const [riseStart, inputEnd] = await Promise.all([start, end])
    await wait(() => prop(repeater, 'delay', 4), 'delay change was not delivered to both clients')
    const outputOn = await on
    if (outputOn instanceof Error) throw outputOn
    assert.ok(outputOn > inputEnd && outputOn - riseStart >= 180,
      'existing rise did not mature at its already booked delay')
    await wait(() => powered(true) && lit(true), 'retained pulse was not delivered')
    const outputOff = await off
    if (outputOff instanceof Error) throw outputOff
    assert.ok(outputOff - outputOn >= 275, 'forced fall did not use the newly selected delay')
    await wait(() => powered(false) && lit(false), 'retained pulse left stale output')
    console.log(`PASS ${actor.version}: delay edit retains pending rise and next fall uses new setting.`)
    return
  }
  const shortRise = edge(repeater, true)
  const shortFall = edge(repeater, false)
  const [inputOn, inputOff] = await shortPulse()
  const outputOn = await shortRise
  // Check real visible activation on both supported clients, not just timestamps.
  await wait(() => powered(true) && lit(true), 'short input did not create an output pulse')
  const outputOff = await shortFall
  const raisedDelay = outputOn - inputOn
  const width = outputOff - outputOn
  assert.ok(outputOn > inputOff && raisedDelay >= 190,
    'output did not wait for the configured delay: ' + Math.round(raisedDelay) + ' ms')
  assert.ok(width >= 205 && width > inputOff - inputOn,
    'unexpectedly short output: ' + Math.round(width) + ' ms')
  await wait(() => powered(false) && lit(false), 'pulse output did not settle')

  const longRising = edge(input, true)
  lever()
  await longRising
  await wait(() => powered(true) && lit(true), 'steady input did not power output')
  await sleep(350)
  assert.ok(prop(input, 'powered', true) && powered(true) && lit(true),
    'steady high input was incorrectly cut to the minimum width')
  const longFalling = edge(input, false)
  const steadyOff = edge(repeater, false)
  lever()
  const fallDelay = (await steadyOff) - (await longFalling)
  assert.ok(fallDelay >= 190, 'steady falling edge lacked the configured delay')
  await wait(() => powered(false) && lit(false), 'steady signal did not settle')

  look(90)
  await place('repeater', 0, side)
  assert.ok(prop(side, 'facing', 'east'))
  await place('redstone_block', 2, sideInput)
  await wait(() => prop(side, 'powered', true) && prop(repeater, 'locked', true), 'target lock never activated')
  const mark = transitions.length
  await shortPulse()
  await sleep(650)
  assert.ok(powered(false) && lit(false) && prop(repeater, 'locked', true),
    'a rear pulse was emitted while the target was locked off')
  await dig(sideInput)
  await wait(() => prop(side, 'powered', false) && prop(repeater, 'locked', false), 'target never released its lock')
  await sleep(650)
  assert.ok(powered(false) && lit(false) && transitions.slice(mark).every(entry => !entry.on),
    'unlock replayed a discarded rear pulse')
  console.log(`PASS ${actor.version}: ~${Math.round(inputOff - inputOn)}ms input creates ~${Math.round(width)}ms delayed output; steady fall ~${Math.round(fallDelay)}ms, lock suppresses pulse and replay; observer agrees.`)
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
