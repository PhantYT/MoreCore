// Exercise opt-in direct redstone lamps with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_LAMPS_BINARY=/path/to/morecore node tools/bots/plain-lamps.mjs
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
import prismarineBlock from 'prismarine-block'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-lamps-'))
const binary = process.env.MC_PLAIN_LAMPS_BINARY
  ? resolve(process.env.MC_PLAIN_LAMPS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `LampActor${index}`, level: 3 },
  { version, index, name: `LampViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\n' +
    (experimental ? 'experimental-direct-redstone = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Lamp fixture unexpectedly stopped') : undefined)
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
    const marker = `mclamps_${state.name}_${++state.fence}`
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
  const lamp = new Vec3(Math.floor(x), 4, 7)
  const source = lamp.offset(-1, 0, 0)
  const lever = lamp.offset(1, 0, 0)
  const button = lamp.offset(0, 0, 1)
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
  const prop = (position, key, expected) => both(state => property(state, position, key) === String(expected))
  const lit = expected => prop(lamp, 'lit', expected)
  const powered = (position, expected) => prop(position, 'powered', expected)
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
  const pressLever = () => use(lever, 2, [0.5, 0.5, 0])
  const pressButton = () => use(button, 2, [0.5, 0.5, 0])
  const Block = prismarineBlock(actor.version)
  const lampUpdates = states.map(state => {
    const updates = []
    state.bot._client.on('block_change', p => {
      if (!equal([p.location.x, p.location.y, p.location.z], [lamp.x, lamp.y, lamp.z])) return
      const state = Block.fromStateId(p.type, 0)
      if (state.name === 'redstone_lamp') updates.push(String(state.getProperties().lit))
    })
    return updates
  })

  await place('redstone_lamp', 0, lamp)
  assert.ok(lit(false), 'ordinary lamp should start unlit')
  await place('redstone_block', 1, source)
  if (enabled) {
    await wait(() => lit(true), 'adjacent redstone block did not immediately light lamp', 550)
    await dig(lamp)
    await place('redstone_lamp', 0, lamp)
    await wait(() => lit(true), 'new lamp did not immediately detect the existing source', 550)
  }
  await place('lever', 2, lever)
  await place('stone_button', 3, button)
  select(4)
  pressLever()
  await wait(() => powered(lever, true), 'lever failed to turn on')
  await dig(source)
  await sendFence()

  if (!enabled) {
    pressLever()
    await wait(() => powered(lever, false), 'ordinary block-use controls should keep working')
    await sendFence()
    assert.ok(lit(false), 'lamp lit despite direct-redstone opt-in being disabled')
    assert.ok(lampUpdates.every(updates => !updates.includes('true')), 'unexpected transient lamp-on')
    console.log(`PASS ${actor.version}: direct redstone defaults off while lever still toggles.`)
    return
  }

  assert.ok(lit(true), 'removing one of two active sources turned off lamp')
  const lastOff = async (source, disable, label) => {
    disable()
    await wait(() => powered(source, false), label + ': source did not switch off')
    const started = performance.now()
    assert.ok(lit(true), label + ': lamp lost power immediately rather than delaying')
    await wait(() => lit(false), label + ': lamp never went out', 750)
    assert.ok(performance.now() - started >= 90, label + ': lamp went out before several ticks')
  }
  await lastOff(lever, pressLever, 'last source')
  pressLever()
  await wait(() => powered(lever, true) && lit(true), 'lever did not light lamp again')
  const before = lampUpdates.map(updates => updates.length)
  pressLever()
  await wait(() => powered(lever, false), 're-power setup did not deactivate lever')
  assert.ok(lit(true), 're-power setup did not preserve the pending lamp state')
  await sleep(45)
  pressLever()
  await wait(() => powered(lever, true), 'did not re-power lamp before its off deadline')
  await sleep(330)
  assert.ok(lit(true), 'pending lamp-off was not cancelled when re-powered')
  for (const [i, updates] of lampUpdates.entries()) {
    assert.ok(updates.slice(before[i]).every(transition => transition === 'true'), 'raw lamp flickered during re-power')
  }
  await lastOff(lever, pressLever, 'source after re-power cancellation')

  pressButton()
  await wait(() => powered(button, true) && lit(true), 'button did not power lamp', 550)
  await lastOff(button, () => {}, 'native button release')
  console.log(`PASS ${actor.version}: immediate direct light, last-source delay, cancelled off without flicker, button release; observer agrees.`)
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
