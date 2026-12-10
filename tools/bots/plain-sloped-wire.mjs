// Exercise opt-in flat redstone wire with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_SLOPED_WIRE_BINARY=/path/to/morecore node tools/bots/plain-sloped-wire.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-sloped-wire-'))
const binary = process.env.MC_PLAIN_SLOPED_WIRE_BINARY
  ? resolve(process.env.MC_PLAIN_SLOPED_WIRE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `SlopeActor${index}`, level: 3 },
  { version, index, name: `SlopeViewer${index}`, level: 3 }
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
    (experimental ? 'experimental-sloped-wire = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Sloped wire fixture unexpectedly stopped') : undefined)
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
    const marker = `mcslope_${state.name}_${++state.fence}`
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
  const lower = new Vec3(Math.floor(x), 4, 7)
  const upper = lower.offset(1, 1, 0)
  const tail = upper.offset(1, 0, 0)
  const tallSource = tail.offset(1, 0, 0)
  const lowSource = lower.offset(-1, 0, 0)
  const cap = lower.offset(0, 1, 0)
  const capSupport = cap.offset(0, 0, -1)
  assert.notEqual(lower.x >> 4, upper.x >> 4, 'slope must cross an actual chunk seam')
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const both = predicate => states.every(predicate)
  const block = (state, position) => state.bot.blockAt(position)
  const prop = (position, key, expected) => both(state =>
    String(block(state, position)?.getProperties()?.[key]) === String(expected))
  const levels = (a, b, c) => prop(lower, 'power', a) && prop(upper, 'power', b) && prop(tail, 'power', c)
  const climb = () => prop(lower, 'east', 'up') && prop(upper, 'west', 'side')
  const noClimb = () => both(state => block(state, lower)?.getProperties()?.east !== 'up')
  const place = async (itemName, slot, position, blockName = itemName,
    support = position.offset(0, -1, 0), direction = 1) => {
    const item = new Item(actor.bot.registry.itemsByName[itemName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: slot })
    actor.bot._client.write('block_place', {
      hand: 0, location: support, direction, cursorX: 0.5,
      cursorY: direction === 1 ? 1 : 0.5, cursorZ: direction === 3 ? 1 : 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
    await wait(() => both(state => block(state, position)?.name === blockName),
      blockName + ' placement was not replicated to both clients')
  }
  const wire = position => place('redstone', 1, position, 'redstone_wire')
  const dig = async position => {
    actor.bot._client.write('block_dig', { status: 0, location: position, face: 1, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, position)?.name === 'air'), 'removal missing on both clients')
  }

  for (const cell of [upper, tail, tallSource, capSupport]) await place('stone', 2, cell.offset(0, -1, 0))
  await place('stone', 2, capSupport)
  await wire(lower)
  await wire(upper)
  await wire(tail)
  assert.ok(levels(0, 0, 0))
  await place('redstone_block', 0, lowSource)

  if (!enabled) {
    await sendFence()
    assert.ok(levels(15, 0, 0) && noClimb(), 'flat-only control unexpectedly powers a sloped path')
    await dig(lowSource)
    await place('redstone_block', 0, tallSource)
    await wait(() => levels(0, 14, 15), 'flat-only control stopped propagating on its upper level')
    assert.ok(noClimb(), 'flat-only control shows a sloped arm')
    console.log(`PASS ${actor.version}: flat wire still works at both heights and does not bridge them without slope opt-in.`)
    return
  }

  await wait(() => levels(15, 14, 13) && climb(), 'low source did not climb a one-block solid step')
  await place('stone', 2, cap, 'stone', capSupport, 3)
  await wait(() => levels(15, 0, 0) && noClimb(), 'solid cap did not disconnect the upward path')
  await dig(cap)
  await wait(() => levels(15, 14, 13) && climb(), 'removing cap did not reconnect the upward path')
  await dig(lowSource)
  await wait(() => levels(0, 0, 0), 'upward path retained power after cutting input')
  await place('redstone_block', 0, tallSource)
  await wait(() => levels(13, 14, 15) && climb(), 'upper source did not travel down the same reciprocal slope')
  await place('stone', 2, cap, 'stone', capSupport, 3)
  await wait(() => levels(0, 14, 15) && noClimb(), 'solid cap did not disconnect the downward path')
  await dig(cap)
  await wait(() => levels(13, 14, 15) && climb(), 'removing cap did not reconnect the downward path')
  console.log(`PASS ${actor.version}: visible up/down arms across a chunk seam, 15→14→13 both ways; opaque cap breaks/restores both directions; observer agrees.`)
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
