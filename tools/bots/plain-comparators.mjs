// Exercise opt-in directional redstone comparators with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_COMPARATORS_BINARY=/path/to/morecore node tools/bots/plain-comparators.mjs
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

const comparatorDoorFixture = process.env.MC_PLAIN_COMPARATOR_DOOR
const comparatorTrapdoorFixture = process.env.MC_PLAIN_COMPARATOR_WOOD_TRAPDOOR === '1'
const comparatorGateFixture = process.env.MC_PLAIN_COMPARATOR_FENCE_GATE === '1'
const comparatorPistonFixture = process.env.MC_PLAIN_COMPARATOR_PISTON === '1'
const comparatorBellFixture = process.env.MC_PLAIN_COMPARATOR_BELL === '1'
const comparatorBulbFixture = process.env.MC_PLAIN_COMPARATOR_COPPER_BULB === '1'
const hopperFixture = process.env.MC_PLAIN_COMPARATOR_HOPPER_LOCK === '1'
const bulbRepeaterFixture = process.env.MC_PLAIN_COPPER_BULB_REPEATER === '1'
const bulbWeightedPlateFixture = process.env.MC_PLAIN_COPPER_BULB_WEIGHTED_PLATE === '1'
const bulbPlateFixture = bulbWeightedPlateFixture || process.env.MC_PLAIN_COPPER_BULB_PLATE === '1'
const bulbButtonFixture = process.env.MC_PLAIN_COPPER_BULB_BUTTON === '1'
const bulbLeverFixture = process.env.MC_PLAIN_COPPER_BULB_LEVER === '1'
const bulbFixture = bulbPlateFixture || bulbButtonFixture || bulbLeverFixture || process.env.MC_PLAIN_COPPER_BULB === '1'
const anchorFixture = process.env.MC_PLAIN_COMPARATORS_ANCHOR === '1'
const rearSwitchFixture = process.env.MC_PLAIN_COMPARATOR_REAR_SWITCHES === '1'
const composterSignalFixture = process.env.MC_PLAIN_COMPARATORS_COMPOSTER === '1'
const honeySignalFixture = process.env.MC_PLAIN_COMPARATORS_HONEY === '1'
const bottleFixture = process.env.MC_PLAIN_CAULDRON_BOTTLE === '1'
const bucketsFixture = process.env.MC_PLAIN_CAULDRON_BUCKETS === '1'
const powderCauldronFixture = process.env.MC_PLAIN_CAULDRON_POWDER_SNOW === '1'
const cauldronFixture = bottleFixture || bucketsFixture || powderCauldronFixture || process.env.MC_PLAIN_COMPARATORS_CAULDRON === '1'
const endFrameSignalFixture = process.env.MC_PLAIN_COMPARATORS_END_FRAME === '1'
const cakeFixture = process.env.MC_PLAIN_COMPARATORS_CAKE === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-comparators-'))
const binary = process.env.MC_PLAIN_COMPARATORS_BINARY
  ? resolve(process.env.MC_PLAIN_COMPARATORS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `CompareActor${index}`, level: 3 },
  { version, index, name: `CompareViewer${index}`, level: 3 }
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
    (endFrameSignalFixture ? 'multiworld = true\n' : '') +
    (honeySignalFixture ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block,minecraft:beehive[honey_level=3]"\n' : '') +
    (composterSignalFixture ? 'experimental-plain-composters = true\n' : '') +
    (composterSignalFixture && experimental ? 'experimental-composter-comparator = true\n' : '') +
    (!bulbFixture || experimental ? 'experimental-direct-redstone = true\n' : '') +
    (bulbPlateFixture ? 'experimental-pressure-plates = true\n' : '') +
    (bulbWeightedPlateFixture ? 'experimental-weighted-plates = true\n' : '') +
    (hopperFixture && experimental ? 'experimental-direct-hopper-lock = true\n' : '') +
    (comparatorDoorFixture === 'wood' && experimental ? 'experimental-direct-wooden-doors = true\n' : '') +
    (comparatorDoorFixture === 'iron' && experimental ? 'experimental-direct-iron-doors = true\n' : '') +
    (comparatorTrapdoorFixture && experimental ? 'experimental-direct-wooden-trapdoors = true\n' : '') +
    (comparatorPistonFixture && experimental ? 'experimental-empty-pistons = true\n' : '') +
    (comparatorGateFixture && experimental ? 'experimental-direct-fence-gates = true\n' : '') +
    (comparatorBellFixture ? 'experimental-floor-bell-ring = true\n' : '') +
    (experimental || composterSignalFixture || hopperFixture || comparatorPistonFixture || comparatorGateFixture || comparatorTrapdoorFixture || comparatorDoorFixture ? 'experimental-comparators = true\nexperimental-chests = true\n' +
      'experimental-chest-transfer = true\nexperimental-ground-items = true\n' : '') +
    ((rearSwitchFixture || endFrameSignalFixture || anchorFixture || cauldronFixture || composterSignalFixture || honeySignalFixture || bulbFixture || bulbRepeaterFixture) && !cakeFixture ? 'experimental-flat-wire = true\n' : '') +
    (bulbRepeaterFixture && experimental ? 'experimental-repeaters = true\n' : '') +
    (cakeFixture ? 'experimental-vitals = true\nexperimental-food = true\nexperimental-flat-wire = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Comparator fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], fence: 0, sequence: 0, packets: [], action: 0 }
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
  for (const kind of ['open_window', 'window_items', 'transaction']) {
    const observe = p => state.packets.push({ kind, ...p })
    if (kind === 'transaction') state.observeTransaction = observe
    bot._client.on(kind, observe)
  }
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
  const floorY = honeySignalFixture ? 5 : 4
  const anchor = [x, floorY, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mccompare_${state.name}_${++state.fence}`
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
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === (honeySignalFixture ? 'beehive' : 'grass_block'),
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 3, floorY, 10.5])])
  const comparator = new Vec3(Math.floor(x), 4, 7)
  const input = comparator.offset(0, 0, -1)
  const output = comparator.offset(0, 0, 1)
  const side = comparator.offset(1, 0, 0)
  const wrongOutput = comparator.offset(-1, 0, 0)
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const block = (state, position) => state.bot.blockAt(position)
  const both = predicate => states.every(predicate)
  const prop = (position, key, expected) => both(state =>
    String(block(state, position)?.getProperties()?.[key]) === String(expected))
  const powered = expected => prop(comparator, 'powered', expected)
  const lit = expected => prop(output, 'lit', expected)
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const use = (location, direction, cursor = [0.5, 0.5, 0.5]) => actor.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: cursor[0], cursorY: cursor[1], cursorZ: cursor[2],
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const clickComparator = () => {
    select(4)
    use(comparator, 1, [0.5, 1, 0.5])
  }
  const place = async (name, hotbar, position, blockName = name) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    select(hotbar)
    use(position.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => both(state => block(state, position)?.name === blockName),
      name + ' placement was not replicated to both clients')
  }
  const dig = async position => {
    actor.bot._client.write('block_dig', { status: 0, location: position, face: 1, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, position)?.name === 'air'), 'source removal missing on both clients')
  }
  const ground = actor.legacy ? { onGround: true } :
    { flags: { onGround: true, hasHorizontalCollision: false } }
  actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
  if (honeySignalFixture) {
    assert.ok(prop(input, 'honey_level', 3) && prop(side, 'honey_level', 3),
      'known side/rear honey fixtures were not loaded exactly')
    await dig(comparator)
    await dig(output)
    await place('comparator', 0, comparator)
    assert.ok(prop(comparator, 'facing', 'north') && prop(comparator, 'mode', 'compare'),
      'wrong placement geometry for honey fixture')
    await place('redstone', 1, output, 'redstone_wire')
    console.log(`CONTROL ${actor.version}: real comparator and output dust placed with exact rear honey level 3.`)
    const strength = level => prop(output, 'power', enabled ? level : 0) && powered(enabled && level !== 0)
    await wait(() => strength(3), 'known rear hive did not supply exact honey strength 3')
    select(4)
    await dig(input)
    await wait(() => strength(0), 'side hive incorrectly kept a signal after rear removal')
    assert.ok(prop(side, 'honey_level', 3))
    await place('bee_nest', 2, input)
    await sendFence()
    assert.ok(prop(input, 'honey_level', 0) && strength(0),
      'empty rear nest incorrectly supplied an analog signal')
    console.log(`PASS ${actor.version}: exact rear honey level, side rejection and empty nest (opt-in ${enabled}).`)
    return
  }
  await place('comparator', 0, comparator)
  assert.ok(prop(comparator, 'facing', 'north') && prop(comparator, 'mode', 'compare') &&
    powered(false), 'unexpected initial comparator geometry or mode')
  if (rearSwitchFixture) {
    await place('redstone', 1, output, 'redstone_wire')
    const exact = level => prop(output, 'power', level) && powered(level !== 0)
    const toggle = pos => { select(4); use(pos, 1, [0.5, 1, 0.5]) }
    await place('lever', 2, side)
    toggle(side)
    await wait(() => prop(side, 'powered', true), 'side switch did not physically toggle')
    await sendFence()
    assert.ok(exact(0), 'side switch alone falsely became a rear source')
    await dig(side)
    for (const name of ['lever', 'oak_button']) {
      await place(name, 2, input)
      assert.ok(prop(input, 'face', 'floor') && prop(input, 'powered', false) && exact(0),
        'rear switch or exact output was not initially off')
      toggle(input)
      await wait(() => prop(input, 'powered', true) && exact(enabled ? 15 : 0),
        `${name} press did not produce the expected rear output`, 1000)
      if (name === 'lever') toggle(input)
      await wait(() => prop(input, 'powered', false) && exact(0),
        `${name} release retained an incorrect comparator or wire state`)
      console.log(`PASS ${actor.version}: direct rear ${name} press/release (opt-in ${enabled}).`)
      await dig(input)
    }
    return
  }
  if (['iron', 'wood'].includes(comparatorDoorFixture)) {
    const name = comparatorDoorFixture === 'iron' ? 'iron_door' : 'oak_door'
    const upper = output.offset(0, 1, 0)
    const sideUpper = side.offset(0, 1, 0)
    await place(name, 1, output)
    await place(name, 2, side)
    await wait(() => prop(upper, 'half', 'upper') && prop(sideUpper, 'half', 'upper'), 'door pairs did not finish placement')
    const geometry = [output, upper].map(pos => {
      const props = block(actor, pos).getProperties()
      return [props.facing, props.hinge]
    })
    const exact = (open, power) => [output, upper].every((pos, i) => prop(pos, 'open', open) &&
      prop(pos, 'powered', power) && prop(pos, 'facing', geometry[i][0]) && prop(pos, 'hinge', geometry[i][1])) &&
      [side, sideUpper].every(pos => prop(pos, 'open', false) && prop(pos, 'powered', false))
    assert.ok(exact(false, false))
    for (const count of [1, 2]) {
      await place('cake', 3, input)
      await wait(() => powered(true), 'actual rear cake did not commit comparator level')
      console.log(`CONTROL ${actor.version}: actual cake-backed comparator points at a paired ${name} (flag ${enabled}, edge ${count}).`)
      await wait(() => exact(enabled, enabled), 'committed comparator output did not open only its opted-in paired door')
      if (enabled && count === 1 && name === 'oak_door') {
        select(4)
        use(output, 2, [0.5, 0.5, 0])
        await wait(() => exact(false, true), 'manual close did not survive the sampled high input')
      }
      select(4)
      await dig(input)
      await wait(() => powered(false) && exact(false, false), 'committed comparator zero did not release its door pair')
      await sendFence()
    }
    console.log(`PASS ${actor.version}: sampled comparator changes only exact aimed paired ${name} edges (flag ${enabled}).`)
    return
  }
  if (comparatorTrapdoorFixture) {
    await place('oak_trapdoor', 1, output)
    await place('oak_trapdoor', 2, side)
    const geometry = [propertyFor(output, 'facing'), propertyFor(output, 'half')]
    function propertyFor (pos, key) { return block(actor, pos)?.getProperties()?.[key] }
    const exact = (open, power) => prop(output, 'open', open) && prop(output, 'powered', power) &&
      prop(output, 'waterlogged', false) && prop(output, 'facing', geometry[0]) &&
      prop(output, 'half', geometry[1]) && prop(side, 'open', false) && prop(side, 'powered', false)
    assert.ok(exact(false, false))
    for (const count of [1, 2]) {
      await place('cake', 3, input)
      await wait(() => powered(true), 'actual rear cake did not commit comparator level')
      console.log(`CONTROL ${actor.version}: actual cake-backed comparator points at a trapdoor (flag ${enabled}, edge ${count}).`)
      await wait(() => exact(enabled, enabled), 'committed comparator output did not open only its opted-in trapdoor')
      if (enabled && count === 1) {
        select(4)
        use(output, 1, [0.5, 1, 0.5])
        await wait(() => exact(false, true), 'manual close did not survive the sampled high input')
      }
      select(4)
      await dig(input)
      await wait(() => powered(false) && exact(false, false), 'committed comparator zero did not release its trapdoor')
      await sendFence()
    }
    console.log(`PASS ${actor.version}: sampled comparator changes only exact aimed trapdoor edges (flag ${enabled}).`)
    return
  }
  if (comparatorGateFixture) {
    await place('oak_fence_gate', 1, output)
    await place('oak_fence_gate', 2, side)
    const exact = (open, power) => prop(output, 'open', open) && prop(output, 'powered', power) &&
      prop(side, 'open', false) && prop(side, 'powered', false)
    const geometry = [block(actor, output)?.getProperties()?.facing, block(actor, output)?.getProperties()?.in_wall]
    assert.ok(exact(false, false))
    for (const edge of [1, 2]) {
      await place('cake', 3, input)
      await wait(() => powered(true), 'actual rear cake did not commit comparator level')
      await sendFence()
      await wait(() => exact(enabled, enabled), 'known aimed comparator did not drive the opted-in gate')
      if (enabled && edge === 1) {
        select(4)
        use(output, 2, [0.5, 0.5, 0])
        await wait(() => exact(false, true), 'manual close did not survive positive analog power')
        await sendFence()
        assert.ok(exact(false, true))
      }
      select(4)
      await dig(input)
      await wait(() => powered(false) && exact(false, false), 'committed zero did not release its gate latch')
    }
    assert.ok(prop(output, 'facing', geometry[0]) && prop(output, 'in_wall', geometry[1]))
    console.log(`PASS ${actor.version}: sampled comparator drives only aimed gate edges (flag ${enabled}).`)
    return
  }
  if (comparatorPistonFixture) {
    const head = output.offset(0, 0, 1)
    const sideHead = side.offset(0, 0, 1)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const sideUntouched = () => prop(side, 'extended', false) && have(sideHead, 'air')
    const rests = () => prop(output, 'extended', false) && have(head, 'air') && sideUntouched()
    const isExtended = () => prop(output, 'extended', true) && have(head, 'piston_head') &&
      prop(head, 'facing', 'south') && prop(head, 'type', 'normal') && sideUntouched()
    actor.bot._client.write('look', { yaw: 180, pitch: 0, ...ground })
    await place('piston', 1, output)
    await place('piston', 2, side)
    assert.ok(rests() && prop(output, 'facing', 'south') && prop(side, 'facing', 'south'))
    const changes = states.map(() => [])
    for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_prev, next) => {
      if (next?.position.equals(output) && next.name === 'piston') changes[i].push(String(next.getProperties().extended))
    })
    for (const count of [1, 2]) {
      await place('cake', 3, input)
      await wait(() => powered(true), 'actual rear cake did not commit comparator level')
      console.log(`CONTROL ${actor.version}: actual cake-backed comparator points at a clear piston (flag ${enabled}, edge ${count}).`)
      await wait(() => enabled ? isExtended() : rests(), 'committed comparator output did not supply the exact opted-in stroke')
      select(4)
      await dig(input)
      await wait(() => powered(false) && rests(), 'zero sampled comparator output did not release its piston')
      await sendFence()
    }
    for (const transition of changes) assert.deepEqual(transition, enabled ? ['true', 'false', 'true', 'false'] : [])
    console.log(`PASS ${actor.version}: committed sampled comparator drives only aimed piston stroke (flag ${enabled}).`)
    return
  }
  if (comparatorBellFixture) {
    const sounds = states.map(() => [])
    const actions = states.map(() => [])
    for (const [i, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') sounds[i].push(event)
        })
      }
      state.bot._client.on('block_action', event => {
        if (output.equals(event.location) || side.equals(event.location)) actions[i].push(event)
      })
    }
    const rings = n => sounds.every(list => list.length === n) && actions.every(list => list.length === n)
    const bellOn = value => prop(output, 'powered', value) && prop(side, 'powered', false)
    for (const bell of [output, side]) {
      const floor = bell.offset(0, -1, 0)
      await dig(floor)
      await place('stone', 1, floor)
      await place('bell', 2, bell)
      assert.ok(prop(bell, 'attachment', 'floor') && prop(bell, 'facing', 'south'),
        'actual output and side floor bells did not mount in their expected direction')
    }
    assert.ok(bellOn(false) && rings(0), 'bell fixture already had power or sounds')
    await place('cake', 3, input)
    await wait(() => powered(enabled), 'rear cake did not cause expected comparator output')
    console.log(`CONTROL ${actor.version}: actual cake-backed comparator and two floor-mounted bells (flag ${enabled}).`)
    await sendFence()
    await wait(() => bellOn(enabled) && rings(enabled ? 1 : 0),
      'known output did not ring only the bell it faces')
    select(4)
    await dig(input)
    await wait(() => powered(false) && bellOn(false), 'zero analog did not clear bell latch')
    await sendFence()
    assert.ok(rings(enabled ? 1 : 0), 'zero analog rang the bell')
    await place('cake', 3, input)
    await wait(() => powered(enabled) && bellOn(enabled) && rings(enabled ? 2 : 0),
      'fresh committed comparator rise did not give one additional ring')
    await sendFence()
    assert.ok(rings(enabled ? 2 : 0), 'unexpected duplicate packets')
    for (const list of actions) {
      assert.ok(list.every(event => output.equals(event.location) && event.byte1 === 1 && event.byte2 === 3),
        'wrong bell received an action or output bell did not swing in its own facing')
    }
    console.log(`PASS ${actor.version}: committed comparator output rings only aimed bell on fresh edges (flag ${enabled}).`)
    return
  }
  if (comparatorBulbFixture) {
    const hasBulb = !!actor.bot.registry.itemsByName.waxed_oxidized_copper_bulb
    const rear = (lit, latch) => prop(output, 'lit', lit) && prop(output, 'powered', latch)
    const sideDark = () => prop(side, 'lit', false) && prop(side, 'powered', false)
    if (hasBulb) {
      await place('waxed_oxidized_copper_bulb', 1, output)
      await place('copper_bulb', 1, side)
      assert.ok(rear(false, false) && sideDark(), 'native output and side bulbs must start dark')
    } else assert.equal(actor.version, '1.16.5')
    await place('cake', 2, input)
    await wait(() => powered(enabled), 'actual comparator did not match opt-in with rear cake')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual north-facing comparator with rear cake and output-side modern bulb (flag ${enabled}).`)
    if (hasBulb) await wait(() => rear(enabled, enabled) && sideDark(), 'known analog failed to toggle only the output bulb')
    select(4)
    await dig(input)
    await wait(() => powered(false) && (!hasBulb || (rear(enabled, false) && sideDark())),
      'zero analog did not clear bulb latch while retaining light')
    await place('cake', 2, input)
    await wait(() => powered(enabled) && (!hasBulb || (rear(false, enabled) && sideDark())),
      'fresh comparator rise did not toggle bulb light off')
    console.log(`PASS ${actor.version}: scheduled comparator analog drives only an aimed bulb, once per rising edge (flag ${enabled}).`)
    return
  }
  if (hopperFixture) {
    await place('hopper', 1, output)
    await place('hopper', 1, side)
    const hopperReady = (pos, ready) => both(state => block(state, pos)?.name === 'hopper') &&
      prop(pos, 'enabled', ready) && prop(pos, 'facing', 'down')
    assert.ok(hopperReady(output, true) && hopperReady(side, true))
    await place('cake', 2, input)
    await wait(() => powered(true), 'actual comparator never emitted from rear cake')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual powered north-facing comparator with rear cake and independent side hopper.`)
    await wait(() => hopperReady(output, !enabled) && hopperReady(side, true),
      'only the exact analog-facing hopper should lock', 2500)
    select(4)
    await dig(input)
    await wait(() => powered(false) && hopperReady(output, true) && hopperReady(side, true),
      'scheduled zero comparator output did not clear the hopper lock')
    console.log(`PASS ${actor.version}: aligned known analog output locks the hopper and its zero clears the lock (flag ${enabled}).`)
    return
  }
  if (composterSignalFixture) {
    await place('redstone', 1, output, 'redstone_wire')
    await place('composter', 2, side)
    await place('composter', 2, input)
    const feed = new Item(actor.bot.registry.itemsByName.pumpkin_pie.id, 8)
    actor.bot._client.write('set_creative_slot', { slot: 39, item: Item.toNotch(feed) })
    select(3)
    const compost = position => use(position, 1, [0.5, 1, 0.5])
    const strength = level => prop(output, 'power', enabled ? level : 0) && powered(enabled && level !== 0)
    compost(side)
    await wait(() => prop(side, 'level', 1), 'side composter fixture did not fill')
    await sendFence()
    assert.ok(strength(0), 'side composter incorrectly supplied analog strength')
    for (let n = 1; n <= 7; ++n) {
      compost(input)
      await wait(() => prop(input, 'level', n), `rear composter did not reach level ${n}`)
      await wait(() => strength(n), `rear composter did not emit exact strength ${n}`)
    }
    await wait(() => prop(input, 'level', 8) && strength(8),
      'maturation did not publish composter level and wire strength eight', 8000)
    select(4)
    compost(input)
    await wait(() => prop(input, 'level', 0) && strength(0), 'empty composter did not reset the rear strength')
    assert.ok(prop(side, 'level', 1))
    console.log(`PASS ${actor.version}: ${enabled ? 'rear composter emits exact levels 0 through 8; side is inert' : 'composter analog disabled even with working comparator and composter'}.`)
    return
  }
  if (bulbRepeaterFixture) {
    if (!actor.bot.registry.itemsByName.copper_bulb) {
      assert.equal(actor.version, '1.16.5', 'expected copper bulbs in both modern clients')
      return
    }
    const aimed = input.offset(-1, 0, 0)
    const aimedSource = aimed.offset(-1, 0, 0)
    const wrong = input.offset(1, 0, 0)
    const wrongSource = wrong.offset(0, 0, -1)
    await place('redstone', 1, output, 'redstone_wire')
    await place('copper_bulb', 2, input)
    await place('repeater', 2, wrong)
    actor.bot._client.write('look', { yaw: -90, pitch: 0, ...ground })
    await place('repeater', 2, aimed)
    assert.ok(prop(aimed, 'facing', 'west') && prop(wrong, 'facing', 'north'), 'wrong repeater mount')
    const bulb = (lit, latch) => prop(input, 'lit', lit) && prop(input, 'powered', latch)
    const analog = lit => powered(lit) && prop(output, 'power', lit ? 15 : 0)
    await place('redstone_block', 3, wrongSource)
    await wait(() => prop(wrong, 'powered', enabled), 'off-axis control repeater did not power')
    await sendFence()
    assert.ok(bulb(false, false) && analog(false), 'off-axis repeater toggled bulb')
    await place('redstone_block', 3, aimedSource)
    await wait(() => prop(aimed, 'powered', enabled), 'aimed repeater did not power')
    await sendFence()
    assert.ok(bulb(enabled, enabled), 'scheduled aimed repeater did not toggle bulb')
    await wait(() => analog(enabled), 'lit bulb did not propagate analog through comparator')
    select(4)
    await dig(aimedSource)
    await wait(() => prop(aimed, 'powered', false), 'aimed repeater did not release')
    await sendFence()
    assert.ok(bulb(enabled, false) && analog(enabled), 'falling repeater edge did not retain bulb light')
    await place('redstone_block', 3, aimedSource)
    await wait(() => prop(aimed, 'powered', enabled), 'second pulse did not power aimed repeater')
    await sendFence()
    assert.ok(bulb(false, enabled), 'fresh repeater edge did not toggle bulb off')
    await wait(() => analog(false), 'dark bulb did not retire analog output')
    console.log(`PASS ${actor.version}: scheduled repeater edges drive the bulb latch and comparator, only when aimed (flag ${enabled}).`)
    return
  }
  if (bulbPlateFixture) {
    const plate = input.offset(-1, 0, 0)
    const plateOn = value => bulbWeightedPlateFixture ? prop(plate, 'power', value ? 1 : 0) : prop(plate, 'powered', value)
    const rear = (lit, latch) => prop(input, 'lit', lit) && prop(input, 'powered', latch)
    const analog = lit => powered(lit) && prop(output, 'power', lit ? 15 : 0)
    const hasBulb = !!actor.bot.registry.itemsByName.waxed_oxidized_copper_bulb
    await place(bulbWeightedPlateFixture ? 'light_weighted_pressure_plate' : 'stone_pressure_plate', 3, plate)
    if (hasBulb) {
      await place('redstone', 1, output, 'redstone_wire')
      await place('waxed_oxidized_copper_bulb', 2, input)
      assert.ok(rear(false, false) && analog(false), 'actual initial dark bulb and comparator fixture missing')
    } else assert.equal(actor.version, '1.16.5')
    const step = () => positionPacket(actor, [plate.x + 0.5, plate.y, plate.z + 0.5], true)
    const leave = () => positionPacket(actor, anchor, true)
    step()
    if (bulbWeightedPlateFixture && !enabled) {
      // The resolver disables weighted runtime together with direct redstone.
      await sendFence()
      assert.ok(plateOn(false) && (!hasBulb || (rear(false, false) && analog(false))),
        'weighted plate or experimental bulb changed with direct redstone disabled')
      console.log(`PASS ${actor.version}: weighted plate and bulb stay inactive with shared redstone opt-in disabled.`)
      return
    }
    await wait(() => plateOn(true), 'actual pressure plate did not register the step')
    console.log(`CONTROL ${actor.version}: direct player step committed adjacent ${bulbWeightedPlateFixture ? 'weighted' : 'ordinary'} pressure plate (flag ${enabled}).`)
    if (hasBulb) await wait(() => rear(enabled, enabled) && analog(enabled), 'first plate edge did not toggle bulb and comparator')
    if (bulbWeightedPlateFixture) {
      positionPacket(viewer, [plate.x + 0.75, plate.y, plate.z + 0.75], true)
      await wait(() => prop(plate, 'power', 2), 'second actual player did not increase light plate strength')
      assert.ok(!hasBulb || (rear(enabled, enabled) && analog(enabled)),
        'nonzero plate strength change reset the bulb latch or light')
      positionPacket(viewer, [x + 3, floorY, 10.5], true)
      await wait(() => plateOn(true), 'light plate did not return to strength one with first player still there')
      assert.ok(!hasBulb || (rear(enabled, enabled) && analog(enabled)),
        'decreasing nonzero plate strength reset the bulb latch or light')
    }
    leave()
    await wait(() => plateOn(false), 'actual pressure plate did not release')
    if (hasBulb) await wait(() => rear(enabled, false) && analog(enabled), 'plate release changed light instead of only the latch')
    step()
    await wait(() => plateOn(true), 'actual second step did not press the plate')
    if (hasBulb) await wait(() => rear(false, enabled) && analog(false), 'second plate edge did not reset the light and comparator')
    leave()
    await wait(() => plateOn(false) && (!hasBulb || rear(false, false)), 'second release did not settle dark/idle')
    console.log(`PASS ${actor.version}: plate contact/leave and fresh edge obey bulb opt-in (flag ${enabled}).`)
    return
  }
  if (bulbFixture) {
    if (!actor.bot.registry.itemsByName.copper_bulb) {
      assert.equal(actor.version, '1.16.5', 'expected copper bulbs in both modern clients')
      if (bulbButtonFixture) {
        const button = input.offset(-1, 0, 0)
        await place('oak_button', 1, button)
        select(4)
        use(button, 1, [0.5, 1, 0.5])
        await wait(() => prop(button, 'powered', true), 'legacy actual button control did not press')
        await wait(() => prop(button, 'powered', false), 'legacy button did not release')
        console.log('PASS 1.16.5: actual legacy button presses and releases; copper bulb is unavailable.')
      }
      if (bulbLeverFixture) {
        const lever = input.offset(-1, 0, 0)
        await place('lever', 1, lever)
        select(4)
        use(lever, 1, [0.5, 1, 0.5])
        await wait(() => prop(lever, 'powered', true), 'legacy actual lever control did not toggle')
        console.log('PASS 1.16.5: actual legacy lever works; copper bulb is unavailable.')
      }
      return
    }
    const rearName = 'waxed_oxidized_copper_bulb'
    const sideName = 'copper_bulb'
    const first = input.offset(-1, 0, 0)
    const second = input.offset(0, 1, 0)
    const sideSource = side.offset(1, 0, 0)
    await place('redstone', 1, output, 'redstone_wire')
    await place(sideName, 2, side)
    await place(rearName, 2, input)
    const bulb = (pos, name, lit, latch) => both(state => block(state, pos)?.name === name) &&
      prop(pos, 'lit', lit) && prop(pos, 'powered', latch)
    const rear = (lit, latch) => bulb(input, rearName, lit, latch)
    const analog = lit => powered(lit) && prop(output, 'power', lit ? 15 : 0)
    const clear = async pos => { select(4); await dig(pos); await sendFence() }
    assert.ok(rear(false, false) && analog(false), 'wrong initial bulb or circuit')
    await place('redstone_block', 3, sideSource)
    await sendFence()
    assert.ok(bulb(side, sideName, enabled, enabled) && analog(false),
      'side bulb did not toggle or incorrectly counted as rear input')
    await clear(sideSource)
    assert.ok(bulb(side, sideName, enabled, false) && analog(false), 'side bulb light did not retain')
    if (bulbButtonFixture) {
      await place('oak_button', 3, first)
      const tap = () => { select(4); use(first, 1, [0.5, 1, 0.5]) }
      assert.ok(prop(first, 'powered', false) && rear(false, false) && analog(false))
      tap()
      await wait(() => prop(first, 'powered', true), 'adjacent button did not press')
      console.log(`CONTROL ${actor.version}: actual adjacent button committed beside a native dark bulb.`)
      await wait(() => prop(first, 'powered', true) && rear(enabled, enabled) && analog(enabled),
        'first button rising edge did not toggle bulb and comparator', 1000)
      tap()
      await sendFence()
      assert.ok(rear(enabled, enabled) && analog(enabled), 'held button toggled twice')
      await wait(() => prop(first, 'powered', false) && rear(enabled, false) && analog(enabled),
        'button timeout did not release latch while retaining light')
      tap()
      await wait(() => prop(first, 'powered', true) && rear(false, enabled) && analog(false),
        'second fresh button pulse did not clear bulb and analog output')
      await wait(() => prop(first, 'powered', false) && rear(false, false) && analog(false),
        'second release did not settle to dark/idle')
      console.log(`PASS ${actor.version}: adjacent timed button toggles the bulb once per rising edge (flag ${enabled}).`)
      return
    }
    if (bulbLeverFixture) {
      await place('lever', 3, first)
      const toggle = () => { select(4); use(first, 1, [0.5, 1, 0.5]) }
      assert.ok(prop(first, 'powered', false) && rear(false, false) && analog(false))
      toggle()
      await wait(() => prop(first, 'powered', true), 'actual adjacent lever did not switch on')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual adjacent lever commits powered beside a real dark waxed bulb after ordinary source controls.`)
      await wait(() => rear(enabled, enabled) && analog(enabled), 'adjacent lever did not toggle the exact bulb and its comparator')
      await place('redstone_block', 3, second)
      toggle()
      await wait(() => prop(first, 'powered', false), 'actual adjacent lever did not switch off')
      assert.ok(rear(enabled, enabled) && analog(enabled), 'removing one of two sources toggled stored light')
      await clear(second)
      await wait(() => rear(enabled, false) && analog(enabled), 'last input loss erased retained bulb light')
      toggle()
      await wait(() => prop(first, 'powered', true) && rear(false, enabled) && analog(false),
        'fresh lever edge failed to extinguish retained light')
      console.log(`PASS ${actor.version}: actual lever toggles stored bulb light on nonredundant rising edges (opt-in ${enabled}).`)
      return
    }
    await place('redstone_block', 3, first)
    await sendFence()
    assert.ok(rear(enabled, enabled), 'rear bulb did not latch on rising power')
    await wait(() => analog(enabled), 'rear bulb did not send expected scheduled comparator signal')
    await place('redstone_block', 3, second)
    await clear(first)
    assert.ok(rear(enabled, enabled) && analog(enabled), 'redundant source toggled the bulb')
    await clear(second)
    assert.ok(rear(enabled, false) && analog(enabled), 'losing power erased retained light or output')
    await place('redstone_block', 3, first)
    await sendFence()
    assert.ok(rear(false, enabled), 'second rising edge did not toggle the stored light off')
    await wait(() => analog(false), 'dark bulb did not retire comparator output')
    assert.ok(bulb(side, sideName, enabled, false), 'rear circuit changed side bulb')
    console.log(`PASS ${actor.version}: copper bulbs retain light, retrigger only on rising power and drive rear comparator 15/0 (flag ${enabled}).`)
    return
  }
  if (endFrameSignalFixture) {
    await place('redstone', 1, output, 'redstone_wire')
    await place('end_portal_frame', 2, side)
    await place('end_portal_frame', 2, input)
    const strength = level => prop(output, 'power', enabled ? level : 0) && powered(enabled && level !== 0)
    assert.ok(prop(side, 'eye', false) && prop(input, 'eye', false) && strength(0))
    const eye = new Item(actor.bot.registry.itemsByName.ender_eye.id, 2)
    actor.bot._client.write('set_creative_slot', { slot: 41, item: Item.toNotch(eye) })
    select(5)
    use(side, 1, [0.5, 1, 0.5])
    await wait(() => prop(side, 'eye', true), 'actual side End frame did not accept the eye')
    await sendFence()
    assert.ok(strength(0), 'side eye incorrectly supplied a comparator signal')
    use(input, 1, [0.5, 1, 0.5])
    await wait(() => prop(input, 'eye', true), 'actual rear End frame did not accept the eye')
    console.log(`CONTROL ${actor.version}: real Eye of Ender inserted into the native rear frame after side-signal control.`)
    await wait(() => strength(15), 'rear frame eye did not provide exact comparator strength 15')
    await sendFence()
    await dig(input)
    await wait(() => strength(0), 'direct rear frame removal did not clear analog output')
    assert.ok(prop(side, 'eye', true), 'rear removal disturbed the isolated side frame')
    console.log(`PASS ${actor.version}: ${enabled ? 'actual rear End frame eye emits 15; side frame is inert' : 'frame insertion works while comparator is disabled'}.`)
    return
  }
  if (anchorFixture) {
    await place('redstone', 1, output, 'redstone_wire')
    await place('respawn_anchor', 2, side)
    await place('respawn_anchor', 2, input)
    assert.ok(prop(side, 'charges', 0) && prop(input, 'charges', 0))
    const glowstone = new Item(actor.bot.registry.itemsByName.glowstone.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 41, item: Item.toNotch(glowstone) })
    select(5)
    use(side, 1, [0.5, 1, 0.5])
    await wait(() => prop(side, 'charges', 1), 'side anchor did not charge')
    await sendFence()
    assert.ok(powered(false) && prop(output, 'power', 0), 'side anchor emitted analog input')
    for (const [charge, strength] of [[1, 3], [2, 7], [3, 11], [4, 15]]) {
      use(input, 1, [0.5, 1, 0.5])
      await wait(() => prop(input, 'charges', charge) && prop(output, 'power', enabled ? strength : 0),
        `charge ${charge} did not yield rear strength ${strength} with flag ${enabled}`)
    }
    use(input, 1, [0.5, 1, 0.5])
    await sendFence()
    assert.ok(prop(input, 'charges', 4) && both(state => block(state, input.offset(0, 1, 0))?.name === 'air'),
      'full anchor should consume the interaction without creating a glowstone block')
    await dig(input)
    await wait(() => powered(false) && prop(output, 'power', 0), 'removal did not clear the rear anchor signal')
    console.log(`PASS ${actor.version}: all four Creative anchor charges, exact rear strengths and no side signal (comparator flag ${enabled}).`)
    return
  }
  if (cauldronFixture) {
    await place('redstone', 1, output, 'redstone_wire')
    const waterName = actor.legacy ? 'cauldron' : 'water_cauldron'
    const full = pos => both(state => block(state, pos)?.name === waterName) && prop(pos, 'level', 3)
    const empty = pos => both(state => block(state, pos)?.name === 'cauldron') &&
      (!actor.legacy || prop(pos, 'level', 0))
    await place('cauldron', 2, side)
    await place('cauldron', 2, input)
    assert.ok(empty(side) && empty(input))
    const bucket = new Item(actor.bot.registry.itemsByName.water_bucket.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 41, item: Item.toNotch(bucket) })
    select(5)
    use(side, 1, [0.5, 1, 0.5])
    await wait(() => full(side), 'contained water bucket fill did not replicate')
    await sendFence()
    assert.ok(powered(false) && prop(output, 'power', 0), 'side full cauldron must not power comparator')
    use(input, 1, [0.5, 1, 0.5])
    await wait(() => full(input) && powered(enabled) && prop(output, 'power', enabled ? 3 : 0),
      'second fill with the same Creative bucket must raise only direct rear output to 3')
    use(input, 1, [0.5, 1, 0.5])
    await sendFence()
    assert.ok(full(input) && prop(output, 'power', enabled ? 3 : 0), 'repeated full fill must be idempotent')
    if (powderCauldronFixture) {
      const put = (slot, name) => {
        const tool = new Item(actor.bot.registry.itemsByName[name].id, 1)
        actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(tool) })
      }
      const click = (slot, pos = input) => { select(slot); use(pos, 1, [0.5, 1, 0.5]) }
      put(7, 'bucket')
      const powderId = actor.bot.registry.itemsByName.powder_snow_bucket
      if (!actor.legacy) {
        assert.ok(powderId, 'native powder snow bucket item is required')
        put(6, 'powder_snow_bucket')
        click(6)
        await sendFence()
        assert.ok(full(input) && prop(output, 'power', enabled ? 3 : 0), 'powder bucket overwrote water')
      } else {
        assert.equal(powderId, undefined, 'legacy must not expose the later powder snow bucket')
      }
      click(7)
      await wait(() => empty(input) && powered(false) && prop(output, 'power', 0),
        'ordinary empty bucket did not drain the water control')
      if (actor.legacy) {
        assert.ok(full(side), 'legacy adjacent water control changed')
        console.log('PASS 1.16.5: ordinary water cauldron still drains and powder bucket is unavailable.')
        return
      }
      const snow = () => both(state => block(state, input)?.name === 'powder_snow_cauldron') && prop(input, 'level', 3)
      click(6)
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual powder snow bucket use after successful water fill/drain on rear cauldron.`)
      await wait(() => snow() && powered(enabled) && prop(output, 'power', enabled ? 3 : 0),
        'powder snow bucket did not fill the rear cauldron with exact level 3')
      click(6)
      click(5)
      await sendFence()
      assert.ok(snow() && prop(output, 'power', enabled ? 3 : 0), 'refill or water changed powder snow state or output')
      click(7)
      await wait(() => empty(input) && powered(false) && prop(output, 'power', 0),
        'empty bucket did not drain full powder snow and release comparator')
      assert.ok(full(side), 'contained powder bucket action altered a separate water cauldron')
      console.log(`PASS ${actor.version}: full powder snow fills and drains with exact rear comparator output (flag ${enabled}).`)
      return
    }
    if (bucketsFixture) {
      for (const [slot, name] of [[6, 'lava_bucket'], [7, 'bucket'], [8, 'glass_bottle']]) {
        const tool = new Item(actor.bot.registry.itemsByName[name].id, 1)
        actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(tool) })
      }
      const click = (slot, pos = input) => { select(slot); use(pos, 1, [0.5, 1, 0.5]) }
      click(6)
      await sendFence()
      assert.ok(full(input), 'lava overwrote water')
      click(7)
      await wait(() => empty(input) && powered(false) && prop(output, 'power', 0),
        'empty bucket did not drain full water and release comparator')
      click(6)
      const lava = () => both(state => block(state, input)?.name === 'lava_cauldron')
      if (!actor.legacy) {
        await wait(() => lava() && powered(enabled) && prop(output, 'power', enabled ? 3 : 0),
          'contained lava did not power rear comparator')
        click(5)
        await sendFence()
        assert.ok(lava(), 'water overwrote lava')
        click(7)
        await wait(() => empty(input) && powered(false) && prop(output, 'power', 0),
          'empty bucket did not drain lava and release comparator')
      } else {
        await sendFence()
        assert.ok(empty(input) && prop(output, 'power', 0), 'legacy lava placement should not run')
      }
      click(5)
      await wait(() => full(input), 'water refill did not restore the full volume')
      click(8)
      await wait(() => both(state => block(state, input)?.name === waterName) && prop(input, 'level', 2),
        'glass bottle did not prepare a partial water fill')
      click(7)
      await sendFence()
      assert.ok(prop(input, 'level', 2), 'bucket drained an incomplete water fill')
      assert.ok(full(side), 'contained bucket action altered a separate cauldron')
      console.log(`PASS ${actor.version}: Creative bucket transfers only full supported cauldron volumes; no fluid mixing, rear power clears (comparator ${enabled}).`)
      return
    }
    if (bottleFixture) {
      const bottle = new Item(actor.bot.registry.itemsByName.glass_bottle.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 41, item: Item.toNotch(bottle) })
      await sendFence()
      for (const level of [2, 1, 0]) {
        use(input, 1, [0.5, 1, 0.5])
        await wait(() => (level === 0 ? empty(input) :
          both(state => block(state, input)?.name === waterName) && prop(input, 'level', level)) &&
          powered(enabled && level > 0) && prop(output, 'power', enabled ? level : 0),
        `bottle did not lower water and rear signal to ${level}`)
      }
      use(input, 1, [0.5, 1, 0.5])
      await sendFence()
      assert.ok(empty(input) && full(side) && prop(output, 'power', 0), 'empty use altered unrelated state')
      assert.ok(!actor.bot.inventory.slots.some(item => item?.name === 'potion'), 'Creative action must not mint a potion')
      console.log(`PASS ${actor.version}: a single Creative glass bottle drains water one layer at a time; direct rear analog reaches 2,1,0 with comparator flag ${enabled}; empty and side stay unchanged.`)
      return
    }
    await dig(input)
    await wait(() => powered(false) && prop(output, 'power', 0), 'removal did not clear the rear output')
    assert.ok(full(side), 'must not change side cauldron')
    console.log(`PASS ${actor.version}: contained Creative cauldron fill preserves the bucket, rear emits 3 (comparator flag ${enabled}), side emits 0, and removal clears power.`)
    return
  }
  if (cakeFixture) {
    await place('redstone', 1, output, 'redstone_wire')
    await place('cake', 2, side)
    await sendFence()
    assert.ok(powered(false) && prop(output, 'power', 0), 'side cake should not emit into comparator')
    await place('cake', 2, input)
    await wait(() => powered(enabled) && prop(output, 'power', enabled ? 14 : 0),
      'only the direct rear cake should emit 14 at full size')
    if (enabled) {
      clickComparator()
      await wait(() => prop(comparator, 'mode', 'subtract') && prop(output, 'power', 14),
        'side cake incorrectly subtracted from the exact rear strength')
    }
    select(4)
    const vitals = []
    actor.bot._client.on('update_health', packet => vitals.push([packet.food, packet.foodSaturation]))
    const observed = (food, sat) => vitals.at(-1)?.[0] === food && Math.abs(vitals.at(-1)?.[1] - sat) < 0.00001
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'cake eater did not enter Survival')
    for (const [amount, food] of [[20, 20], [20, 15], [20, 10], [16, 6]]) {
      actor.bot.chat('/morecore test-vitals exhaust ' + amount)
      await wait(() => observed(food, 0), 'could not prepare hungry cake eater')
    }
    for (let bites = 1; bites <= 7; bites++) {
      use(input, 1)
      await wait(() => observed(6 + bites * 2, bites * 0.4) &&
        (bites < 7 ? prop(input, 'bites', bites) : both(state => block(state, input)?.name === 'air')),
      'cake click did not consume one slice')
      await wait(() => prop(output, 'power', enabled ? (7 - bites) * 2 : 0) &&
        powered(enabled && bites < 7), 'comparator strength did not follow remaining cake')
      assert.ok(prop(side, 'bites', 0))
    }
    if (actor.bot.registry.itemsByName.red_candle) {
      actor.bot.chat('/gamemode creative')
      await wait(() => actor.bot.game.gameMode === 'creative', 'could not decorate plain cake for comparator')
      await place('cake', 2, input)
      const candle = new Item(actor.bot.registry.itemsByName.red_candle.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 41, item: Item.toNotch(candle) })
      select(5)
      use(input, 1)
      await wait(() => both(state => block(state, input)?.name === 'red_candle_cake') &&
        prop(output, 'power', enabled ? 14 : 0), 'candle cake must still emit 14 at the comparator rear')
    }
    console.log(`PASS ${actor.version}: direct rear cake strength reads 14…0 step by step, candle cakes 14 (comparator flag ${enabled}), never side cake.`)
    return
  }
  await place('redstone_lamp', 1, output)
  await place('redstone_lamp', 1, wrongOutput)
  assert.ok(lit(false) && prop(wrongOutput, 'lit', false), 'both lamps must start dark')
  const history = []
  actor.bot.on('blockUpdate', (_old, next) => {
    if (!next) return
    const relevant = [
      ['input', input], ['comparator', comparator], ['output', output]
    ].find(([, pos]) => next.position.equals(pos))
    if (relevant) history.push({
      key: relevant[0], name: next.name, ...next.getProperties(), at: performance.now()
    })
  })

  if (!enabled) {
    clickComparator()
    await place('redstone_block', 2, input)
    await sleep(350)
    await sendFence()
    assert.ok(prop(comparator, 'mode', 'compare') && powered(false) && lit(false),
      'comparator changed mode or powered the lamp despite default-off flag')
    console.log(`PASS ${actor.version}: comparators remain disabled when only block use and direct redstone are enabled.`)
    return
  }

  await place('redstone_block', 2, side)
  await sleep(250)
  assert.ok(powered(false) && lit(false) && prop(wrongOutput, 'lit', false),
    'side input alone must not power the comparator or either lamp')

  await place('redstone_block', 2, input)
  await wait(() => powered(true) && lit(true),
    'equal rear and side signal should pass in compare mode', 900)
  assert.ok(prop(wrongOutput, 'lit', false), 'side lamp incorrectly received comparator output')
  const riseSource = history.find(e => e.key === 'input' && e.name === 'redstone_block')?.at
  const risePowered = history.find(e => e.key === 'comparator' && String(e.powered) === 'true')?.at
  assert.ok(Number.isFinite(riseSource) && Number.isFinite(risePowered), 'missing actor timing samples')
  const delay = risePowered - riseSource
  assert.ok(delay >= 45, 'comparator powered in the source-placement tick: ' + Math.round(delay))

  const fallMark = history.length
  clickComparator()
  await wait(() => prop(comparator, 'mode', 'subtract'), 'right click did not change mode')
  await wait(() => powered(false), 'equal side signal did not subtract output to zero', 900)
  await wait(() => lit(false), 'front lamp did not finish its separate off delay', 900)
  const fallEvents = history.slice(fallMark)
  const darkComparator = fallEvents.find(e => e.key === 'comparator' && String(e.powered) === 'false')?.at
  const darkLamp = fallEvents.find(e => e.key === 'output' && String(e.lit) === 'false')?.at
  assert.ok(darkLamp - darkComparator >= 90, 'lamp went dark before its separate delayed update')
  assert.ok(prop(wrongOutput, 'lit', false), 'side lamp lit on a comparator mode change')

  await dig(side)
  await wait(() => powered(true) && lit(true), 'subtract mode with no side input did not restore output')
  assert.ok(prop(comparator, 'mode', 'subtract') && prop(wrongOutput, 'lit', false))
  clickComparator()
  await wait(() => prop(comparator, 'mode', 'compare'), 'second right click did not restore compare')
  await dig(input)
  await wait(() => powered(false) && lit(false), 'removing rear source did not release output')
  assert.ok(prop(wrongOutput, 'lit', false), 'side lamp must stay dark')
  // Ordinary volatile chest inventory is an analog backend, not a power block.
  // Capture observable contents rather than assuming a trusted item was inserted.
  await place('chest', 3, input)
  await sleep(220)
  assert.ok(powered(false) && lit(false), 'empty chest emitted a signal')
  select(4)
  const stone = actor.bot.registry.itemsByName.stone.id
  actor.bot.chat('/morecore test-item stone 5')
  await sendFence()
  positionPacket(actor, [x + 2, 4, 5.5], true)
  await wait(() => actor.bot.inventory.slots.some(item => item?.name === 'stone' && item.count === 5),
    'did not collect the trusted analog fixture stock')
  positionPacket(actor, anchor, true)
  await sendFence()
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter chest transfer game mode')
  await sendFence()
  if (actor.legacy) {
    actor.bot._client.removeAllListeners('transaction')
    actor.bot._client.on('transaction', actor.observeTransaction)
  }
  const contents = (mark, id) => actor.packets.slice(mark)
    .find(p => p.kind === 'window_items' && p.windowId === id)
  const opening = actor.packets.length
  use(input, 2, [0.5, 0.5, 0])
  const open = () => actor.packets.slice(opening).find(p => p.kind === 'open_window')
  await wait(open, 'input chest did not open')
  const id = open().windowId
  await wait(() => contents(opening, id), 'input chest did not return slots')
  let window = contents(opening, id)
  assert.equal(window.items.length, 63)
  const stoneCount = item => item?.itemId === stone ? item.itemCount : 0
  const source = window.items.findIndex((item, slot) => slot >= 27 && stoneCount(item) === 5)
  assert.ok(source >= 27 && !window.items.slice(0, 27).some(stoneCount))
  const shift = async slot => {
    const mark = actor.packets.length
    const action = ++actor.action
    const click = { windowId: id, slot, mouseButton: 0, mode: 1 }
    if (actor.legacy) {
      actor.bot._client.write('window_click', { ...click, action, item: { present: false } })
      const ack = () => actor.packets.slice(mark).find(p =>
        p.kind === 'transaction' && p.windowId === id && p.action === action)
      await wait(ack, 'legacy comparator chest click was not acknowledged')
      assert.equal(ack().accepted, true, 'legacy comparator chest Shift was denied')
    } else {
      actor.bot._client.write('window_click', {
        ...click, stateId: window.stateId, changedSlots: [],
        cursorItem: actor.version === '1.21.4' ? { itemCount: 0 } : undefined
      })
    }
    await wait(() => contents(mark, id), 'comparator chest shift never returned contents')
    window = contents(mark, id)
  }
  await shift(source)
  assert.equal(stoneCount(window.items[0]), 5)
  assert.equal(stoneCount(window.items[source]), 0)
  await wait(() => powered(true) && lit(true), 'filled input chest did not power comparator and lamp')
  await shift(0)
  assert.equal(stoneCount(window.items[0]), 0)
  assert.equal(window.items.slice(27).reduce((sum, item) => sum + stoneCount(item), 0), 5)
  await wait(() => powered(false) && lit(false), 'drained input chest did not release comparator and lamp')
  assert.ok(prop(wrongOutput, 'lit', false), 'chest analog output drove a non-front lamp')
  console.log(`PASS ${actor.version}: compare/subtract follow rear and side inputs, front-only rise ~${Math.round(delay)}ms and separate lamp off delay; chest fill/drain sends analog output and observer agrees.`)
}

try {
  for (const experimental of [false, true]) {
    const server = await launch(experimental ? 'opt-in' : 'default-off', experimental)
    const runProfile = (_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), experimental)
    if (rearSwitchFixture) {
      for (const [i, version] of versions.entries()) await runProfile(version, i)
    } else {
      await Promise.all(versions.map(runProfile))
    }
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
