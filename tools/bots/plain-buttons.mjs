// Exercise opt-in manual buttons and fence gates with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_BUTTONS_BINARY=/path/to/morecore node tools/bots/plain-buttons.mjs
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

const familyFixture = process.env.MC_PLAIN_BUTTONS_WOOD_FAMILIES === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-buttons-'))
const binary = process.env.MC_PLAIN_BUTTONS_BINARY
  ? resolve(process.env.MC_PLAIN_BUTTONS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `ButtonActor${index}`, level: 3 },
  { version, index, name: `ButtonViewer${index}`, level: 3 }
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
  if (experimental) await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\n')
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
  return state?.error ?? server.error ?? (server.done ? new Error('Buttons fixture unexpectedly stopped') : undefined)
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
    const marker = `mcbuttons_${state.name}_${++state.fence}`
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
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 3, 4, 9.5])])
  const at = (dx, dz) => new Vec3(Math.floor(x) + dx, 4, 5 + dz)
  const gate = at(0, 2)
  const stone = at(2, 0)
  const wood = at(0, -2)
  const family = at(-2, 0)
  const familyName = { '1.16.5': 'crimson_button', '1.21.4': 'cherry_button', '1.21.11': 'bamboo_button' }[actor.version]
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const use = (location, direction, cursor = [0.5, 0.5, 0.5]) => actor.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: cursor[0], cursorY: cursor[1], cursorZ: cursor[2],
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const block = (state, position) => state.bot.blockAt(position)
  const property = (state, position, key) => {
    const value = block(state, position)?.getProperties()?.[key]
    return value === undefined ? undefined : String(value)
  }
  const both = predicate => states.every(predicate)
  const checkSingle = (position, key, expected) => both(state => property(state, position, key) === String(expected))
  const place = async (name, hotbar, position) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    select(hotbar)
    use(position.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => both(state => block(state, position)?.name === name),
      name + ' placement was not replicated to both clients')
  }
  await place('oak_fence_gate', 0, gate)
  await place('stone_button', 1, stone)
  await place('oak_button', 2, wood)
  if (familyFixture) await place(familyName, 4, family)
  select(3)
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'missing survival mode after creative fixture setup')
  await sendFence()
  for (const [position, key] of [[gate, 'open'], [stone, 'powered'], [wood, 'powered']]) {
    assert.ok(checkSingle(position, key, false))
  }
  const pressGate = () => use(gate, 2, [0.5, 0.5, 0])
  const pressStone = () => use(stone, 4, [0, 0.5, 0.5])
  const pressWood = () => use(wood, 3, [0.5, 0.5, 1])
  const pressFamily = () => use(family, 5, [1, 0.5, 0.5])

  if (!enabled) {
    pressGate()
    pressStone()
    pressWood()
    if (familyFixture) pressFamily()
    await sendFence()
    if (familyFixture) assert.ok(checkSingle(family, 'powered', false), 'family button changed with block-use disabled')
    for (const [position, key] of [[gate, 'open'], [stone, 'powered'], [wood, 'powered']]) {
      assert.ok(checkSingle(position, key, false), 'control unexpectedly toggled block')
    }
    console.log(`PASS ${actor.version}: button and gate use stays disabled by default.`)
    return
  }

  pressGate()
  await wait(() => checkSingle(gate, 'open', true), 'fence gate failed to open')
  pressGate()
  await wait(() => checkSingle(gate, 'open', false), 'fence gate failed to close')

  const pulse = async (name, position, press, repeatAfter, min, max) => {
    press()
    await wait(() => checkSingle(position, 'powered', true),
      name + ': press was not replicated promptly', 550)
    const start = performance.now()
    await sleep(repeatAfter)
    assert.ok(checkSingle(position, 'powered', true), name + ': released before repeat')
    // Repeat late enough that any extended deadline would exceed max,
    // yet well inside the original expected 20/30-tick pulse.
    press()
    await wait(() => checkSingle(position, 'powered', false),
      name + ': auto-release missing or postponed by repeated press', max - repeatAfter)
    const elapsed = performance.now() - start
    assert.ok(elapsed >= min && elapsed <= max, name + ': wrong pulse duration ' + Math.round(elapsed) + ' ms')
    return Math.round(elapsed)
  }
  const stoneTime = await pulse('stone button', stone, pressStone, 670, 780, 1350)
  const woodTime = await pulse('wood button', wood, pressWood, 1050, 1280, 1900)
  assert.ok(woodTime - stoneTime >= 320, 'oak pulse must be longer than stone')
  if (familyFixture) {
    const mount = ['face', 'facing'].map(key => [key, property(actor, family, key)])
    assert.ok(checkSingle(family, 'powered', false) && mount.every(([key, value]) => checkSingle(family, key, value)))
    console.log(`CONTROL ${actor.version}: actual ${familyName} mounted and both oak and stone controls pulsed.`)
    const familyTime = await pulse(familyName, family, pressFamily, 1050, 1280, 1900)
    assert.ok(mount.every(([key, value]) => checkSingle(family, key, value)), 'pulse changed button mounting')
    console.log(`PASS ${actor.version}: ${familyName} pulses like oak (${familyTime} ms), repeated press does not extend.`)
  }
  console.log(`PASS ${actor.version}: gate toggles and button pulses replicate (stone ${stoneTime} ms, oak ${woodTime} ms), repeated press does not extend.`)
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
