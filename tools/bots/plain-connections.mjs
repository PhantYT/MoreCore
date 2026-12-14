// Exercise opt-in neighbor connections with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_CONNECTIONS_BINARY=/path/to/morecore node tools/bots/plain-connections.mjs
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

const paneGlassFixture = process.env.MC_PLAIN_PANE_GLASS_CUBES === '1'
const fencePlankFixture = process.env.MC_PLAIN_FENCE_PLANK_FACES === '1'
const paneSlabFixture = process.env.MC_PLAIN_PANE_SLAB_FACES === '1'
const paneWet = paneSlabFixture && process.env.MC_PLAIN_PANE_WET === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-connections-'))
const binary = process.env.MC_PLAIN_CONNECTIONS_BINARY
  ? resolve(process.env.MC_PLAIN_CONNECTIONS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `ConnActor${index}`, level: 3 },
  { version, index, name: `ConnViewer${index}`, level: 3 }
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
  if (experimental || paneSlabFixture) await writeFile(join(cwd, 'morecore.toml'),
    '[world]\nexperimental-neighbor-connections = true\n' +
    (paneSlabFixture && experimental ? 'experimental-pane-slab-faces = true\n' : '') +
    (paneWet ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water[level=0]"\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Neighbor fixture unexpectedly stopped') : undefined)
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
  const wait = (ready, message) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer))
  const sendFence = async (state = actor) => {
    const marker = `mcconnections_${state.name}_${++state.fence}`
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
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === (paneWet ? 'water' : 'grass_block'),
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 4, 4, 9.5])])
  const at = (dx, dz) => new Vec3(Math.floor(x) + dx, 4, 5 + dz)
  const westFence = at(0, 2)
  const eastFence = at(1, 2)
  const glass = at(0, -2)
  const colored = at(1, -2)
  const stone = at(-1, -2)
  assert.notEqual(westFence.x >> 4, eastFence.x >> 4, 'test fence must cross the actual chunk seam')
  assert.notEqual(glass.x >> 4, colored.x >> 4, 'test panes must cross the actual chunk seam')
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const block = (state, position) => state.bot.blockAt(position)
  const property = (state, position, key) => {
    const value = block(state, position)?.getProperties()?.[key]
    return value === undefined ? undefined : String(value)
  }
  const both = predicate => states.every(predicate)
  const chain = (position, east, west) => both(state => property(state, position, 'east') === String(east) &&
    property(state, position, 'west') === String(west) &&
    property(state, position, 'north') === 'false' && property(state, position, 'south') === 'false')
  const place = async (name, hotbar, position) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: hotbar })
    actor.bot._client.write('block_place', {
      hand: 0, location: position.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
    await wait(() => both(state => block(state, position)?.name === name),
      name + ' placement was not replicated to both clients')
  }
  const dig = async position => {
    actor.bot._client.write('block_dig', { status: 0, location: position, face: 1, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, position)?.name === 'air'),
      'dig did not clear expected block on both clients')
  }
  const connect = (position, east, west, label) => wait(() => chain(position, east, west), label)

  if (paneGlassFixture) {
    const pane = glass
    const westGlass = pane.offset(-1, 0, 0)
    await place('glass_pane', 0, pane)
    await place('red_stained_glass_pane', 1, colored)
    await connect(pane, enabled, false, 'initial independent cross-seam arm')
    const cubes = ['glass', 'blue_stained_glass']
    if (actor.bot.registry.itemsByName.tinted_glass) cubes.push('tinted_glass')
    for (const name of cubes) {
      await place(name, 2, westGlass)
      await sendFence()
      console.log(`CONTROL ${actor.version}: genuine ${name} cube placed beside an existing pane (flag ${enabled}).`)
      await connect(pane, enabled, enabled, 'known solid glass cube did not connect its exact pane arm')
      await dig(westGlass)
      await connect(pane, enabled, false, 'glass cube removal did not clear only its own pane arm')
      assert.ok(both(state => property(state, pane, 'waterlogged') === 'false'))
    }
    await place('oak_leaves', 2, westGlass)
    await sendFence()
    assert.ok(chain(pane, enabled, false), 'leaf cube erroneously acted as sturdy connecting glass')
    console.log(`PASS ${actor.version}: exact glass-cube additions/removals only affect the supported pane side (flag ${enabled}).`)
    return
  }
  if (paneSlabFixture) {
    const pane = glass.offset(0, paneWet ? -1 : 0, 0)
    const other = pane.offset(1, 0, 0)
    const slab = pane.offset(-1, 0, 0)
    const material = 'stone_slab'
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const intact = () => prop(pane, 'waterlogged', paneWet) &&
      both(state => block(state, pane)?.name === 'blue_stained_glass_pane')
    await place('blue_stained_glass_pane', 0, pane)
    await place('glass_pane', 1, other)
    await connect(pane, true, false, 'ordinary cross-seam pane arm no longer works')
    assert.ok(intact())
    await place(material, 2, slab)
    await wait(() => prop(slab, 'type', 'bottom'), 'expected partial slab fixture')
    await sendFence()
    assert.ok(chain(pane, true, false) && intact(), 'partial slab provided a full face or changed pane state')
    await place(material, 2, slab)
    await wait(() => prop(slab, 'type', 'double') && prop(slab, 'waterlogged', false), 'slab did not merge dry')
    if (enabled) {
      await connect(pane, true, true, 'dry double slab did not add its own pane arm')
    } else {
      await sendFence()
      assert.ok(chain(pane, true, false), 'neighbor opt-in alone unexpectedly added slab face')
    }
    assert.ok(intact())
    await dig(slab)
    await connect(pane, true, false, 'removing double slab did not clear just its own side')
    assert.ok(intact())
    console.log(`PASS ${actor.version}: ${enabled ? 'double slab connects then clears only its side' : 'slab connections remain separately disabled'}; ${paneWet ? 'wet' : 'dry'} pane state preserved.`)
    return
  }
  if (fencePlankFixture) {
    const capName = actor.legacy ? 'crimson_planks' : actor.version === '1.21.4' ? 'bamboo_planks' : 'pale_oak_planks'
    for (const fence of ['oak_fence', 'nether_brick_fence']) {
      await place(fence, 0, westFence)
      await connect(westFence, false, false, 'isolated fence has unexpected arms')
      await place('oak_slab', 1, eastFence)
      await connect(westFence, false, false, 'partial wooden face provided a fence arm')
      await dig(eastFence)
      await place(capName, 1, eastFence)
      await connect(westFence, enabled, false, 'full plank face did not update across the seam')
      assert.ok(both(state => block(state, eastFence)?.name === capName), 'fence update changed the plank')
      await dig(eastFence)
      await connect(westFence, false, false, 'plank removal failed to clear the fence arm across the seam')
      await dig(westFence)
    }
    console.log(`PASS ${actor.version}: actual ${capName} on the opposite chunk joins both fence types only with opt-in ${enabled}.`)
    return
  }
  const ground = actor.legacy ? { onGround: true } :
    { flags: { onGround: true, hasHorizontalCollision: false } }
  actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
  await place('oak_fence', 0, westFence)
  await connect(westFence, false, false, 'isolated fence has unexpected arms')
  await place('oak_fence', 0, eastFence)
  await connect(westFence, enabled, false, 'west fence east arm mismatch')
  await connect(eastFence, false, enabled, 'east fence west arm mismatch')
  await dig(eastFence)
  await connect(westFence, false, false, 'west fence remains connected after removal')
  await place('crimson_fence', 0, eastFence)
  await connect(westFence, enabled, false, 'oak fence must join crimson fence across seam')
  await connect(eastFence, false, enabled, 'crimson fence must join oak fence in reverse')
  await dig(eastFence)
  await place('nether_brick_fence', 0, eastFence)
  await connect(westFence, false, false, 'wooden fence must not join Nether brick')
  await connect(eastFence, false, false, 'Nether brick must not join wooden fence')
  await dig(eastFence)
  await place('crimson_fence_gate', 0, eastFence)
  await wait(() => both(state => property(state, eastFence, 'facing') === 'south'), 'expected the gate hinge axis to be X')
  await connect(westFence, enabled, false, 'perpendicular crimson gate must connect to wood')
  await dig(eastFence)
  await place('oak_slab', 0, eastFence)
  await wait(() => both(state => property(state, eastFence, 'type') === 'bottom'), 'expected partial slab fixture')
  await connect(westFence, false, false, 'partial slab must not provide a full fence face')
  await place('oak_slab', 0, eastFence)
  await wait(() => both(state => property(state, eastFence, 'type') === 'double'), 'expected double-slab fixture')
  await connect(westFence, enabled, false, 'double slab must provide a full fence face')
  await dig(eastFence)
  await connect(westFence, false, false, 'removing full slab clears the fence arm')

  await place('glass_pane', 1, glass)
  await place('red_stained_glass_pane', 2, colored)
  await connect(glass, enabled, false, 'colorless glass pane does not match expected east connection')
  await connect(colored, false, enabled, 'colored glass pane does not match expected west connection')
  await place('stone', 3, stone)
  await connect(glass, enabled, enabled, 'pane must connect independently to solid stone and glass')
  await dig(stone)
  await connect(glass, enabled, false, 'removing stone should clear only the west arm')
  await dig(glass)
  await connect(colored, false, false, 'colored pane remains connected after removal')
  await place('iron_bars', 1, glass)
  await connect(glass, enabled, false, 'iron bars must join stained panes across a loaded chunk seam')
  await connect(colored, false, enabled, 'stained pane must reciprocate the bar connection')
  await place('brick_wall', 3, stone)
  await connect(glass, enabled, enabled, 'iron bars must also join the brick wall')
  await wait(() => both(state => property(state, stone, 'east') === (enabled ? 'low' : 'none')),
    'brick wall must reciprocate its iron-bars connection')
  await dig(glass)
  await connect(colored, false, false, 'removing bars must clear the pane arm')
  await wait(() => both(state => property(state, stone, 'east') === 'none'),
    'removing bars must clear the brick wall arm')
  await place('glass_pane', 1, glass)
  await connect(glass, enabled, enabled, 'clear pane must join both brick wall and stained pane')
  await wait(() => both(state => property(state, stone, 'east') === (enabled ? 'low' : 'none')),
    'brick wall must join a clear pane too')
  if (actor.version === '1.21.11') {
    await dig(glass)
    await place('copper_bars', 1, glass)
    await connect(glass, enabled, enabled, 'copper bars must join both brick wall and stained pane')
    await connect(colored, false, enabled, 'stained pane must reciprocate copper bars')
    await wait(() => both(state => property(state, stone, 'east') === (enabled ? 'low' : 'none')),
      'brick wall must reciprocate copper bars')
    await dig(colored)
    await connect(glass, false, enabled, 'removing the pane must clear only the copper bars east arm')
    await place('waxed_oxidized_copper_bars', 2, colored)
    await connect(glass, enabled, enabled, 'ordinary copper bars must join oxidized waxed bars')
    await connect(colored, false, enabled, 'oxidized waxed bars must reciprocate copper bars')
    await dig(glass)
    await connect(colored, false, false, 'removing copper bars must clear the waxed bars arm')
    await wait(() => both(state => property(state, stone, 'east') === 'none'),
      'removing copper bars must clear brick wall arm')
    console.log(`PASS ${actor.version}: copper bars pair with glass, masonry and waxed copper across the chunk seam (neighbor flag ${enabled}).`)
  }
  console.log(`PASS ${actor.version}: ${enabled
    ? 'fences, panes, iron bars and masonry walls connect/disconnect across loaded chunks for both viewers'
    : 'disabled experiment leaves fence/pane defaults without neighbor updates'}.`)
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
