// Exercise generation and persistence of a new exit portal on a private loopback fixture.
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
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'

const root = await mkdtemp(join(tmpdir(), 'mc-local-portal-exit-'))
const binary = process.env.MC_PORTAL_EXIT_BINARY
  ? resolve(process.env.MC_PORTAL_EXIT_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const profiles = ['PortalTraveler', 'PortalWitness'].map(name => ({ version: '1.21.11', name }))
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
  const state = { name, version, respawns: [], dimensions: [], loads: 0, connections: 0 }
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
    const d = p.worldState || p
    state.respawns.push({
      key: d.name ?? d.worldName,
      type: state.dimensions[d.dimension]?.key,
      keep: p.copyMetadata
    })
  })
  bot._client.on('map_chunk', p => {
    if (p.x === 0 && p.z === 0) state.loads++
  })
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
  const point = (x, y) => new Vec3(x, world.y + y, 4)
  const interior = [2, 3].flatMap(x => [1, 2, 3].map(y => point(x, y)))
  await teleport(server, state, [2.5, world.y, 2.5])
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

let server
try {
  await writeFile(join(root, 'eula.txt'), 'eula=true\n')
  await writeFile(join(root, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(root, 'ops.json'), JSON.stringify(profiles.map(p => ({
    name: p.name, uuid: uuid(p.name), level: 3, bypassesPlayerLimit: false
  }))))
  await writeFile(join(root, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n[world]\ndimension = "overworld"\nmultiworld = true\npersistent = true\n')
  server = launch()
  await until(() => server.port && server.ready, 'Portal exit fixture did not bind', () => problem(server))
  const states = profiles.map(p => enter(server, p))
  const [traveler, witness] = states
  const fail = () => problem(server, states)
  await until(() => states.every(s => s.connections && s.positions && s.loads && groundIs(s, overworld)),
    'Clients did not arrive in the Overworld', fail)
  await assemble(server, traveler, overworld)
  const oldWitnessLoads = witness.loads
  server.proc.stdin.write('morecore dimension nether PortalWitness\n')
  await until(() => witness.respawns.length === 1 && witness.loads > oldWitnessLoads && groundIs(witness, nether),
    'Witness could not load the Nether', fail)
  await teleport(server, witness, [12.5, 64, 12.5])
  // The target area is visible in the witness' Nether chunks and contains no portal initially.
  for (let x = -6; x <= 6; x++) {
    for (let z = -6; z <= 6; z++) {
      const expected = new Vec3(x, nether.y, z)
      assert.equal(witness.bot.blockAt(expected)?.name, 'air', 'Nether fixture is not empty at ' + expected)
    }
  }

  await teleport(server, traveler, [2.5, 5, 3.5])
  traveler.bot.setQuickBarSlot(2)
  const positions = traveler.positions
  const oldLoads = traveler.loads
  traveler.bot.entity.position.set(2.5, 5, 4.5)
  traveler.bot._client.write('position', {
    x: 2.5, y: 5, z: 4.5, flags: { onGround: true, hasHorizontalCollision: false }
  })
  await until(() => traveler.respawns.length && traveler.positions > positions &&
    traveler.loads > oldLoads && groundIs(traveler, nether), 'Traveler did not transfer to Nether', fail)
  assert.deepEqual(traveler.respawns, [{ key: nether.id, type: nether.id, keep: 3 }])
  assert.equal(traveler.connections, 1, 'Transfer must not reconnect')
  assert.equal(witness.connections, 1)
  assert.equal(witness.respawns.length, 1, 'Generating a portal must not transfer the witness')
  assert.equal(traveler.bot.heldItem?.name, 'apple')
  assert.equal(traveler.bot.heldItem?.count, 6)
  assert.ok(Math.hypot(traveler.position[0] - 2.5 / 8, traveler.position[2] - 4.5 / 8) <= 8,
    'Generated exit is not near the scaled source position')
  const exitPosition = traveler.position
  await until(() => frameAt(witness, exitPosition) && frameAt(traveler, exitPosition),
    'Traveler did not arrive inside a complete exit frame visible to both clients at ' + exitPosition, fail)
  console.log('PASS 1.21.11: generated a complete exit near the scaled position in the loaded Nether; both clients see the frame and traveler retains inventory.')

  // Keep the witness outside the portal, then reconnect it after a full server restart.
  await stop(server, true)
  server = launch()
  await until(() => server.port && server.ready, 'Restarted fixture did not bind', () => problem(server))
  const reconnected = enter(server, profiles[1])
  await until(() => reconnected.positions && reconnected.loads && groundIs(reconnected, nether),
    'Witness did not return to Nether after restart', () => problem(server, [reconnected]))
  assert.equal(reconnected.loginWorld, nether.id)
  assert.deepEqual(reconnected.firstPosition, [12.5, 64, 12.5])
  await until(() => frameAt(reconnected, exitPosition), 'Generated exit frame did not persist across restart',
    () => problem(server, [reconnected]))
  console.log('PASS Generated exit frame persists across a graceful server stop and restart.')
  await stop(server, true)
} catch (error) {
  if (server) console.error(server.lines.slice(-20).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (server && !server.done) await stop(server, false)
  await rm(root, { recursive: true, force: true })
}
