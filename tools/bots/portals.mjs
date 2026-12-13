// Build and light a real Nether portal on a private loopback multiworld fixture.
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-portals-'))
const binary = process.env.MC_PORTALS_BINARY
  ? resolve(process.env.MC_PORTALS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const chargeFixture = process.env.MC_PORTAL_CHARGE_IGNITION === '1'
const multiworldOff = chargeFixture && process.env.MC_PORTAL_CHARGE_MULTIWORLD_OFF === '1'
const profiles = versions.map((version, i) => ({ version, name: `PortalCheck${i}` }))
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
      type: version === '1.16.5' ? nbt.simplify(d.dimension).effects : state.dimensions[d.dimension]?.key,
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

async function assemble (server, state, world, offset = 0) {
  const point = (x, y) => new Vec3(x + offset, world.y + y, 4)
  const interior = [2, 3].flatMap(x => [1, 2, 3].map(y => point(x, y)))
  await teleport(server, state, [offset + 2.5, world.y, 2.5])
  // Build via actual serverbound interactions so no implementation-specific save generator is needed.
  // Leave the final top block out while exercising failed ignition.
  await inject(state, 36, 'obsidian', 64)
  await inject(state, 37, chargeFixture ? 'fire_charge' : 'flint_and_steel', chargeFixture ? 3 : 1)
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
  state.bot.setQuickBarSlot(1)
  click(state, point(2, 0), 1)
  await sleep(250)
  assert.ok(interior.every(p => state.bot.blockAt(p)?.name !== 'nether_portal'), 'Broken frame activated')
  state.bot.setQuickBarSlot(0)
  await place(point(3, 4), point(2, 4), 5)
  state.bot.setQuickBarSlot(1)
  click(state, point(2, 0), 1)
  if (chargeFixture) {
    console.log(`CONTROL ${state.version}: genuine fire charge used above the lower obsidian of a complete frame.`)
    assert.equal(state.bot.heldItem?.name, 'fire_charge')
    assert.equal(state.bot.heldItem?.count, 3)
    if (multiworldOff) {
      await sleep(350)
      assert.ok(interior.every(p => state.bot.blockAt(p)?.name === 'air'),
        'disabled multiworld unexpectedly ignited a portal or placed fire')
      console.log(`PASS ${state.version}: portal charge remains inactive with multiworld off.`)
      return
    }
  }
  await until(() => interior.every(p => state.bot.blockAt(p)?.name === 'nether_portal'),
    `${chargeFixture ? 'Creative fire charge' : 'Flint and steel'} did not fill valid frame`,
    () => problem(server, [state]))
  for (const p of interior) assert.equal(state.bot.blockAt(p).getProperties().axis, 'x')
  console.log(`PASS ${state.version} ${world.id}: incomplete frame does not activate; ${chargeFixture ? "Creative fire charge" : "Flint and steel"} fills all six cells.`)
}

async function enterPortal (server, state, others) {
  await teleport(server, state, [2.5, 5, 3.5])
  if (state !== others[0]) await inject(state, 38, 'apple', 6)
  state.bot.setQuickBarSlot(2)
  assert.equal(state.respawns.length, 0, 'Standing just outside should not activate the portal')
  const positions = state.positions
  const loads = state.loads
  const peers = others.map(s => s.respawns.length)
  const move = z => {
    // Mineflayer still emits periodic position reports with physics disabled.
    state.bot.entity.position.set(2.5, 5, z)
    state.bot._client.write('position', {
      x: 2.5, y: 5, z, onGround: true,
      flags: { onGround: true, hasHorizontalCollision: false }
    })
  }
  const survival = state === others.at(-1)
  if (survival) {
    state.bot.chat('/gamemode survival')
    await until(() => state.bot.game.gameMode === 'survival', 'Survival mode did not take effect',
      () => problem(server, others))
    move(4.5)
    await sleep(850)
    assert.equal(state.respawns.length, 0, 'Survival contact must not transfer immediately')
    move(3.5)
    await sleep(300)
  }
  const touched = performance.now()
  move(4.5)
  await until(() => state.respawns.length && state.loads > loads && state.positions > positions && groundIs(state, nether),
    `${state.name}: portal contact did not transfer to Nether (${JSON.stringify(state.respawns)})`,
    () => problem(server, others))
  if (survival) assert.ok(performance.now() - touched >= 3650, 'Leaving the portal did not reset the survival dwell')
  assert.deepEqual(state.respawns, [{ key: nether.id, type: nether.id, keep: state.version === '1.16.5' ? true : 3 }])
  await sleep(150)
  assert.equal(state.connections, 1)
  assert.equal(state.bot.heldItem?.name, 'apple')
  assert.equal(state.bot.heldItem?.count, 6)
  if (state === others[0]) {
    assert.deepEqual(state.position, [0.5, 64, 0.5], 'No exit portal: expected Nether spawn fallback')
  } else {
    assert.deepEqual(state.position, [2.5, 65, 4.5], 'Expected a nearby existing Nether exit rather than spawn fallback')
  }
  assert.deepEqual(others.map(s => s.respawns.length), peers.map((n, i) => n + (others[i] === state ? 1 : 0)))
  console.log(`PASS ${state.version}: crossing the portal sends exactly one Nether Respawn, fresh terrain and retained inventory; peers do not transfer${survival ? '; survival dwell reset verified' : ''}.`)
}

async function extinguish (server, state) {
  await teleport(server, state, [2.5, 65, 2.5])
  const edge = new Vec3(1, 66, 4)
  state.bot._client.write('block_dig', { status: 0, location: edge, face: 2 })
  const interior = [2, 3].flatMap(x => [65, 66, 67].map(y => new Vec3(x, y, 4)))
  await until(() => state.bot.blockAt(edge)?.name === 'air' &&
    interior.every(p => state.bot.blockAt(p)?.name === 'air'),
  'Broken obsidian edge did not extinguish all six portal blocks', () => problem(server, [state]))
  console.log('PASS breaking an obsidian edge extinguishes every portal block.')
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
    `[threading]\ntick-threads = 2\n[world]\ndimension = "overworld"\nmultiworld = ${!multiworldOff}\npersistent = true\n`)
  server = launch()
  await until(() => server.port && server.ready, 'Portal fixture did not bind', () => problem(server))
  const states = profiles.map(p => enter(server, p))
  await until(() => states.every(s => s.connections && s.positions && s.loads && groundIs(s, overworld)),
    'One or more clients did not arrive in the Overworld', () => problem(server, states))
  if (chargeFixture) {
    await Promise.all(states.map((state, index) => assemble(server, state, overworld, index * 64)))
  } else {
    await assemble(server, states[0], overworld)
    await enterPortal(server, states[0], states)
    await assemble(server, states[0], nether)
    for (const state of states.slice(1)) await enterPortal(server, state, states)
    await extinguish(server, states[0])
  }
  await stop(server, true)
} catch (error) {
  if (server) console.error(server.lines.slice(-20).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (server && !server.done) await stop(server, false)
  await rm(root, { recursive: true, force: true })
}
