// Exercise opt-in portal preload of an offscreen Nether exit with one loopback traveler.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import nbt from 'prismarine-nbt'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const version = process.env.MC_PORTAL_PRELOAD_VERSION ?? '1.21.11'
assert.ok(versions.includes(version), 'Unsupported portal-preload fixture version')
const root = await mkdtemp(join(tmpdir(), 'mc-local-portal-preload-'))
const binary = process.env.MC_PORTAL_PRELOAD_BINARY
  ? resolve(process.env.MC_PORTAL_PRELOAD_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const profile = { version, name: 'PortalPreload' }
const offset = new Vec3(1024, 0, -1024)
const edgeContact = process.env.MC_PORTAL_PRELOAD_EDGE === '1'
// The frame's portal cells occupy Z=-1020. Its outer face is at that
// exact border. In edge mode the player's center stays on the outside.
const source = [1026.5, 5, edgeContact ? -1020.25 : -1019.5]
const chunkOf = (x, z) => `${Math.floor(x / 16)},${Math.floor(z / 16)}`
const clients = new Set()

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
    await sleep(25)
  }
}

function launch (cwd = root) {
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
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

function problem (server, states = []) {
  return states.map(s => s.error).find(Boolean) ??
    server.error ?? (server.done ? new Error('Portal fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, respawns: [], dimensions: [], loaded: new Set(), connections: 0 }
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
  bot._client.on('registry_data', p => {
    if (p.id === 'minecraft:dimension_type') state.dimensions = p.entries
  })
  bot._client.on('login', p => {
    state.connections++
    state.login = p
    const d = p.worldState || p
    state.loginWorld = d.name ?? d.worldName
  })
  bot._client.on('position', p => {
    state.positions = (state.positions ?? 0) + 1
    state.position = [p.x, p.y, p.z]
    state.firstPosition ??= state.position
  })
  bot._client.on('respawn', p => {
    state.loaded.clear()
    const d = p.worldState || p
    state.respawns.push({
      key: d.name ?? d.worldName,
      type: version === '1.16.5' ? nbt.simplify(d.dimension).effects : state.dimensions[d.dimension]?.key,
      keep: p.copyMetadata
    })
  })
  bot._client.on('map_chunk', ({ x, z }) => state.loaded.add(`${x},${z}`))
  bot._client.on('unload_chunk', ({ chunkX, chunkZ }) => state.loaded.delete(`${chunkX},${chunkZ}`))
  return state
}

const overworld = { id: 'minecraft:overworld', ground: 'grass_block', y: 4 }
const nether = { id: 'minecraft:the_nether', ground: 'netherrack', y: 64 }

function groundIs (state, world) {
  return state.bot.blockAt(new Vec3(0, world.y - 1, 0))?.name === world.ground
}

function click (state, location, direction) {
  state.sequence = (state.sequence ?? 0) + 1
  state.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
    insideBlock: false, worldBorderHit: false, sequence: state.sequence
  })
}

async function inject (state, slot, name, count) {
  const Item = prismarineItem(state.bot.registry)
  await state.bot.creative.setInventorySlot(slot, new Item(state.bot.registry.itemsByName[name].id, count))
}

async function teleport (server, state, coords) {
  const old = state.positions
  state.bot.chat('/tp ' + coords.join(' '))
  await until(() => state.positions > old && coords.every((n, i) => n === state.position[i]),
    state.name + ': missing positioning teleport', () => problem(server, [state]))
  await sleep(150)
}

async function assemble (server, state, world) {
  const point = (x, y) => new Vec3(x, world.y + y, 4).add(offset)
  const interior = [2, 3].flatMap(x => [1, 2, 3].map(y => point(x, y)))
  await teleport(server, state, [offset.x + 2.5, world.y, offset.z + 2.5])
  await until(() => state.loaded.has(chunkOf(source[0], source[2])) &&
    state.bot.blockAt(point(1, -1))?.name === world.ground,
  'Source chunk did not load at the remote location', () => problem(server, [state]))
  // Build via actual serverbound interactions so no implementation-specific save generator is needed.
  await inject(state, 36, 'obsidian', 64)
  await inject(state, 37, 'flint_and_steel', 1)
  await inject(state, 38, 'apple', 6)
  state.bot.setQuickBarSlot(0)
  async function place (p, support, face = 1) {
    click(state, support, face)
    await until(() => state.bot.blockAt(p)?.name === 'obsidian',
      'Could not place frame obsidian at ' + p, () => problem(server, [state]))
  }
  for (const x of [1, 2, 3, 4]) await place(point(x, 0), point(x, -1))
  for (const x of [1, 4]) {
    for (let y = 1; y <= 4; y++) await place(point(x, y), point(x, y - 1))
  }
  await place(point(2, 4), point(1, 4), 5)
  await place(point(3, 4), point(2, 4), 5)
  state.bot.setQuickBarSlot(1)
  click(state, point(2, 0), 1)
  await until(() => interior.every(p => state.bot.blockAt(p)?.name === 'nether_portal'),
    'Flint and steel did not fill valid frame', () => problem(server, [state]))
  for (const p of interior) assert.equal(state.bot.blockAt(p).getProperties().axis, 'x')
}

function frameAt (state, position) {
  const block = pos => state.bot.blockAt(pos)
  const cell = new Vec3(...position).floored()
  if (block(cell)?.name !== 'nether_portal') return
  const axis = block(cell).getProperties().axis
  assert.ok(axis === 'x' || axis === 'z', 'Exit portal has an invalid axis')
  const point = (side, up, forward = 0) => axis === 'x'
    ? cell.offset(side, up, forward)
    : cell.offset(forward, up, side)
  for (const left of [-1, 0]) {
    const is = (side, up, name) => block(point(side, up))?.name === name
    const inside = [left, left + 1].every(side => [0, 1, 2].every(up =>
      is(side, up, 'nether_portal') && block(point(side, up)).getProperties().axis === axis))
    const sides = [left - 1, left + 2].every(side => [0, 1, 2].every(up => is(side, up, 'obsidian')))
    const caps = [left, left + 1].every(side => [-1, 3].every(up => is(side, up, 'obsidian')))
    const safe = [-1, 1].some(forward => [0, 1].every(up =>
      block(point(0, up, forward))?.name === 'air'))
    if (inside && sides && caps && safe) return { position, axis }
  }
}

async function start () {
  const instance = launch()
  try {
    await until(() => instance.port && instance.ready, 'Portal preload fixture did not bind', () => problem(instance))
    return instance
  } catch (error) {
    console.error(instance.lines.slice(-20).join('\n'))
    if (!instance.done) await stop(instance, false)
    throw error
  }
}

let server
try {
  await writeFile(join(root, 'eula.txt'), 'eula=true\n')
  await writeFile(join(root, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(root, 'ops.json'), JSON.stringify([{
    name: profile.name, uuid: uuid(profile.name), level: 3, bypassesPlayerLimit: false
  }]))
  await writeFile(join(root, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n[world]\ndimension = "overworld"\nmultiworld = true\npersistent = true\nportal-preload = true\n')

  server = await start()
  const traveler = enter(server, profile)
  const fail = () => problem(server, [traveler])
  await until(() => traveler.connections && traveler.positions && groundIs(traveler, overworld),
    'Traveler did not arrive in the Overworld', fail)
  await assemble(server, traveler, overworld)
  await teleport(server, traveler, [source[0], source[1], source[2] - 1])
  traveler.bot.setQuickBarSlot(2)
  const positions = traveler.positions
  assert.deepEqual(traveler.respawns, [], 'No Nether client or command loaded the destination')
  const moveTo = ([x, y, z]) => {
    traveler.bot.entity.position.set(x, y, z)
    traveler.bot._client.write('position', {
      x, y, z, onGround: true, flags: { onGround: true, hasHorizontalCollision: false }
    })
  }
  if (edgeContact) {
    // At -1020.31 the 0.6-wide body is still wholly outside. This pause also
    // catches a mistaken transfer from a merely adjacent block.
    moveTo([source[0], source[1], -1020.31])
    await sleep(600)
    assert.deepEqual(traveler.respawns, [], 'Body not touching the portal must not enter the Nether')
  }
  moveTo(source)
  await until(() => traveler.respawns.length && traveler.positions > positions &&
    traveler.loaded.has(chunkOf(traveler.position[0], traveler.position[2])),
  edgeContact ? 'Body-edge contact did not reach the preloaded destination' : 'Traveler did not enter the preloaded destination', fail)
  assert.deepEqual(traveler.respawns, [{ key: nether.id, type: nether.id, keep: version === '1.16.5' ? true : 3 }])
  assert.equal(traveler.connections, 1, 'Transfer must not reconnect')
  assert.equal(traveler.bot.heldItem?.name, 'apple')
  assert.equal(traveler.bot.heldItem?.count, 6)
  const exitPosition = traveler.position
  assert.ok(Math.hypot(exitPosition[0] - source[0] / 8, exitPosition[2] - source[2] / 8) <= 8,
    `Exit ${exitPosition} is not near the 1:8 scaled source; possible fallback to spawn`)
  let exit
  await until(() => (exit = frameAt(traveler, exitPosition)),
    'Traveler did not arrive inside a complete and safely accessible frame at ' + exitPosition, fail)
  assert.equal(traveler.respawns.length, 1)
  if (edgeContact) console.log('PASS continuous body-edge overlap reached the cold Nether destination.')
  console.log(`PASS cold Nether preloaded offscreen, generated safe ${exit.axis}-axis frame at ${exitPosition}, transferred once with inventory.`)

  // Save the player outside the active portal: reconnecting on top of it would start new contact.
  const [x, y, z] = exitPosition
  const rest = [x + 5, y + 2, z + 5]
  await teleport(server, traveler, rest)
  await stop(server, true)

  server = await start()
  const saved = enter(server, profile)
  await until(() => saved.positions && saved.loaded.has(chunkOf(x, z)) && frameAt(saved, exitPosition),
    'Cold-generated Nether frame did not survive restart', () => problem(server, [saved]))
  assert.equal(saved.loginWorld, nether.id)
  assert.deepEqual(saved.firstPosition, rest)
  assert.deepEqual(saved.respawns, [])
  assert.equal(saved.bot.heldItem?.name, 'apple')
  assert.equal(saved.bot.heldItem?.count, 6)
  console.log(`PASS ${version}: cold-generated portal and traveler world, position and inventory survived restart.`)
  await stop(server, true)
} catch (error) {
  if (server) console.error(server.lines.slice(-20).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (server && !server.done) await stop(server, false)
  await rm(root, { recursive: true, force: true })
}
