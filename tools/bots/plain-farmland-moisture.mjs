// Exercise opt-in farmland moisture near one isolated water block with real loopback clients.
// Run: MC_PLAIN_FARMLAND_MOISTURE_BINARY=/path/to/morecore node tools/bots/plain-farmland-moisture.mjs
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

const containedWaterFixture = process.env.MC_PLAIN_FARMLAND_CONTAINED_WATER === '1'
const aquaticWaterFixture = process.env.MC_PLAIN_FARMLAND_AQUATIC_WATER === '1'
const remainsWaterFixture = containedWaterFixture || aquaticWaterFixture
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-farmland-moisture-'))
const binary = process.env.MC_PLAIN_FARMLAND_MOISTURE_BINARY
  ? resolve(process.env.MC_PLAIN_FARMLAND_MOISTURE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `WetActor${index}`, level: 3 },
  { version, index, name: `WetViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nflat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water"\n' +
    'farmland-moisture-interval-ticks = 4\n' +
    (experimental ? 'experimental-farmland-moisture = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Farmland moisture fixture unexpectedly stopped') : undefined)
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
    const marker = `mcwet_${state.name}_${++state.fence}`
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
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === 'water',
      state.name + ': flat water terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 5, 4, 9.5])])
  const seam = Math.floor(x) + 1
  const wet = new Vec3(seam - 4, 3, 7)
  const dry = wet.offset(-1, 0, 0)
  const water = new Vec3(seam, 3, 7)
  assert.notEqual(wet.x >> 4, water.x >> 4, 'water must hydrate across a real chunk seam')
  const observers = [actor, viewer]
  const has = (pos, name) => observers.every(state => state.bot.blockAt(pos)?.name === name)
  const moisture = (state, pos) => Number(state.bot.blockAt(pos)?.getProperties()?.moisture)
  const bothMoisture = (pos, expected) => observers.every(state => moisture(state, pos) === expected)
  const Item = prismarineItem(actor.bot.registry)
  const provision = (itemName, slot) => {
    const item = new Item(actor.bot.registry.itemsByName[itemName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: slot })
  }
  const placeAbove = position => actor.bot._client.write('block_place', {
    hand: 0, location: position.offset(0, -1, 0), direction: 1, cursorX: 0.5,
    cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const dig = location => actor.bot._client.write('block_dig', {
    status: 0, location, face: 1, sequence: ++actor.sequence
  })

  // MoreCore is not running a fluid engine here. The isolated test world
  // starts with a flat layer of stationary level-zero source blocks. Cover
  // exactly the union of both 9×9 soil checks, leaving the single intentional
  // source. All construction uses the same real Creative packets as a client.
  const xStart = dry.x - 4
  const xEnd = wet.x + 4
  const zStart = wet.z - 4
  const zEnd = wet.z + 4
  const cells = []
  for (let cx = xStart; cx <= xEnd; cx++) {
    for (let z = zStart; z <= zEnd; z++) {
      const pos = new Vec3(cx, 3, z)
      if (!pos.equals(water)) cells.push(pos)
    }
  }
  await wait(() => cells.every(pos => has(pos, 'water')) && has(water, 'water'), 'fixture water neighborhoods not sent')
  provision('stone', 0)
  for (const [xmin, xmax] of [[xStart, xStart + 4], [xStart + 5, xEnd]]) {
    for (const [zmin, zmax] of [[zStart, zStart + 4], [zStart + 5, zEnd]]) {
      const patch = cells.filter(p => p.x >= xmin && p.x <= xmax && p.z >= zmin && p.z <= zmax)
      positionPacket(actor, [(xmin + xmax) / 2 + 0.5, 4, (zmin + zmax) / 2 + 0.5], true)
      for (const pos of patch) placeAbove(pos)
      await wait(() => patch.every(pos => has(pos, 'stone')), 'water isolation did not replicate')
    }
  }
  assert.ok(cells.every(pos => has(pos, 'stone')) && has(water, 'water'))
  positionPacket(actor, [wet.x + 2.5, 4, wet.z + 0.5], true)
  dig(wet)
  dig(dry)
  await wait(() => has(wet, 'air') && has(dry, 'air'), 'could not open soil cells in isolation patch')

  const history = observers.map(state => {
    const stages = []
    state.bot.on('blockUpdate', (old, next) => {
      if (!old || !next?.position.equals(wet) || old.name !== 'farmland' || next.name !== 'farmland') return
      const before = Number(old.getProperties().moisture)
      const after = Number(next.getProperties().moisture)
      if (before !== after) stages.push([before, after])
    })
    return stages
  })
  if (containedWaterFixture) {
    provision('stone_slab', 2)
    placeAbove(water)
    await wait(() => has(water, 'stone_slab') && observers.every(state => {
      const props = state.bot.blockAt(water)?.getProperties()
      return props?.type === 'bottom' && props?.waterlogged === true
    }), 'sole source was not contained in an actual placed bottom stone slab')
    await sendFence()
  }
  if (aquaticWaterFixture) {
    provision('seagrass', 2)
    placeAbove(water)
    await wait(() => has(water, 'seagrass'), 'sole source was not replaced by actual underwater seagrass')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual seagrass replaced sole source at radius four across the chunk seam.`)
  }
  provision('farmland', 1)
  placeAbove(wet)
  placeAbove(dry)
  await wait(() => has(wet, 'farmland') && has(dry, 'farmland'), 'farmland placement did not replicate')
  if (containedWaterFixture) console.log(`CONTROL ${actor.version}: actual isolated waterlogged stone slab at radius four across the chunk seam, farmland placed afterward.`)
  if (!enabled) {
    await sleep(900)
    assert.ok(bothMoisture(wet, 0) && bothMoisture(dry, 0) && history.every(stages => stages.length === 0),
      'default-off control unexpectedly hydrated')
    console.log(`PASS ${actor.version}: real water does not update farmland without moisture opt-in.`)
    return
  }

  await wait(() => bothMoisture(wet, 7), remainsWaterFixture ? 'radius-four contained water did not hydrate farmland across seam' :
    'radius-four water did not hydrate farmland across seam')
  assert.ok(bothMoisture(dry, 0), 'distance-five farmland was incorrectly hydrated')
  if (remainsWaterFixture) {
    dig(water)
    await wait(() => has(water, 'water') && observers.every(state =>
      Number(state.bot.blockAt(water)?.getProperties()?.level) === 0), 'contained-water block break did not release its source')
    await sendFence()
    assert.ok(bothMoisture(wet, 7), 'conversion from contained to free source dried the soil')
  }
  provision('stone', 0)
  placeAbove(water)
  await wait(() => has(water, 'stone'), 'water removal did not replicate')
  await wait(() => bothMoisture(wet, 0), 'farmland did not dry to zero after sole source removal')
  const expected = [[0, 7], ...Array.from({ length: 7 }, (_, index) => [7 - index, 6 - index])]
  for (const stages of history) assert.deepEqual(stages, expected, 'missing, skipped or duplicate moisture update')
  assert.ok(has(wet, 'farmland') && has(dry, 'farmland') && bothMoisture(dry, 0))
  console.log(`PASS ${actor.version}: cross-seam radius4 0→7; radius5 remains dry; sole source cut 7→6→5…0 without dirt conversion; observer agrees.`)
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
