// Exercise opt-in neighbor stair and wall shapes with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_SHAPES_BINARY=/path/to/morecore node tools/bots/plain-shapes.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-shapes-'))
const binary = process.env.MC_PLAIN_SHAPES_BINARY
  ? resolve(process.env.MC_PLAIN_SHAPES_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const paleCarpetPairWallFixture = process.env.MC_PLAIN_PALE_MOSS_PAIR_WALL === '1'
const paleCarpetMealFixture = paleCarpetPairWallFixture || process.env.MC_PLAIN_PALE_MOSS_CARPET_MEAL === '1'
const paleCarpetWallFixture = process.env.MC_PLAIN_PALE_MOSS_CARPET_WALL === '1'
const paleCarpetFixture = paleCarpetMealFixture || paleCarpetWallFixture || process.env.MC_PLAIN_PALE_MOSS_CARPET === '1'
const fullLanterns = process.env.MC_PLAIN_FULL_LANTERN_PLACEMENT === '1'
const wetDripstoneFloor = process.env.MC_PLAIN_WET_DRIPSTONE_FLOOR === '1'
const dripstoneLoss = process.env.MC_PLAIN_DRIPSTONE_FLOOR_LOSS === '1'
const dryStalactiteLoss = process.env.MC_PLAIN_STALACTITE_SUPPORT_LOSS === '1'
const dripstoneSupport = dryStalactiteLoss || dripstoneLoss || process.env.MC_PLAIN_DRIPSTONE_SUPPORT === '1'
const woodenButtonSupport = process.env.MC_PLAIN_WOODEN_BUTTON_SUPPORT === '1'
const torchCobblestoneFloor = process.env.MC_PLAIN_TORCH_COBBLESTONE_FLOOR === '1'
const bannerMossyCobblestoneFloor = process.env.MC_PLAIN_BANNER_MOSSY_COBBLESTONE_FLOOR === '1'
const bannerCobblestoneFloor = process.env.MC_PLAIN_BANNER_COBBLESTONE_FLOOR === '1'
const bannerDoubleSlabFloor = process.env.MC_PLAIN_BANNER_DOUBLE_SLAB_FLOOR === '1'
const wetLichenSupport = process.env.MC_PLAIN_WET_LICHEN_SUPPORT === '1'
const wallBellSlabGain = process.env.MC_PLAIN_WALL_BELL_SLAB_GAIN === '1'
const snowTaggedFloor = process.env.MC_PLAIN_SNOW_TAGGED_COLUMN === '1'
const snowSupport = snowTaggedFloor || process.env.MC_PLAIN_SNOW_SUPPORT === '1'
const candleSupport = process.env.MC_PLAIN_CANDLE_SUPPORT === '1'
const cakeSlabFloor = process.env.MC_PLAIN_CAKE_SLAB_FLOOR === '1'
const torchHarvest = process.env.MC_PLAIN_TORCH_HARVEST === '1'
const flowerHarvest = process.env.MC_PLAIN_FLOWER_HARVEST === '1'
const fungusHarvest = process.env.MC_PLAIN_FUNGUS_HARVEST === '1'
const rootsHarvest = process.env.MC_PLAIN_NETHER_ROOTS_HARVEST === '1'
const pickleHarvest = process.env.MC_PLAIN_SEA_PICKLE_HARVEST === '1'
const tallFlowerHarvest = process.env.MC_PLAIN_TALL_FLOWER_HARVEST === '1'
const selectedHarvests = [torchHarvest, flowerHarvest, fungusHarvest, rootsHarvest, pickleHarvest, tallFlowerHarvest].filter(Boolean).length
if (selectedHarvests + Number(paleCarpetFixture) + Number(fullLanterns) + Number(dripstoneSupport) + Number(wetDripstoneFloor) + Number(candleSupport) + Number(snowSupport) + Number(woodenButtonSupport) + Number(wetLichenSupport) + Number(wallBellSlabGain) + Number(cakeSlabFloor) + Number(bannerDoubleSlabFloor) + Number(bannerCobblestoneFloor) + Number(bannerMossyCobblestoneFloor) + Number(torchCobblestoneFloor) > 1) throw new Error('select one special fixture at a time')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `ShapeActor${index}`, level: 3 },
  { version, index, name: `ShapeViewer${index}`, level: 3 }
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
  if (experimental || wetDripstoneFloor || torchHarvest || pickleHarvest || tallFlowerHarvest || wetLichenSupport || cakeSlabFloor) await writeFile(join(cwd, 'morecore.toml'), '[world]\n' +
    (experimental ? 'experimental-neighbor-connections = true\nexperimental-crop-soil = true\n' : '') +
    (selectedHarvests ? 'experimental-ground-items = true\n' : '') +
    (paleCarpetMealFixture && experimental ? 'experimental-crop-fertilization = true\n' : '') +
    (cakeSlabFloor ? 'experimental-block-use = true\n' : '') +
    (torchHarvest && experimental ? 'experimental-torch-harvest = true\n' : '') +
    (flowerHarvest && experimental ? 'experimental-small-flower-harvest = true\n' : '') +
    (fungusHarvest && experimental ? 'experimental-fungus-harvest = true\n' : '') +
    (rootsHarvest && experimental ? 'experimental-nether-roots-harvest = true\n' : '') +
    (wetDripstoneFloor ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:stone,minecraft:water"\n' : '') +
    ((pickleHarvest || wetLichenSupport) ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water"\n' : '') +
    (pickleHarvest && experimental ? 'experimental-sea-pickle-harvest = true\n' : '') +
    (tallFlowerHarvest && experimental ? 'experimental-tall-flower-harvest = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Shape fixture unexpectedly stopped') : undefined)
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
  const floorY = wetDripstoneFloor ? 5 : 4
  const anchor = [x, floorY, 5.5]
  const wait = (ready, message) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer))
  const sendFence = async (state = actor) => {
    const marker = `mcshapes_${state.name}_${++state.fence}`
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
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === ((pickleHarvest || wetLichenSupport || wetDripstoneFloor) ? 'water' : 'grass_block'),
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 3, floorY, 9.5])])
  const at = (dx, dz) => new Vec3(Math.floor(x) + dx, floorY, 5 + dz)
  const steps = at(0, 2)
  const front = steps.offset(0, 0, 1)
  const back = steps.offset(0, 0, -1)
  const center = at(0, -2)
  const west = center.offset(-1, 0, 0)
  const east = center.offset(1, 0, 0)
  const cap = center.offset(0, 1, 0)
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const block = (state, position) => state.bot.blockAt(position)
  const matches = (position, expected) => states.every(state => {
    const properties = block(state, position)?.getProperties()
    return properties && Object.entries(expected).every(([key, value]) => String(properties[key]) === String(value))
  })
  const checkProps = async (position, expected, message) => {
    try {
      await wait(() => matches(position, expected), message)
    } catch (error) {
      const observed = states.map(state => block(state, position)?.getProperties())
      throw new Error(`${error.message}; expected ${JSON.stringify(expected)}, observed ${JSON.stringify(observed)}`, { cause: error })
    }
  }
  const place = async (name, hotbar, position, yaw = 0) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: hotbar })
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw, pitch: 0, ...ground })
    actor.bot._client.write('block_place', {
      hand: 0, location: position.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
    await wait(() => states.every(state => block(state, position)?.name === name),
      name + ' placement was not replicated to both clients')
  }
  const dig = async position => {
    actor.bot._client.write('block_dig', { status: 0, location: position, face: 1, sequence: ++actor.sequence })
    await wait(() => states.every(state => block(state, position)?.name === 'air'),
      'dig did not clear expected block on both clients')
  }
  const stairShape = (shape, label) => checkProps(steps, {
    facing: 'south', half: 'bottom', shape, waterlogged: false
  }, label)

  const ladder = (support, direction, name = 'ladder') => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 39, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: 3 })
    actor.bot._client.write('block_place', {
      hand: 0, location: support, direction, cursorX: 0.5, cursorY: 0.5,
      cursorZ: direction === 3 ? 1 : direction === 2 ? 0 : 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
  }
  const chainItem = actor.bot.registry.itemsByName.iron_chain ? 'iron_chain' : 'chain'
  if (torchCobblestoneFloor) {
    const have = (pos, name) => states.every(client => block(client, pos)?.name === name)
    const fixtures = [
      { floor: at(0, 2), name: 'torch' },
      { floor: at(1, 2), name: 'soul_torch' }
    ]
    const unrelated = at(2, 2)
    for (const { floor, name } of fixtures) {
      await place('cobblestone', 0, floor)
      ladder(floor, 1, name)
      await wait(() => have(floor.offset(0, 1, 0), name), `${name} did not attach to cobblestone`)
    }
    await place('cobblestone', 0, unrelated)
    await dig(unrelated)
    await sendFence()
    assert.ok(fixtures.every(({ floor, name }) => have(floor.offset(0, 1, 0), name)),
      'unrelated lateral break detached a standing torch')
    for (const { floor, name } of fixtures) {
      await dig(floor)
      await sendFence()
      await wait(() => have(floor.offset(0, 1, 0), enabled ? 'air' : name),
        `${name} support loss did not honor the neighbor opt-in`)
    }
    console.log(`PASS ${actor.version}: direct cobblestone floor for standing torches (neighbor flag ${enabled}).`)
    return
  }
  if (bannerDoubleSlabFloor || bannerCobblestoneFloor || bannerMossyCobblestoneFloor) {
    const floor = at(0, 2)
    const banner = floor.offset(0, 1, 0)
    const laterally = at(1, 2)
    const have = (pos, name) => states.every(client => block(client, pos)?.name === name)
    const material = bannerMossyCobblestoneFloor ? 'mossy_cobblestone' : bannerCobblestoneFloor ? 'cobblestone' : 'double slab'
    if (bannerCobblestoneFloor || bannerMossyCobblestoneFloor) {
      await place(material, 0, floor)
    } else {
      await place('stone_slab', 0, floor)
      ladder(floor, 1, 'stone_slab')
      await checkProps(floor, { type: 'double', waterlogged: false }, 'actual dry double stone slab did not form')
    }
    await place('white_banner', 1, banner)
    const rotation = block(actor, banner).getProperties().rotation
    await checkProps(banner, { rotation }, 'standing banner rotation did not replicate')
    await place('stone', 0, laterally)
    await dig(laterally)
    await sendFence()
    assert.ok(have(banner, 'white_banner'), 'unrelated lateral break detached the standing banner')
    await dig(floor)
    await sendFence()
    await wait(() => have(banner, enabled ? 'air' : 'white_banner'),
      'direct banner support loss did not honor the neighbor opt-in')
    if (!enabled) await checkProps(banner, { rotation }, 'default-off changed the banner rotation')
    console.log(`PASS ${actor.version}: actual ${material} beneath a standing banner broke with neighbor flag ${enabled}.`)
    return
  }

  if (fullLanterns) {
    const pillar = at(0, 2)
    const clicked = pillar.offset(0, 1, 0)
    const target = clicked.offset(1, 0, 0)
    const have = (pos, name) => states.every(client => block(client, pos)?.name === name)
    const checkOpen = () => have(target.offset(0, -1, 0), 'air') && have(target.offset(0, 1, 0), 'air')
    await place('stone', 0, pillar)
    await place('stone', 0, clicked)
    assert.ok(checkOpen(), 'need empty floor and ceiling at east-face placement')
    const onFace = name => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 39, item: Item.toNotch(item) })
      actor.bot._client.write('held_item_slot', { slotId: 3 })
      actor.bot._client.write('block_place', {
        hand: 0, location: clicked, direction: 5, cursorX: 1, cursorY: 0.5, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
      })
    }
    for (const name of ['lantern', 'soul_lantern']) {
      onFace(name)
      await sendFence()
      assert.ok(have(target, 'air'), `${name} accepted a side without a vertical mount`)
    }
    for (const name of ['sea_lantern', 'jack_o_lantern']) {
      onFace(name)
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual east-face use of ${name} with empty floor and ceiling.`)
      await wait(() => have(target, name) && checkOpen(), `${name} was incorrectly treated as hangable`)
      if (name === 'jack_o_lantern') await checkProps(target, { facing: 'north' }, 'pumpkin lost its usual facing')
      await dig(target)
    }
    console.log(`PASS ${actor.version}: full lantern blocks place from the side; actual lanterns still need vertical support.`)
    return
  }
  if (paleCarpetFixture) {
    const floor = at(-2, 2)
    const target = floor.offset(0, 1, 0)
    const side = floor.offset(0, 0, 1)
    const have = (pos, type) => states.every(client => block(client, pos)?.name === type)
    const available = !!actor.bot.registry.itemsByName.pale_moss_carpet
    if (!available) {
      assert.equal(actor.version, '1.16.5')
      await place('stone', 0, floor)
      await place('white_carpet', 1, target)
      assert.ok(have(target, 'white_carpet'))
      await dig(floor)
      await wait(() => have(target, enabled ? 'air' : 'white_carpet'), 'legacy wool carpet control changed')
      console.log('PASS 1.16.5: actual wool floor carpet is unchanged by the modern pale-moss scope.')
      return
    }
    const props = { bottom: true, north: 'none', south: 'none', east: 'none', west: 'none' }
    if (paleCarpetMealFixture) {
      const wall = target.offset(0, 0, 1)
      const upperWall = wall.offset(0, 1, 0)
      const cap = target.offset(0, 1, 0)
      for (const pos of [floor, wall.offset(0, -1, 0), wall, upperWall]) await place('stone', 0, pos)
      await place('pale_moss_carpet', 1, target)
      positionPacket(actor, [target.x + 0.5, target.y + 2.0, target.z + 0.5], false)
      await sendFence()
      assert.ok(have(cap, 'air') && have(upperWall, 'stone'), 'actual known second wall and air cap missing')
      const meal = () => ladder(target, 1, 'bone_meal')
      meal()
      console.log(`CONTROL ${actor.version}: actual bone meal used on a pale moss base beside two stone rows (flag ${enabled}).`)
      await sendFence()
      if (!enabled) {
        assert.ok(have(cap, 'air') && matches(target, props), 'disabled fertilizer created a moss topper')
      } else {
        const pair = async () => {
          await checkProps(target, { ...props, south: 'tall' }, 'fertilizer did not promote the south side')
          await checkProps(cap, { ...props, bottom: false, south: 'low' }, 'matching upper sprig did not form')
          assert.ok(have(cap.offset(0, 1, 0), 'air'))
        }
        await pair()
        if (paleCarpetPairWallFixture) {
          await dig(upperWall)
          await checkProps(target, { ...props, south: 'low' }, 'upper wall removal did not shorten the base side')
          await wait(() => have(cap, 'air'), 'upper wall removal did not retire the last sprig')
          assert.ok(have(wall, 'stone') && have(floor, 'stone'))
          console.log(`PASS ${actor.version}: direct wall loss retires exact pale moss sprig without damaging its base.`)
          return
        }
        await dig(cap)
        await checkProps(target, { ...props, south: 'low' }, 'removing exact topper did not restore base side')
        meal()
        await pair()
        positionPacket(actor, anchor, true)
        await sendFence()
        await dig(floor)
        await wait(() => have(target, 'air') && have(cap, 'air'), 'removing actual floor did not retire the matching pair')
        assert.ok(have(wall, 'stone') && have(upperWall, 'stone'))
      }
      console.log(`PASS ${actor.version}: bone meal makes only one supported topper and exact breaks clean up (flag ${enabled}).`)
      return
    }
    if (paleCarpetWallFixture) {
      const north = target.offset(0, 0, -1)
      const south = target.offset(0, 0, 1)
      const cap = target.offset(0, 1, 0)
      for (const pos of [floor, north.offset(0, -1, 0), south.offset(0, -1, 0)]) await place('stone', 0, pos)
      await place('stone', 0, north)
      await place('pale_moss_carpet', 1, target)
      console.log(`CONTROL ${actor.version}: actual pale moss base placed next to a known north stone wall (flag ${enabled}).`)
      const exact = (n, s) => checkProps(target, { ...props, north: enabled && n ? 'low' : 'none',
        south: enabled && s ? 'low' : 'none' }, 'stone contact did not match low sides')
      await exact(true, false)
      await place('stone', 0, south)
      await exact(true, true)
      await dig(north)
      await exact(false, true)
      assert.ok(have(cap, 'air'), 'bounded low-sided carpet spawned an upper block')
      await dig(floor)
      await wait(() => have(target, enabled ? 'air' : 'pale_moss_carpet'),
        'direct floor break left a low-sided pale moss base')
      assert.ok(have(south, 'stone') && have(cap, 'air'), 'support edit changed wall or cap')
      console.log(`PASS ${actor.version}: low pale moss sides track exact stone and leave with their base (flag ${enabled}).`)
      return
    }
    await place('stone', 0, side)
    for (const support of ['stone', 'stone_slab']) {
      await place(support, 0, floor)
      if (support === 'stone_slab') await checkProps(floor, { type: 'bottom' }, 'actual bottom slab missing')
      await place('pale_moss_carpet', 1, target)
      await checkProps(target, props, 'real pale moss floor base missing')
      if (support === 'stone') {
        await dig(side)
        await sendFence()
        assert.ok(have(target, 'pale_moss_carpet') && matches(target, props),
          'unrelated lateral break removed the plain carpet')
      }
      console.log(`CONTROL ${actor.version}: actual undecorated pale moss carpet on ${support} (flag ${enabled}).`)
      await dig(floor)
      await wait(() => enabled ? have(target, 'air') : have(target, 'pale_moss_carpet') && matches(target, props),
        'direct plain carpet floor loss did not honor neighbor opt-in')
      if (!enabled) await dig(target)
    }
    console.log(`PASS ${actor.version}: flat pale moss carpet reacts only to its actual floor loss (flag ${enabled}).`)
    return
  }
  if (wetDripstoneFloor) {
    const target = at(-2, 2).offset(0, -1, 0)
    const floor = target.offset(0, -1, 0)
    const have = (pos, type) => states.every(client => block(client, pos)?.name === type)
    assert.ok(have(target, 'water') && matches(target, { level: 0 }) && have(floor, 'stone'),
      'exact seeded source and stone backing were not visible')
    if (actor.legacy) {
      assert.equal(actor.bot.registry.itemsByName.pointed_dripstone, undefined)
      console.log('PASS 1.16.5: seeded source and backing unchanged; pointed dripstone is unavailable.')
      return
    }
    ladder(floor, 1, 'pointed_dripstone')
    const props = { vertical_direction: 'up', thickness: 'tip', waterlogged: true }
    await checkProps(target, props, 'real wet upright tip did not settle')
    assert.ok(have(target, 'pointed_dripstone'), 'real wet upright tip was not replicated')
    await dig(floor)
    await wait(() => have(floor, 'air'), 'real supporting stone was not broken')
    console.log(`CONTROL ${actor.version}: actual wet tip placed and floor broken (flag ${enabled}).`)
    await sendFence()
    await wait(() => enabled ? have(target, 'water') && matches(target, { level: 0 })
      : have(target, 'pointed_dripstone') && matches(target, props),
    'isolated wet tip did not leave the expected exact cell state')
    console.log(`PASS ${actor.version}: water under one isolated upright tip follows opt-in (${enabled}).`)
    return
  }
  if (dripstoneSupport) {
    if (actor.legacy) {
      assert.equal(actor.bot.registry.itemsByName.pointed_dripstone, undefined)
      console.log(`PASS ${actor.version}: pointed dripstone is not registered.`)
      return
    }
    const root = at(0, 2)
    const lower = root.offset(0, 1, 0)
    const upper = at(2, 1)
    const scaffold = upper.offset(0, 1, 0)
    const assertAir = pos => states.every(client => block(client, pos)?.name === 'air')
    await place('stone', 0, root)
    ladder(root, 1, 'oak_slab')
    await checkProps(lower, { type: 'bottom' }, 'bottom slab fixture')
    await dig(root)
    ladder(lower, 0, 'pointed_dripstone')
    await checkProps(root, { vertical_direction: 'down', thickness: 'tip', waterlogged: false },
      'dripstone refused the full bottom-slab underside')
    if (dryStalactiteLoss) {
      const decoy = lower.offset(0, 0, 1)
      const foot = root.offset(0, 0, 1)
      await place('stone', 0, foot)
      await place('stone', 0, decoy)
      await dig(decoy)
      await sendFence()
      await checkProps(root, { vertical_direction: 'down', thickness: 'tip', waterlogged: false },
        'adjacent ceiling edit removed hanging tip')
      console.log(`CONTROL ${actor.version}: actual dry hanging tip below a known slab ceiling (flag ${enabled}).`)
      await dig(lower)
      await sendFence()
      await wait(() => states.every(client => block(client, root)?.name ===
        (enabled ? 'air' : 'pointed_dripstone')), 'direct ceiling break did not retire exactly its isolated dry tip')
      assert.ok(states.every(client => block(client, foot)?.name === 'stone'))
      console.log(`PASS ${actor.version}: direct ceiling break retires only the isolated dry hanging tip (flag ${enabled}).`)
      return
    }
    if (!dripstoneLoss) {
      ladder(lower, 1, 'pointed_dripstone')
      await sendFence()
      console.log(`CONTROL ${actor.version}: hanging tip accepted on exact bottom-slab underside; checking its upper face.`)
      assert.ok(assertAir(lower.offset(0, 1, 0)), 'dripstone accepted a recess on a bottom slab')
    }

    await place('stone', 0, upper)
    await place('stone', 0, scaffold)
    await dig(upper)
    ladder(scaffold, 0, 'oak_slab')
    await checkProps(upper, { type: 'top' }, 'top slab fixture')
    await dig(scaffold)
    ladder(upper, 1, 'pointed_dripstone')
    await checkProps(scaffold, { vertical_direction: 'up', thickness: 'tip', waterlogged: false },
      'dripstone refused the full top-slab upper face')
    if (dripstoneLoss) {
      const have = (pos, name) => states.every(client => block(client, pos)?.name === name)
      const side = upper.offset(0, 0, 1)
      await place('stone', 0, side)
      await dig(side)
      await sendFence()
      assert.ok(have(scaffold, 'pointed_dripstone'), 'side break removed a dry tip')
      console.log(`CONTROL ${actor.version}: native dry tip visibly stood on a top slab before its Creative floor break.`)
      await dig(upper)
      await sendFence()
      await wait(() => have(scaffold, enabled ? 'air' : 'pointed_dripstone'),
        'dry standing dripstone reacted incorrectly to known floor loss')
      assert.ok(have(root, 'pointed_dripstone'), 'independent hanging tip changed')
      console.log(`PASS ${actor.version}: isolated upright floor loss (flag ${enabled}), side and hanging controls unchanged.`)
      return
    }
    const chain = at(-2, 1)
    await place(chainItem, 0, chain)
    await checkProps(chain, { axis: 'y' }, 'vertical chain fixture')
    ladder(chain, 1, 'pointed_dripstone')
    await sendFence()
    assert.ok(assertAir(chain.offset(0, 1, 0)), 'dripstone accepted a chain center without a full face')
    console.log(`PASS ${actor.version}: both full slab faces support isolated tips, recessed face and chain refuse.`)
    return
  }
  const checkCandles = async (floor, decoy) => {
    if (!actor.bot.registry.itemsByName.light_blue_candle) {
      assert.equal(actor.version, '1.16.5', 'expected candles in both modern clients')
      return
    }
    const candle = floor.offset(0, 1, 0)
    await place('oak_slab', 0, floor)
    await checkProps(floor, { type: 'bottom' }, 'partial candle floor fixture')
    ladder(floor, 1, 'light_blue_candle')
    await sendFence()
    assert.ok(states.every(client => block(client, candle)?.name === 'air'),
      'bottom slab incorrectly supported a candle')
    await dig(floor)
    await place(chainItem, 0, floor)
    await checkProps(floor, { axis: 'y' }, 'vertical candle support fixture')
    ladder(floor, 1, 'light_blue_candle')
    await wait(() => states.every(client => block(client, candle)?.name === 'light_blue_candle'),
      'vertical chain center did not support a candle')
    await checkProps(candle, { candles: 1, lit: false, waterlogged: false }, 'initial candle')
    ladder(candle, 1, 'light_blue_candle')
    await checkProps(candle, { candles: 2, lit: false, waterlogged: false }, 'second candle on a live support')
    await place('stone', 0, decoy)
    await dig(decoy)
    await sendFence()
    await checkProps(candle, { candles: 2, lit: false, waterlogged: false }, 'wrong support changed candle')
    await dig(floor)
    await sendFence()
    if (enabled) {
      assert.ok(states.every(client => block(client, candle)?.name === 'air'),
        'direct centered support break did not remove the dry candles for both clients')
    } else {
      ladder(candle, 1, 'light_blue_candle')
      await sendFence()
      await checkProps(candle, { candles: 2, lit: false, waterlogged: false },
        'default support break changed existing candles or allowed unsupported stacking')
      await dig(candle)
    }
    console.log(`PASS ${actor.version}: direct candle support break (opt-in ${enabled}), side break ignored.`)
  }
  if (candleSupport) {
    await place('stone', 0, at(-3, 1))
    await checkCandles(at(-3, 0), at(-3, 1).offset(0, 1, 0))
    return
  }

  if (wallBellSlabGain) {
    const target = at(0, 2)
    const backing = target.offset(-1, 0, 0)
    const newWall = target.offset(1, 0, 0)
    await place('stone', 0, backing)
    ladder(backing, 5, 'bell')
    await checkProps(target, { attachment: 'single_wall', facing: 'west', powered: false }, 'initial single-backed bell')
    await place('stone_slab', 0, newWall)
    await checkProps(newWall, { type: 'bottom' }, 'actual opposite partial slab first')
    await sendFence()
    await checkProps(target, { attachment: 'single_wall', facing: 'west', powered: false },
      'partial opposite side incorrectly attached wall bell')
    ladder(newWall, 1, 'stone_slab')
    await checkProps(newWall, { type: 'double' }, 'actual opposite slab merge')
    console.log(`CONTROL ${actor.version}: actual adjacent double slab formed beside a single west-backed bell (flag ${enabled}).`)
    await checkProps(target, { attachment: enabled ? 'double_wall' : 'single_wall', facing: 'west', powered: false },
      'opposite full slab did not add support according to opt-in')
    await dig(newWall)
    await checkProps(target, { attachment: 'single_wall', facing: 'west', powered: false },
      'removing the newly added slab did not restore the original backing')
    console.log(`PASS ${actor.version}: merged slab becomes second bell support only when opted in (${enabled}).`)
    return
  }

  if (wetLichenSupport) {
    const target = at(0, 2).offset(0, -1, 0)
    const west = target.offset(-1, 0, 0)
    const east = target.offset(1, 0, 0)
    const have = (pos, type) => states.every(client => block(client, pos)?.name === type)
    assert.ok(have(target, 'water') && matches(target, { level: 0 }), 'initial source must be exact')
    if (actor.legacy) {
      assert.ok(!actor.bot.registry.itemsByName.glow_lichen, 'later lichen is not a legacy item')
      console.log(`PASS ${actor.version}: original free source unchanged; lichen unavailable.`)
      return
    }
    await place('stone', 0, west)
    await place('stone', 0, east)
    ladder(west, 5, 'glow_lichen')
    await wait(() => have(target, 'glow_lichen'), 'native first glow lichen face did not attach')
    await checkProps(target, { west: true, east: false, waterlogged: true }, 'first wet glow lichen face')
    ladder(east, 4, 'glow_lichen')
    await checkProps(target, { west: true, east: true, waterlogged: true }, 'second wet glow lichen face')
    await dig(west)
    console.log(`CONTROL ${actor.version}: actual west backing removed from two wet native lichen faces (flag ${enabled}).`)
    await checkProps(target, { west: !enabled, east: true, waterlogged: true }, 'wet lichen did not peel only its lost face')
    await dig(east)
    await sendFence()
    assert.ok(enabled ? have(target, 'water') && matches(target, { level: 0 })
      : have(target, 'glow_lichen') && matches(target, { waterlogged: true, west: true, east: true }),
    'last wet glow lichen face did not restore its exact contained source')
    console.log(`PASS ${actor.version}: wet lichen backing loss uses one-face update and last source release only when enabled (${enabled}).`)
    return
  }

  if (woodenButtonSupport) {
    const floor = at(-1, 2)
    const decoy = at(0, 2)
    const button = floor.offset(0, 1, 0)
    const name = actor.legacy ? 'spruce_button' : 'cherry_button'
    const have = (pos, type) => states.every(client => block(client, pos)?.name === type)
    await place('stone', 0, floor)
    await place('stone', 1, decoy)
    ladder(floor, 1, name)
    await wait(() => have(button, name), 'real wooden button did not attach above stone')
    await checkProps(button, { face: 'floor', powered: false }, 'wooden button was not inactive')
    await dig(decoy)
    await sendFence()
    assert.ok(have(button, name), 'lateral stone removal detached a floor button')
    await dig(floor)
    await sendFence()
    assert.ok(have(floor, 'air'), 'actual button support did not break')
    console.log(`CONTROL ${actor.version}: direct stone support removed from inactive ${name} (flag ${enabled}).`)
    assert.ok(have(button, enabled ? 'air' : name), 'wooden button did not follow direct support opt-in')
    console.log(`PASS ${actor.version}: inactive ${name} only detaches on confirmed backing loss (flag ${enabled}).`)
    return
  }

  if (cakeSlabFloor) {
    const floor = at(0, 2).offset(0, -1, 0)
    const cake = floor.offset(0, 1, 0)
    const lateral = cake.offset(1, 0, 0)
    const have = (pos, name) => states.every(client => block(client, pos)?.name === name)
    await dig(floor)
    await place('stone_slab', 0, floor)
    await checkProps(floor, { type: 'bottom', waterlogged: false }, 'expected exact lower dry stone slab')
    await place('cake', 1, cake)
    await checkProps(cake, { bites: 0 }, 'actual cake on lower slab was incomplete')
    const modern = Boolean(actor.bot.registry.itemsByName.red_candle)
    const name = modern ? 'red_candle_cake' : 'cake'
    if (modern) {
      ladder(cake, 1, 'red_candle')
      await wait(() => have(cake, name), 'real candle did not decorate native cake')
      await checkProps(cake, { lit: false }, 'decorated cake did not retain unlit state')
    }
    await place('stone', 0, lateral)
    await dig(lateral)
    await sendFence()
    assert.ok(have(cake, name), 'unrelated lateral break detached cake')
    await dig(floor)
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual lower stone slab removed beneath previously replicated ${name}.`)
    await wait(() => have(cake, enabled ? 'air' : name), 'cake on a real lower stone slab did not obey the exact support-loss setting')
    console.log(`PASS ${actor.version}: ${name} follows exact slab support (opt-in ${enabled}).`)
    return
  }

  if (snowSupport) {
    const floor = at(-1, 2)
    const snow = floor.offset(0, 1, 0)
    const upperSnow = snow.offset(0, 1, 0)
    await place('soul_sand', 0, floor)
    ladder(floor, 1, 'snow')
    await checkProps(snow, { layers: 1 }, 'soul sand rejected initial layer')
    ladder(snow, 1, 'snow')
    await checkProps(snow, { layers: 2 }, 'second snow layer')
    await dig(floor)
    await sendFence()
    assert.ok(states.every(client => block(client, snow)?.name === (enabled ? 'air' : 'snow')),
      'isolated snow did not follow opt-in support loss for both clients')
    if (!enabled) await dig(snow)

    const columnFloor = snowTaggedFloor ? 'honey_block' : 'stone'
    await place(columnFloor, 0, floor)
    ladder(floor, 1, 'snow')
    await checkProps(snow, { layers: 1 }, 'known column floor rejected initial layer')
    for (let layers = 2; layers <= 8; layers++) {
      ladder(snow, 1, 'snow')
      await checkProps(snow, { layers }, 'snow layer count does not match stack')
    }
    ladder(snow, 1, 'snow')
    await checkProps(upperSnow, { layers: 1 }, 'full snow refused a ninth layer above')
    await dig(floor)
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual eight-layer snow supported one higher layer before exact ${columnFloor} base broke.`)
    assert.ok(states.every(client => block(client, snow)?.name === (enabled ? 'air' : 'snow') &&
      block(client, upperSnow)?.name === (enabled ? 'air' : 'snow')),
    'closed snow column did not retire both exact cells together')
    if (!enabled) {
      await checkProps(snow, { layers: 8 }, 'disabled edit unexpectedly changed lower snow')
      await checkProps(upperSnow, { layers: 1 }, 'disabled edit unexpectedly changed upper snow')
    }
    console.log(`PASS ${actor.version}: isolated snow and closed two-cell snow columns obey exact direct support loss (opt-in ${enabled}).`)
    return
  }

  if (!pickleHarvest) {
    await place('oak_stairs', 0, steps)
    await stairShape('straight', 'isolated stairs should be straight along yaw')
    await place('oak_stairs', 0, front, 90)
    await checkProps(front, { facing: 'west', half: 'bottom' }, 'front perpendicular stair wrong geometry')
    await stairShape(enabled ? 'outer_right' : 'straight', 'front stair did not produce expected outer corner')
    await dig(front)
    await stairShape('straight', 'removing front stair did not restore straight shape')
    await place('oak_stairs', 0, back, -90)
    await checkProps(back, { facing: 'east', half: 'bottom' }, 'back perpendicular stair wrong geometry')
    await stairShape(enabled ? 'inner_left' : 'straight', 'back stair did not produce expected inner corner')
    await dig(back)
    await stairShape('straight', 'removing back stair did not restore straight shape')
  }

  if (pickleHarvest) {
    const dry = at(-2, 2)
    const wet = at(2, 2).offset(0, -1, 0)
    await place('stone', 0, dry.offset(0, -1, 0))
    const scenarios = [[dry, 4, 'air', 'stone'], [wet, 2, 'water', 'dirt']]
    for (const [pos, count, remains] of scenarios) {
      ladder(pos.offset(0, -1, 0), 1, 'sea_pickle')
      await checkProps(pos, { pickles: 1, waterlogged: remains === 'water' }, 'initial sea pickle')
      for (let n = 2; n <= count; n++) {
        ladder(pos, 1, 'sea_pickle')
        await checkProps(pos, { pickles: n, waterlogged: remains === 'water' }, 'stacked sea pickle')
      }
    }
    const observed = states.map(state => {
      const drops = new Map()
      const loot = new Map()
      state.bot._client.on('spawn_entity', packet => {
        if (packet.type === state.bot.registry.entitiesByName.item.id) drops.set(packet.entityId, packet)
      })
      state.bot._client.on('entity_metadata', packet => {
        const key = state.legacy ? 7 : 8
        const stack = packet.metadata.find(entry => entry.key === key && entry.value?.itemCount)?.value
        if (stack) loot.set(packet.entityId, [state.bot.registry.items[stack.itemId]?.name, stack.itemCount])
      })
      return { drops, loot }
    })
    const matchingLoot = ({ drops, loot }, pos) => [...drops]
      .filter(([, p]) => Math.floor(p.x) === pos.x && Math.floor(p.z) === pos.z && Math.floor(p.y) === pos.y)
      .map(([id]) => loot.get(id))
    const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
    const digPickle = (pos, sequence = ++actor.sequence) => actor.bot._client.write('block_dig', {
      status: 0, location: pos, face: 1, sequence
    })
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival for pickle harvesting')
    let collected = 0
    const trustedTotal = () => actor.bot.inventory.items()
      .filter(item => item.name === 'sea_pickle' && item.slot !== 39)
      .reduce((n, item) => n + item.count, 0)
    for (const [pos, count, remains, support] of scenarios) {
      positionPacket(actor, [pos.x + 0.5, 4, pos.z - 1.5], true)
      select(3)
      await sendFence()
      digPickle(pos)
      await sendFence()
      assert.ok(states.every(state => block(state, pos)?.name === 'sea_pickle'),
        'held item entered empty-hand harvest path')
      select(8)
      await sendFence()
      digPickle(pos)
      const sequence = actor.sequence
      if (enabled) {
        await wait(() => states.every(state => block(state, pos)?.name === remains) &&
          observed.every(state => matchingLoot(state, pos).length === 1 && matchingLoot(state, pos)[0]),
        'sea pickle harvest failed to remove its pile and spawn one stack')
        for (const state of observed) assert.deepEqual(matchingLoot(state, pos), [['sea_pickle', count]])
        if (remains === 'water') await checkProps(pos, { level: 0 }, 'wet pickle must retain a real source')
        digPickle(pos, sequence)
        await sendFence()
        assert.ok(observed.every(state => matchingLoot(state, pos).length === 1), 'same dig duplicated a pickle stack')
        positionPacket(actor, [pos.x + 0.5, pos.y, pos.z + 0.5], true)
        collected += count
        await wait(() => trustedTotal() === collected, 'harvested pickle stack not collectible')
      } else {
        await sendFence()
        assert.ok(states.every(state => block(state, pos)?.name === 'sea_pickle') &&
          observed.every(state => matchingLoot(state, pos).length === 0), 'harvest enabled without the opt-in')
      }
      assert.ok(states.every(state => block(state, pos.offset(0, -1, 0))?.name === support), 'harvest changed support')
    }
    console.log(`PASS ${actor.version}: sea pickle piles, exact dry and wet drops, source water and replay protection (harvest flag ${enabled}).`)
    return
  }
  if (selectedHarvests) {
    const ordinaryPlants = rootsHarvest ? [['crimson_roots', 'crimson_nylium'],
      ['warped_roots', 'warped_nylium']] : fungusHarvest ? [['brown_mushroom', 'mycelium'], ['red_mushroom', 'podzol'],
      ['crimson_fungus', 'crimson_nylium'], ['warped_fungus', 'warped_nylium']] :
      (tallFlowerHarvest ? ['sunflower', 'lilac', 'rose_bush', 'peony'] :
        ['dandelion', 'poppy', 'red_tulip', 'wither_rose']).map(item => [item, 'dirt'])
    const fixtures = torchHarvest ? [
      { item: 'torch', name: 'torch', support: at(-3, 2), face: 1 },
      { item: 'soul_torch', name: 'soul_torch', support: at(-2, 2), face: 1 },
      { item: 'torch', name: 'wall_torch', support: at(2, 3), face: 2 },
      { item: 'soul_torch', name: 'soul_wall_torch', support: at(3, 3), face: 2 }
    ] : ordinaryPlants.map(([item, substrate], i) => ({
      item, name: item, support: at(-3 + 2 * i, 3), face: 1, substrate
    }))
    for (const f of fixtures) {
      f.target = f.face === 1 ? f.support.offset(0, 1, 0) : f.support.offset(0, 0, -1)
      await place(f.substrate ?? 'stone', 0, f.support)
      if (f.face === 1) {
        await place(f.item, 3, f.target)
        if (tallFlowerHarvest) {
          await checkProps(f.target, { half: 'lower' }, 'flower lower setup')
          await checkProps(f.target.offset(0, 1, 0), { half: 'upper' }, 'flower upper setup')
        }
      }
      else {
        ladder(f.support, f.face, f.item)
        await wait(() => states.every(client => block(client, f.target)?.name === f.name),
          'wall mounted torch did not place')
      }
    }
    const seen = new Map()
    for (const state of states) {
      const dropped = new Map()
      const metadata = new Map()
      seen.set(state, { dropped, metadata })
      state.bot._client.on('spawn_entity', packet => {
        if (packet.type === state.bot.registry.entitiesByName.item.id) dropped.set(packet.entityId, packet)
      })
      state.bot._client.on('entity_metadata', packet => {
        const key = state.legacy ? 7 : 8
        const stack = packet.metadata.find(entry => entry.key === key && entry.value?.itemCount)?.value
        if (stack) metadata.set(packet.entityId, [state.bot.registry.items[stack.itemId]?.name, stack.itemCount])
      })
    }
    const dropsAt = (state, pos) => {
      const { dropped, metadata } = seen.get(state)
      return [...dropped].filter(([, p]) => Math.abs(p.x - pos.x - 0.375) <= 0.125 &&
        Math.abs(p.z - pos.z - 0.5) <= 0.125 && Math.abs(p.y - pos.y) <= 0.75)
        .map(([id]) => metadata.get(id))
    }
    const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
    const harvest = location => actor.bot._client.write('block_dig', {
      status: 0, location, face: 2, sequence: ++actor.sequence
    })
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival for torch harvesting')
    for (const { item, name, target, support, substrate = 'stone' } of fixtures) {
      positionPacket(actor, [target.x + 0.5, 4, target.z - 1.5], true)
      select(3)
      await sendFence()
      harvest(target)
      await sendFence()
      assert.ok(states.every(client => block(client, target)?.name === name), 'held item entered bare-hand harvest path')
      select(8)
      await sendFence()
      const upper = target.offset(0, 1, 0)
      if (tallFlowerHarvest) {
        harvest(upper)
        await sendFence()
        assert.ok(states.every(state => block(state, target)?.name === name &&
          block(state, upper)?.name === name && dropsAt(state, target).length === 0),
        'upper-half breaks must not enter this lower-half-only subset')
      }
      harvest(target)
      if (enabled) {
        await wait(() => states.every(state => block(state, target)?.name === 'air' &&
          (!tallFlowerHarvest || block(state, upper)?.name === 'air') &&
          dropsAt(state, target).length === 1 && dropsAt(state, target)[0]),
        'bare-hand harvest did not remove its blocks and spawn exactly one drop')
        for (const state of states) assert.deepEqual(dropsAt(state, target), [[item, 1]])
        if (tallFlowerHarvest) {
          harvest(target)
          harvest(upper)
          await sendFence()
          assert.ok(states.every(state => dropsAt(state, target).length === 1 && dropsAt(state, upper).length === 0),
            'repeat break minted a second tall-flower drop')
          positionPacket(actor, [target.x + 0.5, target.y, target.z + 0.5], true)
          await wait(() => actor.bot.inventory.items().some(stack =>
            stack.name === item && stack.count === 1 && stack.slot !== 39),
          'authoritative tall-flower drop was not collectible')
        }
      } else {
        await sendFence()
        assert.ok(states.every(client => block(client, target)?.name === name &&
          (!tallFlowerHarvest || block(client, upper)?.name === name) &&
          dropsAt(client, target).length === 0), 'bare-hand harvest enabled by default')
      }
      assert.ok(states.every(client => block(client, support)?.name === substrate), 'harvest disturbed support')
    }
    console.log(`PASS ${actor.version}: ${fixtures.length} ${torchHarvest ? 'plain torch' : rootsHarvest ? 'Nether root' : fungusHarvest ? 'small fungus' : tallFlowerHarvest ? 'complete tall flower' : 'small flower'} types, exact species/drop and intact supports (harvest flag ${enabled}).`)
    return
  }
  ladder(steps, 2)
  await sendFence()
  assert.ok(states.every(client => block(client, back)?.name === 'air'), 'open stair face accepted ladder')
  ladder(steps, 3)
  await wait(() => states.every(client => block(client, front)?.name === 'ladder'), 'full stair face refused ladder')
  await checkProps(front, { facing: 'south' }, 'ladder on straight stair has wrong facing')
  await dig(front)
  ladder(steps, 2, 'torch')
  await sendFence()
  assert.ok(states.every(client => block(client, back)?.name === 'air'), 'open stair face accepted torch')
  ladder(steps, 3, 'torch')
  await wait(() => states.every(client => block(client, front)?.name === 'wall_torch'), 'full stair face refused torch')
  const slab = at(3, 2)
  const slabSide = slab.offset(1, 0, 0)
  await place('oak_slab', 0, slab)
  await checkProps(slab, { type: 'bottom' }, 'fixture bottom slab missing')
  ladder(slab, 5)
  await sendFence()
  assert.ok(states.every(client => block(client, slabSide)?.name === 'air'), 'half slab side accepted ladder')
  ladder(slab, 5, 'soul_torch')
  await sendFence()
  assert.ok(states.every(client => block(client, slabSide)?.name === 'air'), 'half slab side accepted soul torch')
  ladder(slab, 5, 'tripwire_hook')
  await sendFence()
  assert.ok(states.every(client => block(client, slabSide)?.name === 'air'), 'half slab side accepted tripwire hook')
  ladder(slab, 5, 'stone_button')
  ladder(slab, 1, 'stone_button')
  await sendFence()
  assert.ok(states.every(client => block(client, slabSide)?.name === 'air' &&
    block(client, slab.offset(0, 1, 0))?.name === 'air'), 'half slab accepted a wall or floor button')
  ladder(slab, 1, 'torch')
  await sendFence()
  assert.ok(states.every(client => block(client, slab.offset(0, 1, 0))?.name === 'air'),
    'bottom slab accepted a standing torch')
  ladder(slab, 1, 'stone_pressure_plate')
  await sendFence()
  assert.ok(states.every(client => block(client, slab.offset(0, 1, 0))?.name === 'air'),
    'bottom slab accepted a pressure plate')
  if (!actor.legacy) {
    ladder(slab, 5, 'large_amethyst_bud')
    ladder(slab, 1, 'amethyst_cluster')
    await sendFence()
    assert.ok(states.every(client => block(client, slabSide)?.name === 'air' &&
      block(client, slab.offset(0, 1, 0))?.name === 'air'),
    'bottom slab accepted a wall or floor amethyst growth')
  }
  // Clicking the slab top with the same slab merges it into a double.
  const secondSlab = new Item(actor.bot.registry.itemsByName.oak_slab.id, 1)
  actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(secondSlab) })
  actor.bot._client.write('held_item_slot', { slotId: 0 })
  actor.bot._client.write('block_place', {
    hand: 0, location: slab, direction: 1, cursorX: 0.5, cursorY: 0.5, cursorZ: 0.5,
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  await checkProps(slab, { type: 'double' }, 'second slab did not merge')
  if (!actor.legacy) {
    ladder(slab, 5, 'large_amethyst_bud')
    ladder(slab, 1, 'amethyst_cluster')
    const cluster = slab.offset(0, 1, 0)
    await wait(() => states.every(client => block(client, slabSide)?.name === 'large_amethyst_bud' &&
      block(client, cluster)?.name === 'amethyst_cluster'), 'double slab rejected amethyst growth')
    await checkProps(slabSide, { facing: 'east', waterlogged: false }, 'wall amethyst growth misoriented')
    await checkProps(cluster, { facing: 'up', waterlogged: false }, 'floor amethyst growth misoriented')
    await dig(slabSide)
    await dig(cluster)
    console.log(`PASS ${actor.version}: amethyst uses the full clicked slab face.`)
  }
  ladder(slab, 5)
  await wait(() => states.every(client => block(client, slabSide)?.name === 'ladder'), 'double slab side refused ladder')
  console.log(`PASS ${actor.version}: ladder full stair and double-slab faces, denied partial faces.`)
  await dig(slabSide)
  ladder(slab, 5, 'soul_torch')
  await wait(() => states.every(client => block(client, slabSide)?.name === 'soul_wall_torch'), 'double slab side refused soul torch')
  await checkProps(slabSide, { facing: 'east' }, 'soul wall torch has wrong facing')
  console.log(`PASS ${actor.version}: wall torch full stair and double-slab faces, denied partial faces.`)
  await dig(front)
  ladder(steps, 2, 'tripwire_hook')
  await sendFence()
  assert.ok(states.every(client => block(client, back)?.name === 'air'), 'open stair face accepted tripwire hook')
  ladder(steps, 3, 'tripwire_hook')
  await wait(() => states.every(client => block(client, front)?.name === 'tripwire_hook'), 'full stair face refused tripwire hook')
  await checkProps(front, { facing: 'south' }, 'tripwire hook on stairs has wrong facing')
  await dig(slabSide)
  ladder(slab, 5, 'tripwire_hook')
  await wait(() => states.every(client => block(client, slabSide)?.name === 'tripwire_hook'), 'double slab side refused tripwire hook')
  await checkProps(slabSide, { facing: 'east' }, 'tripwire hook on double slab has wrong facing')
  console.log(`PASS ${actor.version}: tripwire hook full stair and double-slab faces, denied partial faces.`)
  await dig(front)
  ladder(steps, 2, 'lever')
  await sendFence()
  assert.ok(states.every(client => block(client, back)?.name === 'air'), 'open stair face accepted lever')
  ladder(steps, 3, 'lever')
  await wait(() => states.every(client => block(client, front)?.name === 'lever'), 'full stair face refused lever')
  await checkProps(front, { face: 'wall', facing: 'south' }, 'lever attached incorrectly')
  await dig(slabSide)
  ladder(slab, 5, 'stone_button')
  await wait(() => states.every(client => block(client, slabSide)?.name === 'stone_button'), 'double slab side refused button')
  await checkProps(slabSide, { face: 'wall', facing: 'east' }, 'wall button attached incorrectly')
  ladder(slab, 1, 'stone_button')
  const slabTop = slab.offset(0, 1, 0)
  await wait(() => states.every(client => block(client, slabTop)?.name === 'stone_button'), 'double slab top refused button')
  await checkProps(slabTop, { face: 'floor' }, 'floor button attached incorrectly')
  console.log(`PASS ${actor.version}: button and lever full side/top attachment, partial faces refused.`)
  await dig(slabTop)
  ladder(slab, 1, 'soul_torch')
  await wait(() => states.every(client => block(client, slabTop)?.name === 'soul_torch'),
    'double slab refused a standing soul torch')
  ladder(steps, 1, 'redstone_torch')
  await sendFence()
  assert.ok(states.every(client => block(client, steps.offset(0, 1, 0))?.name === 'air'),
    'bottom stairs accepted a standing redstone torch')
  console.log(`PASS ${actor.version}: standing torch centered support on slab/stair geometry.`)


  const uprightChain = at(2, 1)
  await place(chainItem, 1, uprightChain)
  await checkProps(uprightChain, { axis: 'y' }, 'vertical chain fixture')
  ladder(uprightChain, 1, 'lantern')
  await wait(() => states.every(client => block(client, uprightChain.offset(0, 1, 0))?.name === 'lantern'),
    'standing lantern rejected vertical chain')
  await checkProps(uprightChain.offset(0, 1, 0), { hanging: false }, 'vertical chain lantern orientation')
  await dig(slabSide)
  ladder(slab, 5, chainItem)
  await checkProps(slabSide, { axis: 'x' }, 'horizontal chain fixture')
  ladder(slabSide, 1, 'soul_lantern')
  await sendFence()
  assert.ok(states.every(client => block(client, slabSide.offset(0, 1, 0))?.name === 'air'),
    'standing soul lantern accepted a horizontal chain')
  await dig(slabTop)
  ladder(slab, 1, 'soul_lantern')
  await wait(() => states.every(client => block(client, slabTop)?.name === 'soul_lantern'),
    'standing soul lantern rejected double slab')
  console.log(`PASS ${actor.version}: lanterns distinguish vertical chain, horizontal chain and slab support.`)

  await dig(slabTop)
  ladder(slab, 1, 'oak_pressure_plate')
  await wait(() => states.every(client => block(client, slabTop)?.name === 'oak_pressure_plate'),
    'double slab rejected pressure plate')
  await dig(uprightChain.offset(0, 1, 0))
  ladder(uprightChain, 1, 'stone_pressure_plate')
  await wait(() => states.every(client => block(client, uprightChain.offset(0, 1, 0))?.name === 'stone_pressure_plate'),
    'vertical chain rejected pressure plate')
  ladder(slabSide, 1, 'light_weighted_pressure_plate')
  await sendFence()
  assert.ok(states.every(client => block(client, slabSide.offset(0, 1, 0))?.name === 'air'),
    'horizontal chain accepted a weighted pressure plate')
  console.log(`PASS ${actor.version}: pressure plate placement uses upper support on slabs and chains.`)

  if (actor.bot.registry.itemsByName.hanging_roots) {
    const bottomPillar = at(-2, 1)
    const bottomCeiling = bottomPillar.offset(0, 1, 0)
    await place('stone', 0, bottomPillar)
    ladder(bottomPillar, 1, 'oak_slab')
    await checkProps(bottomCeiling, { type: 'bottom' }, 'bottom slab ceiling')
    await dig(bottomPillar)
    ladder(bottomCeiling, 0, 'hanging_roots')
    await wait(() => states.every(client => block(client, bottomPillar)?.name === 'hanging_roots'),
      'full bottom slab underside refused roots')
    await dig(bottomCeiling)
    if (enabled) {
      await wait(() => states.every(client => block(client, bottomPillar)?.name === 'air'),
        'hanging roots remained after creative support break')
    } else {
      await sendFence()
      assert.ok(states.every(client => block(client, bottomPillar)?.name === 'hanging_roots'),
        'default mode unexpectedly removed hanging roots')
    }

    const topPillar = at(-2, -1)
    const topCeiling = topPillar.offset(0, 1, 0)
    const scaffold = topCeiling.offset(0, 1, 0)
    for (const pos of [topPillar, topCeiling, scaffold]) await place('stone', 0, pos)
    await dig(topCeiling)
    ladder(scaffold, 0, 'oak_slab')
    await checkProps(topCeiling, { type: 'top' }, 'top slab ceiling')
    await dig(topPillar)
    ladder(topCeiling, 0, 'hanging_roots')
    await sendFence()
    assert.ok(states.every(client => block(client, topPillar)?.name === 'air'),
      'partial top slab underside accepted roots')
    console.log(`PASS ${actor.version}: hanging roots require full slab underside.`)
    ladder(topCeiling, 0, 'spore_blossom')
    await sendFence()
    assert.ok(states.every(client => block(client, topPillar)?.name === 'air'),
      'top slab underside incorrectly supported a spore blossom')
  } else {
    assert.equal(actor.version, '1.16.5', 'expected hanging roots item in supported modern version')
  }

  const uprightLantern = uprightChain.offset(0, 1, 0)
  await dig(uprightLantern)
  ladder(uprightChain, 1, 'lantern')
  await wait(() => states.every(client => block(client, uprightLantern)?.name === 'lantern'),
    'standing dry lantern failed to set up')
  const hangingLantern = at(2, -1)
  const lanternRoof = hangingLantern.offset(0, 1, 0)
  await place('stone', 0, hangingLantern)
  await place('stone', 0, lanternRoof)
  await dig(hangingLantern)
  ladder(lanternRoof, 0, 'soul_lantern')
  await wait(() => states.every(client => block(client, hangingLantern)?.name === 'soul_lantern'),
    'hanging dry soul lantern failed to set up')
  await checkProps(hangingLantern, { hanging: true, waterlogged: false }, 'soul lantern should hang dry')
  await dig(uprightChain)
  await dig(lanternRoof)
  const proveLanterns = () => states.every(client =>
    block(client, uprightLantern)?.name === (enabled ? 'air' : 'lantern') &&
    block(client, hangingLantern)?.name === (enabled ? 'air' : 'soul_lantern'))
  if (enabled) await wait(proveLanterns, 'dry lanterns remained after creative support break')
  await sendFence()
  assert.ok(proveLanterns(), 'default/control dry lantern detachment result differs')
  console.log(`PASS ${actor.version}: dry lantern support break ${enabled ? 'detaches actor + observer' : 'unchanged by default'}.`)

  await dig(slabTop)
  ladder(slab, 1, 'soul_torch')
  await wait(() => states.every(client => block(client, slabTop)?.name === 'soul_torch'),
    'standing soul torch fixture missing on double slab')
  if (!enabled) await dig(uprightLantern)
  await place('oak_planks', 0, uprightChain)
  ladder(uprightChain, 1, 'torch')
  await wait(() => states.every(client => block(client, uprightLantern)?.name === 'torch'),
    'standing torch fixture missing on oak planks')
  await dig(slab)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, slabTop)?.name === (enabled ? 'air' : 'soul_torch') &&
    block(client, uprightLantern)?.name === 'torch'),
  'unrelated torch was detached, or slab torch opt-in/default mismatch')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client => block(client, uprightLantern)?.name === (enabled ? 'air' : 'torch')),
    'oak-plank torch opt-in/default mismatch')
  console.log(`PASS ${actor.version}: oak-plank and double-slab standing torch support breaks (neighbor flag ${enabled}).`)

  const wallLight = uprightChain.offset(1, 0, 0)
  const decoyWall = wallLight.offset(0, 0, -1)
  await place('stone', 0, uprightChain)
  await place('stone', 0, decoyWall)
  ladder(uprightChain, 5, 'soul_torch')
  await wait(() => states.every(client => block(client, wallLight)?.name === 'soul_wall_torch'),
    'wall soul torch fixture missing on stone')
  await checkProps(wallLight, { facing: 'east' }, 'wall torch fixture points away from wrong backing')
  await dig(decoyWall)
  await sendFence()
  assert.ok(states.every(client => block(client, wallLight)?.name === 'soul_wall_torch'),
    'unrelated side break detached wall torch')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client => block(client, wallLight)?.name === (enabled ? 'air' : 'soul_wall_torch')),
    'wall torch backing support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct wall torch backing support (neighbor flag ${enabled}).`)

  if (!enabled) await dig(uprightLantern)
  await place(chainItem, 1, uprightChain)
  await checkProps(uprightChain, { axis: 'y' }, 'vertical chain for pressure plate')
  ladder(uprightChain, 1, 'oak_pressure_plate')
  await wait(() => states.every(client => block(client, uprightLantern)?.name === 'oak_pressure_plate'),
    'oak pressure plate fixture missing on vertical chain')
  const otherPlate = decoyWall.offset(0, 1, 0)
  await place('stone', 0, decoyWall)
  ladder(decoyWall, 1, 'stone_pressure_plate')
  await wait(() => states.every(client => block(client, otherPlate)?.name === 'stone_pressure_plate'),
    'independent stone pressure plate fixture missing')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, uprightLantern)?.name === (enabled ? 'air' : 'oak_pressure_plate') &&
    block(client, otherPlate)?.name === 'stone_pressure_plate'),
  'unrelated plate was detached, or chain plate opt-in/default mismatch')
  await dig(decoyWall)
  await sendFence()
  assert.ok(states.every(client => block(client, otherPlate)?.name === (enabled ? 'air' : 'stone_pressure_plate')),
    'stone pressure plate support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct ordinary pressure plate support (neighbor flag ${enabled}).`)

  // The earlier wall lever stays inactive throughout; the floor lever below checks
  // that taking a neighboring support out never detaches a different switch.
  if (!enabled) await dig(otherPlate)
  await place('stone', 0, decoyWall)
  ladder(decoyWall, 1, 'lever')
  await wait(() => states.every(client => block(client, otherPlate)?.name === 'lever'),
    'floor lever fixture missing')
  await checkProps(otherPlate, { face: 'floor', powered: false }, 'floor lever fixture was not inactive')
  await checkProps(front, { face: 'wall', facing: 'south', powered: false }, 'wall lever fixture was not inactive')
  await dig(steps)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, front)?.name === (enabled ? 'air' : 'lever') &&
    block(client, otherPlate)?.name === 'lever'),
  'unrelated lever was detached, or wall lever opt-in/default mismatch')
  await dig(decoyWall)
  await sendFence()
  assert.ok(states.every(client => block(client, otherPlate)?.name === (enabled ? 'air' : 'lever')),
    'floor lever opt-in/default mismatch')

  if (!enabled) await dig(slabTop)
  await place('stone', 0, slab)
  await place('stone', 0, slabTop)
  await dig(slab)
  ladder(slabTop, 0, 'stone_button')
  await wait(() => states.every(client => block(client, slab)?.name === 'stone_button'),
    'ceiling button fixture missing')
  await checkProps(slab, { face: 'ceiling', powered: false }, 'ceiling button fixture was not inactive')
  await dig(slabTop)
  await sendFence()
  assert.ok(states.every(client => block(client, slab)?.name === (enabled ? 'air' : 'stone_button')),
    'ceiling button opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct inactive switch support on wall/floor/ceiling (neighbor flag ${enabled}).`)

  if (!enabled) await dig(wallLight)
  await place('stone', 0, uprightChain)
  await place('stone', 0, decoyWall)
  ladder(uprightChain, 5)
  await wait(() => states.every(client => block(client, wallLight)?.name === 'ladder'),
    'dry ladder backing fixture missing')
  await checkProps(wallLight, { facing: 'east', waterlogged: false }, 'dry ladder facing/state')
  await dig(decoyWall)
  await sendFence()
  assert.ok(states.every(client => block(client, wallLight)?.name === 'ladder'),
    'unrelated side break detached ladder')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client => block(client, wallLight)?.name === (enabled ? 'air' : 'ladder')),
    'ladder backing support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct dry ladder support (neighbor flag ${enabled}).`)

  if (!enabled) await dig(wallLight)
  await place('stone', 0, uprightChain)
  await place('stone', 0, decoyWall)
  ladder(uprightChain, 5, 'oak_sign')
  await wait(() => states.every(client => block(client, wallLight)?.name === 'oak_wall_sign'),
    'dry wall sign backing fixture missing')
  await checkProps(wallLight, { facing: 'east', waterlogged: false }, 'dry wall sign facing/state')
  await dig(decoyWall)
  await sendFence()
  assert.ok(states.every(client => block(client, wallLight)?.name === 'oak_wall_sign'),
    'unrelated side break detached wall sign')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client => block(client, wallLight)?.name === (enabled ? 'air' : 'oak_wall_sign')),
    'wall sign backing support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct dry wall sign support (neighbor flag ${enabled}).`)

  if (!enabled) {
    await dig(uprightLantern)
    await dig(otherPlate)
  }
  await place('stone', 0, uprightChain)
  await place('stone', 0, decoyWall)
  ladder(uprightChain, 1, 'oak_sign')
  ladder(decoyWall, 1, 'spruce_sign')
  await wait(() => states.every(client =>
    block(client, uprightLantern)?.name === 'oak_sign' && block(client, otherPlate)?.name === 'spruce_sign'),
  'dry standing sign fixtures missing')
  await checkProps(uprightLantern, { waterlogged: false }, 'dry upright sign state')
  await dig(decoyWall)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, uprightLantern)?.name === 'oak_sign' &&
    block(client, otherPlate)?.name === (enabled ? 'air' : 'spruce_sign')),
  'other sign was detached or front sign opt-in/default mismatch')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client => block(client, uprightLantern)?.name === (enabled ? 'air' : 'oak_sign')),
    'standing sign support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct dry standing sign support (neighbor flag ${enabled}).`)

  if (!enabled) {
    await dig(uprightLantern)
    await dig(otherPlate)
  }
  await place('stone', 0, uprightChain)
  await place('stone', 0, decoyWall)
  ladder(uprightChain, 1, 'white_carpet')
  ladder(decoyWall, 1, 'red_carpet')
  await wait(() => states.every(client =>
    block(client, uprightLantern)?.name === 'white_carpet' && block(client, otherPlate)?.name === 'red_carpet'),
  'wool carpet support fixtures missing')
  await dig(decoyWall)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, uprightLantern)?.name === 'white_carpet' &&
    block(client, otherPlate)?.name === (enabled ? 'air' : 'red_carpet')),
  'other carpet was detached or front carpet opt-in/default mismatch')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client => block(client, uprightLantern)?.name === (enabled ? 'air' : 'white_carpet')),
    'wool carpet support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct wool carpet support (neighbor flag ${enabled}).`)

  if (!enabled) {
    await dig(uprightLantern)
    await dig(otherPlate)
  }
  if (actor.bot.registry.itemsByName.moss_carpet) {
    await place('torch', 0, uprightChain)
    await place('stone', 0, decoyWall)
    ladder(uprightChain, 1, 'moss_carpet')
    await wait(() => states.every(client => block(client, uprightLantern)?.name === 'moss_carpet'),
      'ordinary moss carpet rejected known non-solid torch floor')
    await dig(decoyWall)
    await sendFence()
    assert.ok(states.every(client => block(client, uprightLantern)?.name === 'moss_carpet'),
      'nearby break detached ordinary moss carpet')
    await dig(uprightChain)
    await sendFence()
    assert.ok(states.every(client => block(client, uprightLantern)?.name === (enabled ? 'air' : 'moss_carpet')),
      'ordinary moss carpet floor break did not follow neighbor opt-in')
    if (!enabled) await dig(uprightLantern)
    console.log(`PASS ${actor.version}: ordinary moss carpet rests on non-solid support (neighbor flag ${enabled}).`)
  } else {
    assert.equal(actor.version, '1.16.5', 'expected ordinary moss carpet in both modern clients')
  }
  await place('stone', 0, uprightChain)
  await place('stone', 0, decoyWall)
  await place('stone', 0, otherPlate)
  const bellCeiling = otherPlate.offset(0, 1, 0)
  await place('stone', 0, bellCeiling)
  await dig(otherPlate)
  ladder(uprightChain, 1, 'bell')
  ladder(bellCeiling, 0, 'bell')
  await checkProps(uprightLantern, { attachment: 'floor' }, 'floor bell fixture missing')
  await checkProps(otherPlate, { attachment: 'ceiling' }, 'ceiling bell fixture missing')
  await dig(decoyWall)
  await sendFence()
  await checkProps(otherPlate, { attachment: 'ceiling' }, 'irrelevant floor detached ceiling bell')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, uprightLantern)?.name === (enabled ? 'air' : 'bell') &&
    block(client, otherPlate)?.name === 'bell'),
  'floor bell support opt-in/default mismatch or unrelated ceiling bell changed')
  await dig(bellCeiling)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, otherPlate)?.name === (enabled ? 'air' : 'bell')),
  'ceiling bell support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct stone support for floor and ceiling bells (neighbor flag ${enabled}).`)

  if (!enabled) await dig(wallLight)
  await place('stone', 0, uprightChain)
  await place('stone', 0, decoyWall)
  ladder(uprightChain, 5, 'bell')
  await checkProps(wallLight, { attachment: 'single_wall', facing: 'west' },
    'single-wall bell fixture requires a west backing')
  const futureBellWall = wallLight.offset(1, 0, 0)
  await place('oak_slab', 0, futureBellWall)
  await sendFence()
  await checkProps(wallLight, { attachment: 'single_wall', facing: 'west', powered: false },
    'partial opposite side incorrectly attached wall bell')
  await dig(futureBellWall)
  await place('stone', 0, futureBellWall)
  await sendFence()
  await checkProps(wallLight, { attachment: enabled ? 'double_wall' : 'single_wall', facing: 'west', powered: false },
    'full opposite wall did not add support only when opted in')
  await dig(futureBellWall)
  await sendFence()
  await checkProps(wallLight, { attachment: 'single_wall', facing: 'west', powered: false },
    'removing the newly added opposite wall did not recover the initial state')
  console.log(`PASS ${actor.version}: single wall bell adopts only a full opposite wall (neighbor flag ${enabled}).`)
  await dig(decoyWall)
  await sendFence()
  await checkProps(wallLight, { attachment: 'single_wall', facing: 'west' },
    'unrelated north side break detached single-wall bell')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, wallLight)?.name === (enabled ? 'air' : 'bell')),
  'single-wall bell backing support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct stone support for single-wall bell (neighbor flag ${enabled}).`)

  if (!enabled) await dig(wallLight)
  const eastBellWall = wallLight.offset(1, 0, 0)
  await place('stone', 0, uprightChain)
  await place('stone', 0, eastBellWall)
  await place('stone', 0, decoyWall)
  ladder(uprightChain, 5, 'bell')
  await checkProps(wallLight, { attachment: 'double_wall', facing: 'west', powered: false },
    'double-wall bell needs both stone walls')
  await dig(decoyWall)
  await sendFence()
  await checkProps(wallLight, { attachment: 'double_wall', facing: 'west' },
    'unrelated north side changed double-wall bell')
  await dig(uprightChain)
  await sendFence()
  await checkProps(wallLight, {
    attachment: enabled ? 'single_wall' : 'double_wall',
    facing: enabled ? 'east' : 'west',
    powered: false
  }, 'double-wall bell did not turn toward surviving east wall only when opted in')
  assert.ok(states.every(client => block(client, eastBellWall)?.name === 'stone'),
    'east bell backing was changed')
  await dig(eastBellWall)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, wallLight)?.name === (enabled ? 'air' : 'bell')),
  'single-wall fallback did not react correctly to loss of its remaining support')
  console.log(`PASS ${actor.version}: double-wall bell keeps remaining stone support (neighbor flag ${enabled}).`)

  if (!enabled) {
    await dig(wallLight)
    await dig(uprightLantern)
  }
  await place('oak_slab', 0, uprightChain)
  await checkProps(uprightChain, { type: 'bottom' }, 'partial floor fixture')
  ladder(uprightChain, 1, 'bell')
  await sendFence()
  assert.ok(states.every(client => block(client, uprightLantern)?.name === 'air'),
    'bell floor cannot rest on a bottom slab upper face')
  ladder(uprightChain, 5, 'bell')
  await checkProps(wallLight, { attachment: 'floor', facing: 'west' },
    'bell against a partial side must fall back onto the full floor')
  await dig(wallLight)
  await dig(uprightChain)
  console.log(`PASS ${actor.version}: bell rejects incomplete floor support and falls back from an incomplete wall.`)

  await place('stone', 0, uprightChain)
  await place('oak_slab', 0, eastBellWall)
  ladder(eastBellWall, 1, 'oak_slab')
  await checkProps(eastBellWall, { type: 'double' }, 'second bell wall fixture needs a double slab')
  ladder(uprightChain, 5, 'bell')
  await checkProps(wallLight, { attachment: 'double_wall', facing: 'west' },
    'full double slab should form the other bell wall')
  await dig(uprightChain)
  await sendFence()
  await checkProps(wallLight, {
    attachment: enabled ? 'single_wall' : 'double_wall', facing: enabled ? 'east' : 'west'
  }, 'double-wall bell did not stay attached toward its surviving slab')
  await dig(eastBellWall)
  await sendFence()
  assert.ok(states.every(client => block(client, wallLight)?.name === (enabled ? 'air' : 'bell')),
    'single-wall bell failed to detach from removed full slab only when opted in')
  if (!enabled) await dig(wallLight)

  if (!enabled) await dig(otherPlate) // default mode kept the earlier stone-ceiling bell
  await place('stone', 0, decoyWall)
  await place('stone', 0, otherPlate)
  await place('oak_slab', 0, bellCeiling)
  await dig(otherPlate)
  ladder(bellCeiling, 0, 'bell')
  await checkProps(otherPlate, { attachment: 'ceiling' }, 'bottom slab ceiling fixture did not mount')
  await dig(bellCeiling)
  await sendFence()
  assert.ok(states.every(client => block(client, otherPlate)?.name === (enabled ? 'air' : 'bell')),
    'bell did not detach from removed bottom-slab underside only when opted in')
  if (!enabled) await dig(otherPlate)
  await dig(decoyWall)
  console.log(`PASS ${actor.version}: bell support loss follows exact wall and ceiling slab faces (neighbor flag ${enabled}).`)

  await place('stone', 0, uprightChain)
  await place('stone', 0, decoyWall)
  ladder(uprightChain, 5, 'tripwire_hook')
  await checkProps(wallLight, { facing: 'east', attached: false, powered: false },
    'isolated tripwire hook case missing')
  await dig(decoyWall)
  await sendFence()
  await checkProps(wallLight, { facing: 'east', attached: false, powered: false },
    'unrelated north side changed isolated hook')
  await dig(uprightChain)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, wallLight)?.name === (enabled ? 'air' : 'tripwire_hook')),
  'isolated tripwire hook backing support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct stone support for isolated tripwire hook (neighbor flag ${enabled}).`)

  if (!actor.legacy) {
    if (!enabled) {
      await dig(wallLight)
      await dig(uprightLantern)
      await dig(otherPlate)
    }
    await place('stone', 0, uprightChain)
    await place('stone', 0, decoyWall)
    await place('stone', 0, otherPlate)
    await place('stone', 0, bellCeiling)
    await dig(otherPlate)
    ladder(uprightChain, 5, 'small_amethyst_bud')
    ladder(uprightChain, 1, 'medium_amethyst_bud')
    ladder(bellCeiling, 0, 'amethyst_cluster')
    const crystals = [
      [wallLight, 'small_amethyst_bud', 'east'],
      [uprightLantern, 'medium_amethyst_bud', 'up'],
      [otherPlate, 'amethyst_cluster', 'down']
    ]
    for (const [pos, name, facing] of crystals) {
      await wait(() => states.every(client => block(client, pos)?.name === name),
        'amethyst fixture did not place ' + name)
      await checkProps(pos, { facing, waterlogged: false }, 'incorrect dry amethyst fixture')
    }
    await dig(decoyWall)
    await sendFence()
    await checkProps(wallLight, { facing: 'east', waterlogged: false },
      'unrelated north side changed dry amethyst bud')
    await dig(uprightChain)
    await dig(bellCeiling)
    await sendFence()
    for (const [pos, name] of crystals) {
      assert.ok(states.every(client => block(client, pos)?.name === (enabled ? 'air' : name)),
        name + ' backing support opt-in/default mismatch')
    }
    console.log(`PASS ${actor.version}: direct wall, floor and ceiling supports for dry amethyst (neighbor flag ${enabled}).`)
  }

  const cakeFloor = at(-3, 0)
  const cakePos = cakeFloor.offset(0, 1, 0)
  const cakeDecoy = cakePos.offset(0, 0, -1)
  await place('stone', 0, cakeFloor)
  await place('stone', 0, cakeDecoy.offset(0, -1, 0))
  await place('stone', 0, cakeDecoy)
  await place('cake', 0, cakePos)
  await dig(cakeDecoy)
  await sendFence()
  assert.ok(states.every(client => block(client, cakePos)?.name === 'cake'),
    'side stone removal detached cake')
  await dig(cakeFloor)
  await sendFence()
  const expectedCake = enabled ? 'air' : 'cake'
  assert.ok(states.every(client => block(client, cakePos)?.name === expectedCake),
    'cake floor support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct stone floor for cake (neighbor flag ${enabled}).`)

  if (!enabled) await dig(cakePos)
  await place('stone', 0, cakeFloor)
  await place('stone', 0, cakeDecoy)
  const wallBanner = cakeFloor.offset(0, 0, 1)
  await place('white_banner', 0, cakePos)
  ladder(cakeFloor, 3, 'red_banner')
  await wait(() => states.every(client => block(client, wallBanner)?.name === 'red_wall_banner'),
    'wall banner fixture was not replicated')
  await checkProps(wallBanner, { facing: 'south' }, 'wall banner fixture has wrong orientation')
  await dig(cakeDecoy)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, cakePos)?.name === 'white_banner' &&
    block(client, wallBanner)?.name === 'red_wall_banner'),
  'unrelated break detached a standing or wall banner')
  await dig(cakeFloor)
  await sendFence()
  assert.ok(states.every(client =>
    block(client, cakePos)?.name === (enabled ? 'air' : 'white_banner') &&
    block(client, wallBanner)?.name === (enabled ? 'air' : 'red_wall_banner')),
  'direct banner support loss did not follow neighbor opt-in')
  if (!enabled) {
    await dig(cakePos)
    await dig(wallBanner)
  }
  console.log(`PASS ${actor.version}: stone supports for standing and wall banners (neighbor flag ${enabled}).`)

  await checkCandles(cakeFloor, cakeDecoy)

  await place('oak_slab', 0, cakeFloor)
  await checkProps(cakeFloor, { type: 'bottom' }, 'partial sea pickle floor fixture')
  ladder(cakeFloor, 1, 'sea_pickle')
  await sendFence()
  assert.ok(states.every(client => block(client, cakePos)?.name === 'air'),
    'bottom slab incorrectly supported a sea pickle')
  await dig(cakeFloor)
  await place('oak_stairs', 0, cakeFloor)
  await checkProps(cakeFloor, { half: 'bottom', shape: 'straight' }, 'bottom stair sea pickle base')
  ladder(cakeFloor, 1, 'sea_pickle')
  await wait(() => states.every(client => block(client, cakePos)?.name === 'sea_pickle'),
    'raised half of a bottom stair did not support a sea pickle')
  await checkProps(cakePos, { pickles: 1, waterlogged: false }, 'initial dry sea pickle')
  ladder(cakePos, 1, 'sea_pickle')
  await checkProps(cakePos, { pickles: 2, waterlogged: false }, 'second pickle on a live support')
  await dig(cakeFloor)
  await sendFence()
  assert.ok(states.every(client => block(client, cakePos)?.name === (enabled ? 'air' : 'sea_pickle')),
    'dry sea pickle floor break did not follow neighbor opt-in')
  if (!enabled) await dig(cakePos)
  console.log(`PASS ${actor.version}: sea pickles accept partial upper contact (neighbor flag ${enabled}).`)

  if (actor.bot.registry.itemsByName.spore_blossom) {
    await place('stone', 0, cakeFloor)
    await place(chainItem, 0, cakePos)
    await checkProps(cakePos, { axis: 'y' }, 'spore blossom ceiling chain')
    await dig(cakeFloor)
    ladder(cakePos, 0, 'spore_blossom')
    await wait(() => states.every(client => block(client, cakeFloor)?.name === 'spore_blossom'),
      'vertical chain center did not support a spore blossom')
    await dig(cakePos)
    await sendFence()
    assert.ok(states.every(client => block(client, cakeFloor)?.name === (enabled ? 'air' : 'spore_blossom')),
      'spore blossom ceiling break did not follow neighbor opt-in')
    if (!enabled) await dig(cakeFloor)
    console.log(`PASS ${actor.version}: spore blossom has centered ceiling support (neighbor flag ${enabled}).`)
  } else {
    assert.equal(actor.version, '1.16.5', 'expected spore blossom in both modern clients')
  }

  if (actor.bot.registry.itemsByName.pale_hanging_moss) {
    // Reuse the cleared ceiling fixture, one block above air for two segments.
    const mossCeiling = cakePos.offset(0, 1, 0)
    await place('stone', 0, cakeFloor)
    await place('stone', 0, cakePos)
    await place(chainItem, 0, mossCeiling)
    await checkProps(mossCeiling, { axis: 'y' }, 'pale moss bad chain ceiling')
    await dig(cakePos)
    ladder(mossCeiling, 0, 'pale_hanging_moss')
    await sendFence()
    assert.ok(states.every(client => block(client, cakePos)?.name === 'air'),
      'a vertical chain should not support pale hanging moss')
    await dig(mossCeiling)
    await place('stone', 0, cakePos)
    await place('oak_slab', 0, mossCeiling)
    await checkProps(mossCeiling, { type: 'bottom' }, 'pale moss full slab underside')
    await dig(cakePos)
    await dig(cakeFloor)
    ladder(mossCeiling, 0, 'pale_hanging_moss')
    await wait(() => states.every(client => block(client, cakePos)?.name === 'pale_hanging_moss'),
      'full slab underside should support pale hanging moss')
    await checkProps(cakePos, { tip: true }, 'standalone pale moss tip')
    ladder(cakePos, 0, 'pale_hanging_moss')
    await wait(() => states.every(client => block(client, cakeFloor)?.name === 'pale_hanging_moss'),
      'pale hanging moss should extend below itself')
    await checkProps(cakePos, { tip: false }, 'extended strand should replace the previous tip')
    await checkProps(cakeFloor, { tip: true }, 'new moss tip')
    await dig(cakeFloor)
    await checkProps(cakePos, { tip: enabled }, 'removing the lower strand restores the preceding tip only when opted in')
    ladder(cakePos, 0, 'pale_hanging_moss')
    await checkProps(cakeFloor, { tip: true }, 'replacement moss tip before ceiling removal')
    await dig(mossCeiling)
    await sendFence()
    const expected = enabled ? 'air' : 'pale_hanging_moss'
    assert.ok(states.every(client =>
      block(client, cakePos)?.name === expected && block(client, cakeFloor)?.name === expected),
    'short pale moss strand did not follow opt-in behavior on ceiling loss')
    if (!enabled) {
      await dig(cakeFloor)
      await dig(cakePos)
    }
    console.log(`PASS ${actor.version}: pale hanging moss support, end changes and bounded dependent removal (neighbor flag ${enabled}).`)
  }

  if (actor.bot.registry.itemsByName.glow_lichen) {
    const lichenCeiling = cakePos.offset(0, 1, 0)
    for (const pos of [cakeFloor, cakePos, lichenCeiling]) await place('stone', 0, pos)
    await dig(cakePos)
    ladder(cakeFloor, 1, 'glow_lichen')
    await wait(() => states.every(client => block(client, cakePos)?.name === 'glow_lichen'),
      'stone floor should support glow lichen')
    await checkProps(cakePos, { down: true, up: false, waterlogged: false }, 'initial dry glow lichen face')
    ladder(lichenCeiling, 0, 'glow_lichen')
    await checkProps(cakePos, { down: true, up: true, waterlogged: false }, 'second lichen face')
    await dig(cakeFloor)
    await checkProps(cakePos, { down: !enabled, up: true, waterlogged: false }, 'remove only floor face')
    await dig(lichenCeiling)
    await sendFence()
    assert.ok(states.every(client => block(client, cakePos)?.name === (enabled ? 'air' : 'glow_lichen')),
      'last glow lichen face support break did not follow neighbor opt-in')
    if (!enabled) await dig(cakePos)
    console.log(`PASS ${actor.version}: direct lichen backing breaks remove only the supported face (neighbor flag ${enabled}).`)
  }

  const railFloor = at(-3, 3)
  const rail = railFloor.offset(0, 1, 0)
  const nearbyFloor = railFloor.offset(1, 0, 0)
  const nearbyRail = rail.offset(1, 0, 0)
  await place('oak_slab', 0, railFloor)
  await checkProps(railFloor, { type: 'bottom' }, 'partial rail floor fixture')
  ladder(railFloor, 1, 'rail')
  await sendFence()
  assert.ok(states.every(client => block(client, rail)?.name === 'air'),
    'bottom slab incorrectly supported a rail')
  await dig(railFloor)
  await place('stone', 0, railFloor)
  await place('stone', 0, rail)
  await dig(railFloor)
  ladder(rail, 0, 'oak_slab')
  await checkProps(railFloor, { type: 'top' }, 'rigid slab rail floor fixture')
  await dig(rail)
  await place('rail', 0, rail, 90)
  await dig(railFloor)
  await sendFence()
  assert.ok(states.every(client => block(client, rail)?.name === (enabled ? 'air' : 'rail')),
    'upper slab rail floor break did not follow neighbor opt-in')
  if (!enabled) await dig(rail)
  console.log(`PASS ${actor.version}: rail has rigid slab floor support (neighbor flag ${enabled}).`)
  await place('stone', 0, railFloor)
  await place('stone', 0, nearbyFloor)
  await place('rail', 0, rail, 90)
  await place('rail', 0, nearbyRail, 90)
  await checkProps(rail, { shape: 'east_west', ...(!actor.legacy && { waterlogged: false }) }, 'straight rail fixture missing')
  await dig(railFloor)
  await sendFence()
  assert.ok(states.every(client => block(client, rail)?.name === 'rail'),
    'adjacent track should keep the unsupported rail outside this narrow edit')
  await place('stone', 0, railFloor)
  await dig(nearbyRail)
  await dig(nearbyFloor)
  await sendFence()
  assert.ok(states.every(client => block(client, rail)?.name === 'rail'),
    'indirect side support edit detached the isolated rail')
  await dig(railFloor)
  await sendFence()
  assert.ok(states.every(client => block(client, rail)?.name === (enabled ? 'air' : 'rail')),
    'isolated rail floor support opt-in/default mismatch')
  console.log(`PASS ${actor.version}: direct stone floor for isolated dry straight rail (neighbor flag ${enabled}).`)
  if (!enabled) await dig(rail)
  for (const name of ['powered_rail', 'detector_rail', 'activator_rail']) {
    await place('stone', 0, railFloor)
    await place(name, 0, rail, 90)
    await checkProps(rail, { shape: 'east_west', powered: false, ...(!actor.legacy && { waterlogged: false }) },
      `unpowered ${name} fixture missing`)
    await dig(railFloor)
    await sendFence()
    assert.ok(states.every(client => block(client, rail)?.name === (enabled ? 'air' : name)),
      `unpowered ${name} floor loss did not follow neighbor opt-in`)
    if (!enabled) await dig(rail)
  }
  console.log(`PASS ${actor.version}: isolated unpowered powered/detector/activator rails detach from known floor (neighbor flag ${enabled}).`)

  if (!actor.legacy) {
    const signWall = at(2, 0)
    const firstHangingSign = signWall.offset(1, 0, 0)
    const nextHangingSign = firstHangingSign.offset(1, 0, 0)
    const editableSideTarget = firstHangingSign.offset(0, 0, -1)
    await place('stone', 0, signWall)
    ladder(signWall, 5, 'oak_hanging_sign')
    await wait(() => states.every(client => block(client, firstHangingSign)?.name === 'oak_wall_hanging_sign'),
      'wall hanging sign fixture did not attach to stone')
    await checkProps(firstHangingSign, { facing: 'north', waterlogged: false }, 'first hanging sign points wrong way')
    await wait(() => states.every(client => block(client, editableSideTarget)?.name === 'air'),
      'wall hanging sign editable side test position is occupied')
    ladder(firstHangingSign, 2, 'spruce_hanging_sign')
    await sendFence()
    assert.ok(states.every(client => block(client, editableSideTarget)?.name === 'air'),
      'editable side of wall hanging sign incorrectly extended')
    ladder(firstHangingSign, 5, 'spruce_hanging_sign')
    await wait(() => states.every(client => block(client, nextHangingSign)?.name === 'spruce_wall_hanging_sign'),
      'hanging sign did not chain from the end without sneaking')
    await checkProps(nextHangingSign, { facing: 'north', waterlogged: false }, 'chained hanging sign points wrong way')
    await dig(signWall)
    await checkProps(firstHangingSign, { facing: 'north', waterlogged: false }, 'other sign should still support the plank')
    await dig(nextHangingSign)
    await sendFence()
    assert.ok(states.every(client =>
      block(client, firstHangingSign)?.name === (enabled ? 'air' : 'oak_wall_hanging_sign')),
    'remaining unsupported dry wall hanging sign did not follow neighbor opt-in')
    console.log(`PASS ${actor.version}: wall hanging signs use either plank end and detach only on loss of the last known support (neighbor flag ${enabled}).`)
  }

  const placeEastTrapdoor = (support, cursorY) => {
    const item = new Item(actor.bot.registry.itemsByName.oak_trapdoor.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 39, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: 3 })
    actor.bot._client.write('block_place', {
      hand: 0, location: support, direction: 5, cursorX: 1, cursorY, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
  }
  const replacedLayer = at(-3, 0)
  await place('snow', 0, replacedLayer)
  placeEastTrapdoor(replacedLayer, 0.0625)
  await wait(() => states.every(client => block(client, replacedLayer)?.name === 'oak_trapdoor'),
    'trapdoor did not replace the clicked snow layer in place')
  await checkProps(replacedLayer, { facing: 'north', half: 'top', waterlogged: false },
    'side-click replacement should use player facing and top half')
  await dig(replacedLayer)
  await place('stone', 0, replacedLayer)
  placeEastTrapdoor(replacedLayer, 0.5)
  const sideTrapdoor = replacedLayer.offset(1, 0, 0)
  await wait(() => states.every(client => block(client, sideTrapdoor)?.name === 'oak_trapdoor'),
    'trapdoor did not mount next to the stone face')
  await checkProps(sideTrapdoor, { facing: 'east', half: 'bottom', waterlogged: false },
    'ordinary side mount should retain its clicked facing and hit-height half')
  await dig(sideTrapdoor)
  await dig(replacedLayer)
  console.log(`PASS ${actor.version}: trapdoor orientation distinguishes clicked replacement and side mounting.`)

  await place('cobblestone_wall', 1, center)
  const wall = (arms, up, message) => checkProps(center, {
    east: arms, west: arms, north: 'none', south: 'none', up, waterlogged: false
  }, message)
  await wall('none', true, 'isolated wall should have only a post')
  const planks = actor.version === '1.16.5' ? 'crimson_planks' : 'pale_oak_planks'
  await place(planks, 1, west)
  await place(planks, 1, east)
  await wall(enabled ? 'low' : 'none', !enabled, 'registered planks on either side should connect')
  await place(planks, 2, cap)
  await wall(enabled ? 'tall' : 'none', !enabled, 'registered plank cap should raise both arms')
  await dig(cap)
  await wall(enabled ? 'low' : 'none', !enabled, 'removing plank cap should recover both low arms')
  await dig(west)
  await dig(east)
  await wall('none', true, 'removing side planks should recover isolated wall')
  console.log(`PASS ${actor.version}: ${planks} beside and above masonry wall (neighbor flag ${enabled}).`)
  await place('cobblestone_wall', 1, west)
  await place('cobblestone_wall', 1, east)
  await wall(enabled ? 'low' : 'none', !enabled, 'straight wall should have two low arms and no post')
  await place('stone', 2, cap)
  await wall(enabled ? 'tall' : 'none', !enabled, 'full cap raises both arms without a post on a straight wall')
  await dig(cap)
  await wall(enabled ? 'low' : 'none', !enabled, 'removing cap should restore low arms and no post')
  await place('oak_slab', 2, cap)
  await checkProps(cap, { type: 'bottom' }, 'bottom wall cap slab')
  await wall(enabled ? 'tall' : 'none', !enabled, 'bottom slab covers the wall arm test')
  await dig(cap)
  const slabScaffold = cap.offset(0, 1, 0)
  await place('stone', 2, cap)
  await place('stone', 2, slabScaffold)
  await dig(cap)
  ladder(slabScaffold, 0, 'oak_slab')
  await checkProps(cap, { type: 'top' }, 'top wall cap slab')
  await wall(enabled ? 'low' : 'none', !enabled, 'top slab leaves the underside of its cell empty')
  await dig(slabScaffold)
  await dig(cap)
  console.log(`PASS ${actor.version}: ${enabled
    ? 'stair outer/inner corners and capped wall arm/post states update and restore for actor and observer'
    : 'disabled experiment leaves stairs and walls at their placement defaults'}.`)

  await dig(center)
  await place('oak_fence_gate', 1, center)
  const gate = inWall => checkProps(center, {
    facing: 'south', in_wall: inWall, open: false, powered: false
  }, 'fence gate disagrees with perpendicular wall supports')
  await gate(enabled)
  await checkProps(west, { east: enabled ? 'low' : 'none' }, 'west wall did not join gate hinge')
  await checkProps(east, { west: enabled ? 'low' : 'none' }, 'east wall did not join gate hinge')
  await dig(west)
  await gate(enabled)
  await dig(east)
  await gate(false)
  const axial = center.offset(0, 0, -1)
  await place('cobblestone_wall', 1, axial)
  await sendFence()
  await gate(false)
  await checkProps(axial, { south: 'none' }, 'wall in front of gate unexpectedly joined it')
  await place('cobblestone_wall', 1, east)
  await gate(enabled)
  await checkProps(east, { west: enabled ? 'low' : 'none' }, 'new side wall did not join gate')
  console.log(`PASS ${actor.version}: fence gate and walls join only at perpendicular hinges (neighbor flag ${enabled}).`)

  const snowFloor = at(-1, 3)
  const snow = snowFloor.offset(0, 1, 0)
  await place('ice', 0, snowFloor)
  ladder(snowFloor, 1, 'snow')
  await sendFence()
  assert.ok(states.every(client => block(client, snow)?.name === 'air'),
    'ice accepted a snow layer')
  await dig(snowFloor)
  await place('soul_sand', 0, snowFloor)
  ladder(snowFloor, 1, 'snow')
  await checkProps(snow, { layers: 1 }, 'soul sand rejected snow')
  for (let layers = 2; layers <= 8; layers++) {
    ladder(snow, 1, 'snow')
    await checkProps(snow, { layers }, 'snow layer count does not match stack')
  }
  ladder(snow, 1, 'snow')
  await checkProps(snow.offset(0, 1, 0), { layers: 1 }, 'full snow layers refused top snow')
  console.log(`PASS ${actor.version}: snow rejects ice, stacks on soul sand and supports a ninth layer above.`)

  const doorEast = at(2, -4)
  const doorWest = doorEast.offset(-1, 0, 0)
  await place('oak_door', 0, doorEast)
  await checkProps(doorEast, { facing: 'south', half: 'lower', hinge: 'left' }, 'first door hinge wrong')
  await place('spruce_door', 0, doorWest)
  await checkProps(doorWest, { facing: 'south', half: 'lower', hinge: 'right' },
    'adjacent mixed-wood door did not pair opposite hinges')
  await checkProps(doorWest.offset(0, 1, 0), { half: 'upper', hinge: 'right' },
    'upper mixed-wood door half lost hinge')
  const glassDoor = at(-2, -3)
  await place('glass', 0, glassDoor.offset(-1, 0, 0))
  await place('birch_door', 0, glassDoor)
  await checkProps(glassDoor, { facing: 'south', half: 'lower', hinge: 'right' },
    'clear glass did not count as a full collision cube for hinge')
  console.log(`PASS ${actor.version}: door hinges account for mixed woods and full glass.`)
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
