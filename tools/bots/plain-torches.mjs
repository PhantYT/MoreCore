// Exercise opt-in redstone torch inversion with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_TORCHES_BINARY=/path/to/morecore node tools/bots/plain-torches.mjs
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

const torchDoorFixture = process.env.MC_PLAIN_TORCH_IRON_DOOR === '1'
const torchBellFixture = process.env.MC_PLAIN_TORCH_BELL === '1'
const bulbTorchFixture = process.env.MC_PLAIN_COPPER_BULB_TORCH === '1'
const hopperTorchFixture = process.env.MC_PLAIN_TORCH_HOPPER_LOCK === '1'
const repeaterFixture = process.env.MC_PLAIN_TORCH_REPEATER === '1'
const plateFixture = process.env.MC_PLAIN_TORCH_PLATE === '1'
const comparatorFixture = process.env.MC_PLAIN_TORCH_COMPARATOR === '1'
const doubleSlabBackingFixture = process.env.MC_PLAIN_TORCH_DOUBLE_SLAB_BACKING === '1'
const stoneBackingFixture = doubleSlabBackingFixture || process.env.MC_PLAIN_TORCH_STONE_BACKING === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-torches-'))
const binary = process.env.MC_PLAIN_TORCHES_BINARY
  ? resolve(process.env.MC_PLAIN_TORCHES_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `TorchActor${index}`, level: 3 },
  { version, index, name: `TorchViewer${index}`, level: 3 }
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
    (comparatorFixture ? 'experimental-comparators = true\n' : '') +
    (plateFixture ? 'experimental-pressure-plates = true\n' : '') +
    (repeaterFixture ? 'experimental-repeaters = true\n' : '') +
    ((experimental || stoneBackingFixture || hopperTorchFixture || torchBellFixture || torchDoorFixture) ? 'experimental-redstone-torches = true\n' : '') +
    (experimental && torchDoorFixture ? 'experimental-direct-iron-doors = true\n' : '') +
    (experimental && torchBellFixture ? 'experimental-floor-bell-ring = true\n' : '') +
    (experimental && hopperTorchFixture ? 'experimental-direct-hopper-lock = true\n' : '') +
    (experimental && stoneBackingFixture ? 'experimental-neighbor-connections = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Torch fixture unexpectedly stopped') : undefined)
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
    const marker = `mctorch_${state.name}_${++state.fence}`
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
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const block = (state, position) => state.bot.blockAt(position)
  const both = predicate => states.every(predicate)
  const prop = (position, key, expected) => both(state =>
    String(block(state, position)?.getProperties()?.[key]) === String(expected))
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const use = (location, direction, cursor = [0.5, 0.5, 0.5]) => actor.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: cursor[0], cursorY: cursor[1], cursorZ: cursor[2],
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const place = async (name, hotbar, position, placement = null) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    select(hotbar)
    use(...(placement ?? [position.offset(0, -1, 0), 1, [0.5, 1, 0.5]]))
    const result = name === 'redstone_torch' && placement ? 'redstone_wall_torch' : name === 'redstone' ? 'redstone_wire' : name
    await wait(() => both(state => block(state, position)?.name === result),
      result + ' placement was not replicated to both clients')
  }

  const support = new Vec3(Math.floor(x), 4, 7)
  const torch = support.offset(1, 0, 0)
  const lever = support.offset(0, 1, 0)
  const lamp = support.offset(2, 0, 0)
  const mountName = doubleSlabBackingFixture ? 'stone_slab' : 'stone'
  const placeMount = async pos => {
    await place(mountName, 0, pos)
    if (doubleSlabBackingFixture) {
      use(pos, 1, [0.5, 1, 0.5])
      await wait(() => prop(pos, 'type', 'double') && prop(pos, 'waterlogged', false),
        'actual dry double stone slab mount did not form')
    }
  }
  await placeMount(support)
  await place('redstone_torch', 1, torch, [support, 5, [1, 0.5, 0.5]])
  if (torchBellFixture) {
    const output = lamp
    const decoy = output.offset(0, 0, -2)
    const toggle = () => { select(4); use(lever, 1, [0.5, 1, 0.5]) }
    await place('lever', 3, lever)
    toggle()
    await wait(() => prop(lever, 'powered', true) && prop(torch, 'lit', false),
      'actual switch did not schedule torch extinguish before test setup')
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    for (const bell of [output, decoy]) {
      const floor = bell.offset(0, -1, 0)
      actor.bot._client.write('block_dig', { status: 0, location: floor, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, floor)?.name === 'air'), 'could not open exact bell footing')
      await place('stone', 0, floor)
      await place('bell', 2, bell)
      assert.ok(prop(bell, 'attachment', 'floor') && prop(bell, 'facing', 'south'))
    }
    const sounds = states.map(() => [])
    const actions = states.map(() => [])
    for (const [i, state] of states.entries()) {
      state.bot._client.on('block_action', event => {
        if (output.equals(event.location) || decoy.equals(event.location)) actions[i].push(event)
      })
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') sounds[i].push(event)
        })
      }
    }
    const rings = n => actions.every(list => list.length === n) && sounds.every(list => list.length === n)
    const bellOn = value => prop(output, 'powered', value) && prop(decoy, 'powered', false)
    for (const count of [1, 2]) {
      assert.ok(prop(torch, 'lit', false) && bellOn(false) && rings(enabled ? count - 1 : 0))
      toggle()
      await wait(() => prop(lever, 'powered', false) && prop(torch, 'lit', true), 'scheduled torch relight missing')
      console.log(`CONTROL ${actor.version}: actual east-facing wall torch relit adjacent to bell (bell flag ${enabled}, edge ${count}).`)
      await wait(() => bellOn(enabled) && rings(enabled ? count : 0), 'adjacent bell did not detect only the torch rising edge')
      toggle()
      await wait(() => prop(lever, 'powered', true) && prop(torch, 'lit', false) && bellOn(false),
        'scheduled extinguish did not release the previously powered bell')
      await sendFence()
      assert.ok(rings(enabled ? count : 0), 'fall caused a ring')
    }
    assert.ok(actions.every(list => list.every(packet => output.equals(packet.location) && packet.byte1 === 1 && packet.byte2 === 3)),
      'wrong bell or strike direction')
    console.log(`PASS ${actor.version}: scheduled torch relight rings exactly once; extinguish is silent (bell flag ${enabled}).`)
    return
  }
  if (bulbTorchFixture) {
    const hasBulb = !!actor.bot.registry.itemsByName.waxed_oxidized_copper_bulb
    const rear = (lit, latch) => prop(lamp, 'lit', lit) && prop(lamp, 'powered', latch)
    assert.ok(prop(torch, 'lit', true) && prop(torch, 'facing', 'east'), 'actual east-facing torch did not mount')
    if (hasBulb) await place('waxed_oxidized_copper_bulb', 2, lamp)
    else assert.equal(actor.version, '1.16.5')
    await place('lever', 3, lever)
    console.log(`CONTROL ${actor.version}: actual east-facing lit wall torch mounted (flag ${enabled}).`)
    if (hasBulb) await wait(() => rear(enabled, enabled), 'exposed lit torch output did not toggle bulb')
    const toggle = () => { select(4); use(lever, 1, [0.5, 1, 0.5]) }
    toggle()
    await wait(() => prop(lever, 'powered', true) && prop(torch, 'lit', !enabled),
      'backing lever did not deliver the expected scheduled torch extinguish')
    if (hasBulb) await wait(() => rear(enabled, false), 'torch falling edge changed stored bulb light')
    toggle()
    await wait(() => prop(lever, 'powered', false) && prop(torch, 'lit', true),
      'backing lever did not deliver expected scheduled relight')
    if (hasBulb) await wait(() => rear(false, enabled), 'fresh torch rising edge did not toggle stored bulb light off')
    console.log(`PASS ${actor.version}: directed torch and bulb rising-edge semantics honor the opt-in (flag ${enabled}).`)
    return
  }
  if (torchDoorFixture) {
    const door = lamp
    const upper = door.offset(0, 1, 0)
    const decoy = door.offset(0, 0, -2)
    const exact = (pos, expected) => [pos, pos.offset(0, 1, 0)].every((part, i) =>
      both(state => block(state, part)?.name === 'iron_door') &&
      prop(part, 'half', i === 0 ? 'lower' : 'upper') &&
      prop(part, 'open', expected) && prop(part, 'powered', expected))
    await place('iron_door', 2, door)
    await place('iron_door', 2, decoy)
    await place('lever', 3, lever)
    await wait(() => prop(torch, 'lit', true) && prop(torch, 'facing', 'east') &&
      prop(upper, 'half', 'upper'), 'real wall torch or iron door pair not present')
    await wait(() => exact(door, enabled) && exact(decoy, false),
      'lit output did not open only the adjacent iron door pair')
    const toggle = () => { select(4); use(lever, 1, [0.5, 1, 0.5]) }
    toggle()
    await wait(() => prop(lever, 'powered', true) && prop(torch, 'lit', false) &&
      exact(door, false) && exact(decoy, false), 'scheduled extinguish did not close the door')
    toggle()
    await wait(() => prop(lever, 'powered', false) && prop(torch, 'lit', true) &&
      exact(door, enabled) && exact(decoy, false), 'scheduled relight did not restore the door output')
    console.log(`PASS ${actor.version}: direct wall torch opens and releases one iron door pair (flag ${enabled}).`)
    return
  }
  if (hopperTorchFixture) {
    const hopper = lamp
    const decoy = hopper.offset(0, 0, -2)
    const ready = (pos, expected) => both(state => block(state, pos)?.name === 'hopper') &&
      prop(pos, 'enabled', expected) && prop(pos, 'facing', 'down')
    await place('hopper', 2, hopper)
    await place('hopper', 2, decoy)
    await place('lever', 3, lever)
    await wait(() => prop(torch, 'lit', true) && prop(torch, 'facing', 'east'), 'native wall torch is not lit')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual east-facing lit wall torch mounted beside the test hopper.`)
    await wait(() => ready(hopper, !enabled) && ready(decoy, true),
      'lit output did not lock only the directly adjacent hopper', 2500)
    const toggle = () => { select(4); use(lever, 1, [0.5, 1, 0.5]) }
    toggle()
    await wait(() => prop(lever, 'powered', true) && prop(torch, 'lit', false) && ready(hopper, true),
      'scheduled extinguish did not unlock the adjacent hopper')
    toggle()
    await wait(() => prop(lever, 'powered', false) && prop(torch, 'lit', true) && ready(hopper, !enabled),
      'scheduled relight did not restore its adjacent lock')
    assert.ok(ready(decoy, true), 'torch reached beyond its adjacent hopper')
    console.log(`PASS ${actor.version}: direct wall-torch output locks and unlocks the hopper, not the distant control (flag ${enabled}).`)
    return
  }
  if (stoneBackingFixture) {
    const floorSupport = support.offset(0, 0, -4)
    const floorTorch = floorSupport.offset(0, 1, 0)
    const floorLampSupport = floorSupport.offset(-1, 0, 0)
    const floorLamp = floorLampSupport.offset(0, 1, 0)
    const side = torch.offset(0, 0, -1)
    const have = (pos, expected) => both(state => block(state, pos)?.name === expected)
    const remove = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'actual Creative supporting stone was not removed')
      await sendFence()
    }
    await place('redstone_lamp', 3, lamp)
    await place('stone', 0, side)
    await placeMount(floorSupport)
    await place('stone', 0, floorLampSupport)
    await place('redstone_torch', 1, floorTorch)
    await place('redstone_lamp', 3, floorLamp)
    await wait(() => prop(lamp, 'lit', true) && prop(floorLamp, 'lit', true),
      'both actually mounted torch circuits must power their lamps first')
    await remove(side)
    assert.ok(have(torch, 'redstone_wall_torch') && prop(torch, 'facing', 'east') && prop(lamp, 'lit', true),
      'breaking a non-backing side stone removed the wall torch or changed its signal')
    await remove(support)
    console.log(`CONTROL ${actor.version}: actual east wall torch powered lamp; exact ${mountName} backing broken after independent side check.`)
    await wait(() => have(torch, enabled ? 'air' : 'redstone_wall_torch') && prop(lamp, 'lit', !enabled),
      'exact stone wall backing loss left unsupported torch or ghost lamp power')
    assert.ok(have(floorTorch, 'redstone_torch') && prop(floorLamp, 'lit', true), 'wall edit affected independent floor circuit')
    await remove(floorSupport)
    await wait(() => have(floorTorch, enabled ? 'air' : 'redstone_torch') && prop(floorLamp, 'lit', !enabled),
      'exact stone floor backing loss left unsupported torch or ghost lamp power')
    console.log(`PASS ${actor.version}: both exact torch mounts obey Creative support loss flag ${enabled}; lamp follows.`)
    return
  }
  if (repeaterFixture) {
    const aimed = support.offset(0, 0, 1)
    const aimedSource = aimed.offset(0, 0, 1)
    const side = support.offset(-1, 0, 0)
    const sideSource = side.offset(0, 0, 1)
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 180, pitch: 0, ...ground })
    await place('repeater', 2, aimed)
    await place('repeater', 2, side)
    assert.ok(prop(aimed, 'facing', 'south') && prop(side, 'facing', 'south') && prop(torch, 'lit', true),
      'unexpected repeater fixture direction')
    await place('redstone_block', 3, sideSource)
    await wait(() => prop(side, 'powered', true), 'side repeater did not power')
    await sendFence()
    assert.ok(prop(torch, 'lit', true), 'powered repeater pointed away from mount inverted torch')
    await place('redstone_block', 3, aimedSource)
    await wait(() => prop(aimed, 'powered', true), 'aimed repeater did not power')
    await sendFence()
    assert.ok(prop(torch, 'lit', !enabled), 'aimed powered repeater did not invert torch for both clients')
    select(4)
    actor.bot._client.write('block_dig', { status: 0, location: aimedSource, face: 1, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, aimedSource)?.name === 'air'), 'aimed source not removed')
    await wait(() => prop(aimed, 'powered', false) && prop(torch, 'lit', true), 'deactivation did not restore torch')
    assert.ok(prop(side, 'powered', true), 'side repeater should still be independently powered')
    console.log(`PASS ${actor.version}: only powered repeater output into torch mount inverts, then relights on deactivation (flag ${enabled}).`)
    return
  }
  if (plateFixture) {
    const mounted = lever
    const side = support.offset(0, 0, -1)
    await place('stone_pressure_plate', 2, mounted)
    await place('oak_pressure_plate', 2, side)
    const walk = (pos, feet = 0.06) => positionPacket(actor, [pos.x + 0.5, pos.y + feet, pos.z + 0.5], true)
    assert.ok(prop(torch, 'facing', 'east') && prop(torch, 'lit', true), 'wrong initial wall torch')
    walk(side)
    await wait(() => prop(side, 'powered', true), 'side plate did not press')
    await sendFence()
    assert.ok(prop(torch, 'lit', true), 'side plate strongly powered a neighbor instead of its floor')
    walk(mounted)
    await wait(() => prop(mounted, 'powered', true), 'mounted plate did not press')
    await sendFence()
    assert.ok(prop(torch, 'lit', !enabled), 'pressed plate above the mount did not invert torch for both clients')
    positionPacket(actor, anchor, true)
    await wait(() => prop(mounted, 'powered', false), 'mounted plate did not release')
    await wait(() => prop(torch, 'lit', true), 'torch did not relight after plate release')
    console.log(`PASS ${actor.version}: only floor-strong plate power inverts the torch and releases it on the scheduled path (flag ${enabled}).`)
    return
  }
  await place('lever', 2, lever)
  if (comparatorFixture) {
    const comparator = lamp
    const output = comparator.offset(1, 0, 0)
    const side = comparator.offset(0, 0, 1)
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: -90, pitch: 0, ...ground })
    await place('comparator', 3, comparator)
    assert.ok(prop(comparator, 'facing', 'west') && prop(torch, 'facing', 'east'),
      'fixture comparator must face its torch input')
    await place('redstone', 5, output)
    await wait(() => prop(comparator, 'powered', enabled) && prop(output, 'power', enabled ? 15 : 0),
      'only enabled rear torch should deliver strength 15')
    select(4)
    use(comparator, 1, [0.5, 1, 0.5])
    await wait(() => prop(comparator, 'mode', 'subtract'), 'comparator mode click was not delivered')
    await place('redstone_torch', 1, side)
    await sendFence()
    assert.ok(prop(side, 'lit', true) && prop(output, 'power', enabled ? 15 : 0),
      'side torch must not subtract from rear torch power')
    select(4)
    use(lever, 1, [0.5, 1, 0.5])
    await wait(() => prop(lever, 'powered', true) && prop(torch, 'lit', !enabled) &&
      prop(comparator, 'powered', false) && prop(output, 'power', 0),
    'disabling a rear torch must retire the direct comparator signal')
    use(lever, 1, [0.5, 1, 0.5])
    await wait(() => prop(lever, 'powered', false) && prop(torch, 'lit', true) &&
      prop(comparator, 'powered', enabled) && prop(output, 'power', enabled ? 15 : 0),
    'direct comparator circuit did not recover when rear torch turned back on')
    console.log(`PASS ${actor.version}: rear torch alone emits 15 into comparator, side does not subtract, inversion updates exact dust level (torch flag ${enabled}).`)
    return
  }
  await place('redstone_lamp', 3, lamp)
  assert.ok(prop(torch, 'facing', 'east') && prop(torch, 'lit', true) &&
    prop(lever, 'face', 'floor') && prop(lever, 'powered', false),
  'wrong initial east wall torch or support-mounted lever')

  const toggle = position => {
    select(4)
    use(position, 1, [0.5, 1, 0.5])
  }
  const invert = async (label, torch, lever, lamp) => {
    await wait(() => prop(lamp, 'lit', true), label + ': initially lit torch did not power lamp', 700)
    toggle(lever)
    await wait(() => prop(lever, 'powered', true), label + ': lever did not activate')
    assert.ok(prop(torch, 'lit', true) && prop(lamp, 'lit', true),
      label + ': inversion occurred without delay')
    await wait(() => prop(torch, 'lit', false), label + ': attached power failed to invert torch', 650)
    const delay = performance.now()
    assert.ok(prop(lamp, 'lit', true), label + ': lamp lost separate off delay')
    await wait(() => prop(lamp, 'lit', false), label + ': lamp did not finish its off delay', 750)
    assert.ok(performance.now() - delay >= 90, label + ': lamp went out before several ticks')
    toggle(lever)
    await wait(() => prop(lever, 'powered', false), label + ': lever did not deactivate')
    await wait(() => prop(torch, 'lit', true) && prop(lamp, 'lit', true),
      label + ': torch/lamp failed to relight after removing power', 750)
  }

  if (!enabled) {
    toggle(lever)
    await wait(() => prop(lever, 'powered', true), 'control should still allow toggling lever')
    await sleep(420)
    assert.ok(prop(torch, 'lit', true) && prop(lamp, 'lit', false),
      'stored torch lit state should neither invert nor emit opt-in direct power')
    console.log(`PASS ${actor.version}: direct power/wire alone do not enable torch inversion or output.`)
    return
  }

  await invert('wall torch', torch, lever, lamp)
  const floorSupport = support.offset(0, 0, -4)
  const floorTorch = floorSupport.offset(0, 1, 0)
  const wallLever = floorSupport.offset(1, 0, 0)
  const floorLampSupport = floorSupport.offset(-1, 0, 0)
  const floorLamp = floorLampSupport.offset(0, 1, 0)
  await place('stone', 0, floorSupport)
  await place('stone', 0, floorLampSupport)
  await place('redstone_torch', 1, floorTorch)
  await place('lever', 2, wallLever, [floorSupport, 5, [1, 0.5, 0.5]])
  await place('redstone_lamp', 3, floorLamp)
  assert.ok(prop(wallLever, 'face', 'wall') && prop(wallLever, 'facing', 'east'),
    'wrong floor-torch fixture: lever must attach to support side')
  await invert('floor torch', floorTorch, wallLever, floorLamp)
  console.log(`PASS ${actor.version}: wall/floor torches invert from lever attached to support, downstream lamp delays separately and relights; observer agrees.`)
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
