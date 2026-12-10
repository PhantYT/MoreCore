// Exercise opt-in directional redstone repeaters with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_REPEATERS_BINARY=/path/to/morecore node tools/bots/plain-repeaters.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-repeaters-'))
const binary = process.env.MC_PLAIN_REPEATERS_BINARY
  ? resolve(process.env.MC_PLAIN_REPEATERS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `RepeatActor${index}`, level: 3 },
  { version, index, name: `RepeatViewer${index}`, level: 3 }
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
    (experimental ? 'experimental-repeaters = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Repeater fixture unexpectedly stopped') : undefined)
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
    const marker = `mcrepeat_${state.name}_${++state.fence}`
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
  actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
  await place('repeater', 0, repeater)
  assert.ok(prop(repeater, 'facing', 'north') && prop(repeater, 'delay', 1) &&
    prop(repeater, 'locked', false) && powered(false), 'unexpected initial repeater geometry or delay')

  if (!enabled) {
    await place('redstone_lamp', 1, output)
    clickRepeater()
    await place('redstone_block', 2, input)
    await sleep(550)
    await sendFence()
    assert.ok(prop(repeater, 'delay', 1) && powered(false) && lit(false),
      'repeater changed delay or powered the lamp despite default-off flag')
    console.log(`PASS ${actor.version}: enabling direct power and wire alone does not enable repeaters.`)
    return
  }

  for (const delay of [2, 3, 4, 1, 2, 3, 4]) {
    clickRepeater()
    await wait(() => prop(repeater, 'delay', delay), 'wrong delay after click: expected ' + delay)
  }
  for (const [location, from] of [[side, 'side'], [output, 'backward']]) {
    await place('redstone_block', 2, location)
    await sleep(500)
    assert.ok(powered(false), 'repeater incorrectly received ' + from + ' signal')
    await dig(location)
  }
  await place('redstone_lamp', 1, output)
  assert.ok(lit(false), 'output lamp should start unlit')
  await place('redstone_block', 2, input)
  const rise = performance.now()
  assert.ok(powered(false) && lit(false), 'repeater activated immediately instead of delaying')
  await wait(() => powered(true) && lit(true), 'valid input did not drive repeater and output lamp', 950)
  const riseTime = performance.now() - rise
  assert.ok(riseTime >= 245, 'four-setting rising edge was earlier than several ticks: ' + Math.round(riseTime))

  await dig(input)
  const fall = performance.now()
  assert.ok(powered(true) && lit(true), 'repeater lost power immediately instead of delaying')
  await wait(() => powered(false), 'repeater did not deactivate after input removal', 950)
  const fallTime = performance.now() - fall
  assert.ok(fallTime >= 245, 'four-setting falling edge was earlier than several ticks: ' + Math.round(fallTime))
  const lampFall = performance.now()
  assert.ok(lit(true), 'lamp did not keep its separate off delay')
  await wait(() => lit(false), 'output lamp did not finish its separate off delay', 750)
  assert.ok(performance.now() - lampFall >= 90, 'lamp went dark before several ticks')
  clickRepeater()
  await wait(() => prop(repeater, 'delay', 1), 'delay did not wrap to the shortest pulse')
  await place('redstone_block', 2, input)
  const fast = performance.now()
  await wait(() => powered(true) && lit(true), 'short setting did not transmit', 750)
  const fastTime = performance.now() - fast
  assert.ok(riseTime - fastTime >= 130, 'short delay did not transmit materially sooner than setting four')
  console.log(`PASS ${actor.version}: cycles delay, rejects side/back input, rise/fall ~${Math.round(riseTime)}/${Math.round(fallTime)} ms, short rise ~${Math.round(fastTime)} ms, lamp separately delays off; observer agrees.`)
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
