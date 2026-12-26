// Exercise opt-in player pressure plates with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_PLATES_BINARY=/path/to/morecore node tools/bots/plain-plates.mjs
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

const plateDoorFixture = process.env.MC_PLAIN_PLATE_DOOR
if (plateDoorFixture && !['wood', 'iron'].includes(plateDoorFixture)) throw new Error('MC_PLAIN_PLATE_DOOR must be wood or iron')
const plateBellFixture = process.env.MC_PLAIN_PLATE_BELL === '1'
const hopperWeightedFixture = process.env.MC_PLAIN_WEIGHTED_PLATE_HOPPER_LOCK === '1'
const hopperPlateFixture = hopperWeightedFixture || process.env.MC_PLAIN_PLATE_HOPPER_LOCK === '1'
const placedPlateFixture = process.env.MC_PLAIN_PLATE_PLACED_UNDER_PLAYER === '1'
const weightedFloorLoss = process.env.MC_PLAIN_WEIGHTED_FLOOR_LOSS === '1'
const weightedFixture = process.env.MC_PLAIN_WEIGHTED_PLATES === '1'
const supportFixture = process.env.MC_PLAIN_PLATE_SUPPORT_RESTORE === '1'
const woodContactFixture = process.env.MC_PLAIN_WOOD_PRESSURE_PLATES === '1'
const blackstoneContactFixture = process.env.MC_PLAIN_BLACKSTONE_PRESSURE_PLATE === '1'
const oakSlabContactFixture = process.env.MC_PLAIN_PLATE_OAK_SLAB === '1'
const slabContactFixture = oakSlabContactFixture || process.env.MC_PLAIN_PLATE_STONE_SLAB === '1'
const stairContactFixture = process.env.MC_PLAIN_PLATE_TOP_STAIRS === '1'
const partialContactFixture = slabContactFixture || stairContactFixture
const supportName = stairContactFixture ? 'oak_stairs' : oakSlabContactFixture ? 'oak_slab' : 'stone_slab'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-plates-'))
const binary = process.env.MC_PLAIN_PLATES_BINARY
  ? resolve(process.env.MC_PLAIN_PLATES_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `PlateActor${index}`, level: 3 },
  { version, index, name: `PlateViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\nexperimental-direct-redstone = true\n' +
    (hopperPlateFixture && experimental ? 'experimental-direct-hopper-lock = true\n' : '') +
    (plateBellFixture && experimental ? 'experimental-floor-bell-ring = true\n' : '') +
    (plateDoorFixture && experimental ? `experimental-direct-${plateDoorFixture === 'wood' ? 'wooden' : 'iron'}-doors = true\n` : '') +
    (experimental || plateDoorFixture || plateBellFixture || weightedFixture || weightedFloorLoss || hopperPlateFixture ? 'experimental-pressure-plates = true\n' : '') +
    (weightedFixture ? 'experimental-flat-wire = true\n' : '') +
    ((plateDoorFixture || plateBellFixture || hopperWeightedFixture || weightedFloorLoss || ((weightedFixture || placedPlateFixture) && experimental)) ? 'experimental-weighted-plates = true\n' : '') +
    (weightedFloorLoss && experimental ? 'experimental-neighbor-connections = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Plate fixture unexpectedly stopped') : undefined)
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
  const observer = [x + 3, 4, 9.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mcplate_${state.name}_${++state.fence}`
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
  await Promise.all([teleport(actor, anchor), teleport(viewer, observer)])
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const block = (state, position) => state.bot.blockAt(position)
  const both = predicate => states.every(predicate)
  const prop = (position, key, expected) => both(state =>
    String(block(state, position)?.getProperties()?.[key]) === String(expected))
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const place = async (name, hotbar, position) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    select(hotbar)
    actor.bot._client.write('block_place', {
      hand: 0, location: position.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
    await wait(() => both(state => block(state, position)?.name === name),
      name + ' placement was not replicated to both clients')
  }
  const mode = async (state, name) => {
    state.bot.chat('/gamemode ' + name)
    await wait(() => state.bot.game.gameMode === name, state.name + ': wrong game mode; wanted ' + name)
    await sendFence(state)
  }

  const plate = new Vec3(Math.floor(x), partialContactFixture ? 5 : 4, 7)
  const lamp = plate.offset(1, 0, 0)
  const foot = [plate.x + 0.5, plate.y + 0.0625, plate.z + 0.5]
  const plateOn = expected => prop(plate, 'powered', expected)
  const lampOn = expected => prop(lamp, 'lit', expected)
  if (plateBellFixture) {
    const bell = lamp
    const support = bell.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const dig = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'fixture block did not break')
    }
    const sounds = states.map(() => [])
    const actions = states.map(() => [])
    for (const [i, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') sounds[i].push(event)
        })
      }
      state.bot._client.on('block_action', event => { if (bell.equals(event.location)) actions[i].push(event) })
    }
    const rings = n => sounds.every(list => list.length === n) && actions.every(list => list.length === n)
    await dig(support)
    await place('stone', 0, support)
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    await place('bell', 2, bell)
    assert.ok(prop(bell, 'attachment', 'floor') && prop(bell, 'facing', 'south'),
      'actual south-facing floor bell did not mount')
    let count = 0
    for (const [type, field, idle, active] of [
      ['stone_pressure_plate', 'powered', false, true],
      ['light_weighted_pressure_plate', 'power', 0, 1]
    ]) {
      await place(type, 1, plate)
      positionPacket(viewer, foot, true)
      await wait(() => prop(plate, field, active), 'plate did not see actual player contact')
      console.log(`CONTROL ${actor.version}: actual ${type} activated next to the bell (flag ${enabled}).`)
      if (enabled) count++
      await wait(() => prop(bell, 'powered', enabled) && rings(count), 'active plate did not give one expected bell edge', 3000)
      if (field === 'power') {
        positionPacket(actor, [plate.x + 0.25, foot[1], plate.z + 0.25], true)
        await wait(() => prop(plate, field, 2), 'second actual player did not add weighted plate strength')
        assert.ok(prop(bell, 'powered', enabled) && rings(count), 'weight increase gave a second bell edge')
        positionPacket(actor, anchor, true)
        await wait(() => prop(plate, field, 1), 'one remaining player did not retain weighted plate strength')
        assert.ok(prop(bell, 'powered', enabled) && rings(count), 'weight decrease reset or rang the bell')
      }
      positionPacket(viewer, observer, true)
      await wait(() => prop(plate, field, idle) && prop(bell, 'powered', false), 'last player left but latch did not clear')
      await sendFence()
      assert.ok(rings(count), 'quiet falling edge produced extra bell packets')
      await dig(plate)
    }
    for (const list of actions) {
      assert.ok(list.every(event => event.byte1 === 1 && event.byte2 === 3),
        'plate-powered bells did not use their own south facing')
    }
    console.log(`PASS ${actor.version}: actual binary and weighted plates ring valid floor bell on fresh edges only (flag ${enabled}).`)
    return
  }
  if (plateDoorFixture) {
    const name = plateDoorFixture === 'wood' ? 'oak_door' : 'iron_door'
    const lower = plate.offset(1, 0, 0)
    const upper = lower.offset(0, 1, 0)
    const remote = lower.offset(1, 0, 1)
    const exact = (open, powered) => [lower, upper].every(p =>
      prop(p, 'open', open) && prop(p, 'powered', powered))
    await place(name, 2, lower)
    await wait(() => prop(lower, 'half', 'lower') && prop(upper, 'half', 'upper'), 'real paired door was not placed')
    await place('stone_pressure_plate', 1, remote)
    positionPacket(viewer, [remote.x + 0.5, foot[1], remote.z + 0.5], true)
    await wait(() => prop(remote, 'powered', true), 'real player did not activate diagonal plate')
    await sendFence(viewer)
    assert.ok(exact(false, false), 'diagonal plate drove the door')
    positionPacket(viewer, observer, true)
    await wait(() => prop(remote, 'powered', false), 'diagonal plate failed to release')
    for (const [type, field, idle, active] of [
      ['stone_pressure_plate', 'powered', false, true],
      ['light_weighted_pressure_plate', 'power', 0, 1]
    ]) {
      await place(type, 1, plate)
      positionPacket(viewer, foot, true)
      await wait(() => prop(plate, field, active), 'plate did not detect the actual player')
      await sendFence(viewer)
      await wait(() => exact(enabled, enabled), 'adjacent pressure plate did not drive the opted-in door pair')
      if (field === 'power') {
        positionPacket(actor, [plate.x + 0.25, foot[1], plate.z + 0.25], true)
        await wait(() => prop(plate, field, 2), 'a second player did not increase the weighted strength')
        assert.ok(exact(enabled, enabled), 'the nonzero weight increase altered the open pair')
        positionPacket(actor, anchor, true)
        await wait(() => prop(plate, field, 1), 'one remaining player did not hold positive strength')
        assert.ok(exact(enabled, enabled), 'the nonzero weight decrease closed the pair')
      }
      positionPacket(viewer, observer, true)
      await wait(() => prop(plate, field, idle) && exact(false, false), 'last release did not clear the pair')
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: plate, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, plate)?.name === 'air'), 'plate did not clear')
    }
    console.log(`PASS ${actor.version}: direct ordinary/weighted plates operate only the adjacent ${name} pair (flag ${enabled}).`)
    return
  }
  if (hopperPlateFixture) {
    const hopper = plate.offset(1, 0, 0)
    const source = hopper.offset(1, 0, 0)
    const names = (pos, name) => both(state => block(state, pos)?.name === name)
    const hopperReady = ready => names(hopper, 'hopper') && prop(hopper, 'enabled', ready) &&
      prop(hopper, 'facing', 'down')
    const pulse = n => hopperWeightedFixture ? prop(plate, 'power', n) : plateOn(n !== 0)
    await place(hopperWeightedFixture ? 'light_weighted_pressure_plate' : 'stone_pressure_plate', 1, plate)
    await place('hopper', 2, hopper)
    await wait(() => pulse(0) && hopperReady(true), 'hopper or source was unexpectedly active')
    positionPacket(viewer, foot, true)
    await wait(() => pulse(1), 'actual grounded player did not activate adjacent plate')
    await sendFence(viewer)
    console.log(`CONTROL ${actor.version}: actual pressed plate beside a real downward hopper.`)
    await wait(() => hopperReady(!enabled), 'pressed adjacent plate did not apply exact hopper lock', 3000)
    if (hopperWeightedFixture) {
      positionPacket(actor, [plate.x + 0.25, foot[1], plate.z + 0.25], true)
      await wait(() => pulse(2), 'second actual player did not increase light pressure plate strength')
      assert.ok(hopperReady(!enabled), 'nonzero weight change unlocked hopper')
      positionPacket(actor, anchor, true)
      await wait(() => pulse(1), 'removing one player did not return weighted plate to one')
      assert.ok(hopperReady(!enabled), 'decreasing nonzero weight unlocked hopper')
    }
    await place('redstone_block', 3, source)
    positionPacket(viewer, observer, true)
    await wait(() => pulse(0), 'pressure plate did not release')
    assert.ok(hopperReady(!enabled), 'loss of one of two known sources unlocked hopper')
    select(4)
    actor.bot._client.write('block_dig', { status: 0, location: source, face: 1, sequence: ++actor.sequence })
    await wait(() => names(source, 'air') && hopperReady(true), 'loss of last source did not unlock hopper')
    console.log(`PASS ${actor.version}: pressed adjacent plate locks without reorienting; removing last source unlocks (flag ${enabled}).`)
    return
  }
  if (placedPlateFixture) {
    await place('redstone_lamp', 2, lamp)
    for (const [kind, field, idle, active] of [
      ['oak_pressure_plate', 'powered', false, true],
      ['light_weighted_pressure_plate', 'power', 0, 1]
    ]) {
      positionPacket(viewer, foot, true)
      await sendFence(viewer)
      assert.ok(both(state => block(state, plate)?.name === 'air') && lampOn(false),
        'the empty cell already conducted before placement')
      // No more viewer movement packets until after the activation verdict.
      await place(kind, 1, plate)
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual ${kind} placed on valid support under already stationary feet.`)
      await wait(() => prop(plate, field, enabled ? active : idle) && lampOn(enabled),
        'placing under a stationary player did not activate its exact source', 3000)
      if (enabled) {
        await sleep(1100)
        assert.ok(prop(plate, field, active) && lampOn(true), 'stationary placement did not arm a valid recheck')
      }
      positionPacket(viewer, observer, true)
      await wait(() => prop(plate, field, idle) && lampOn(false), 'timed release after stationary activation did not settle')
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: plate, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, plate)?.name === 'air'), 'plate did not clear for next type')
    }
    console.log(`PASS ${actor.version}: bounded placement checks stationarity once and preserves real plate timers (flag ${enabled}).`)
    return
  }
  if (weightedFloorLoss) {
    const names = (pos, name) => both(state => block(state, pos)?.name === name)
    const fixtures = [
      ['light_weighted_pressure_plate', plate],
      ['heavy_weighted_pressure_plate', plate.offset(0, 0, -3)]
    ]
    for (const [kind, support] of fixtures) {
      const mounted = support.offset(0, 1, 0)
      const indicator = mounted.offset(1, 0, 0)
      const contact = [mounted.x + 0.5, mounted.y + 0.0625, mounted.z + 0.5]
      await place('stone', 0, support)
      await place('stone', 0, indicator.offset(0, -1, 0))
      await place(kind, 1, mounted)
      await place('redstone_lamp', 2, indicator)
      await wait(() => prop(mounted, 'power', 0) && prop(indicator, 'lit', false), 'new plate is not idle')
      positionPacket(viewer, contact, true)
      await wait(() => prop(mounted, 'power', 1) && prop(indicator, 'lit', true), 'actual weighted activation did not drive lamp')
      await sendFence(viewer)
      console.log(`CONTROL ${actor.version}: actual occupied ${kind} lit its neighbor before Creative support loss.`)
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: support, face: 1, sequence: ++actor.sequence })
      await wait(() => names(support, 'air'), 'support removal was not visible')
      await wait(() => names(mounted, enabled ? 'air' : kind) && prop(indicator, 'lit', false),
        'weighted support loss failed to detach or clear its lamp', 3000)
      positionPacket(viewer, observer, true)
      await sendFence(viewer)
      assert.ok(names(mounted, enabled ? 'air' : kind) && prop(indicator, 'lit', false),
        'former weighted timer resurrected a removed source')
      if (enabled) {
        await place('stone', 0, support)
        await place(kind, 1, mounted)
        positionPacket(viewer, contact, true)
        await wait(() => prop(mounted, 'power', 1) && prop(indicator, 'lit', true),
          'replacement could not acquire its own weighted timer')
        positionPacket(viewer, observer, true)
        await wait(() => prop(mounted, 'power', 0) && prop(indicator, 'lit', false), 'replacement timer did not settle')
      }
    }
    console.log(`PASS ${actor.version}: active weighted plates detach with their former support (flag ${enabled}) and leave no stale timer.`)
    return
  }
  if (weightedFixture) {
    const near = plate.offset(1, 0, 0)
    const far = plate.offset(2, 0, 0)
    const bulb = plate.offset(3, 0, 0)
    const names = (position, name) => both(state => block(state, position)?.name === name)
    const wire = async (position, slot) => {
      const item = new Item(actor.bot.registry.itemsByName.redstone.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
      actor.bot._client.write('block_place', {
        hand: 0, location: position.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
      })
      await wait(() => names(position, 'redstone_wire'), 'wire deployment was not replicated')
    }
    const exact = (level, second, lit) => prop(plate, 'power', level) && prop(near, 'power', level) &&
      prop(far, 'power', second) && prop(bulb, 'lit', lit)
    const centered = foot
    const boxOnly = [plate.x - 0.10, plate.y + 0.0625, plate.z + 0.5]
    await place('light_weighted_pressure_plate', 0, plate)
    await wire(near, 1)
    await wire(far, 1)
    await place('redstone_lamp', 2, bulb)
    assert.ok(exact(0, 0, false))
    positionPacket(actor, boxOnly, true)
    await sendFence(actor)
    if (!enabled) {
      positionPacket(viewer, centered, true)
      await sendFence(viewer)
      assert.ok(exact(0, 0, false), 'ordinary plate flag alone enabled weighted plate')
      console.log(`PASS ${actor.version}: weighted plates stay off unless separately opted in.`)
      return
    }
    assert.ok(exact(1, 0, false), 'light plate did not read an overlapping player AABB as exactly one')
    positionPacket(viewer, centered, true)
    await wait(() => exact(2, 1, true), 'two players did not yield exact light-plate 2, dust 2/1')
    positionPacket(actor, anchor, true)
    await wait(() => exact(1, 0, false), 'light plate did not resample to one player')
    positionPacket(viewer, observer, true)
    await wait(() => exact(0, 0, false), 'light plate did not clear without occupants')

    select(4)
    actor.bot._client.write('block_dig', { status: 0, location: plate, face: 1, sequence: ++actor.sequence })
    await wait(() => names(plate, 'air'), 'light plate did not clear for heavy fixture')
    await place('heavy_weighted_pressure_plate', 0, plate)
    positionPacket(actor, boxOnly, true)
    await wait(() => exact(1, 0, false), 'heavy plate did not read first player')
    positionPacket(viewer, centered, true)
    await sendFence(viewer)
    await sleep(600)
    assert.ok(exact(1, 0, false), 'heavy plate incorrectly uses one analog point per player')
    positionPacket(actor, anchor, true)
    positionPacket(viewer, observer, true)
    await wait(() => exact(0, 0, false), 'heavy plate did not clear without occupants')
    console.log(`PASS ${actor.version}: weighted plates count grounded overlapping players, exact analog through dust; light 1→2→1→0, heavy remains 1 with two.`)
    return
  }
  if (supportFixture) {
    const support = plate
    const mounted = support.offset(0, 1, 0)
    const indicator = mounted.offset(1, 0, 0)
    const indicatorBase = indicator.offset(0, -1, 0)
    const planted = [mounted.x + 0.5, mounted.y + 0.0625, mounted.z + 0.5]
    await place('stone', 0, support)
    await place('stone', 0, indicatorBase)
    await place('stone_pressure_plate', 0, mounted)
    await place('redstone_lamp', 1, indicator)
    select(2)
    actor.bot._client.write('block_dig', { status: 0, location: support, face: 1, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, support)?.name === 'air'), 'support removal was not visible')
    positionPacket(viewer, planted, true)
    await sendFence(viewer)
    assert.ok(prop(mounted, 'powered', false) && prop(indicator, 'lit', false),
      'unsupported occupied plate already emitted power')
    // No viewer movement packets after this fence until the release check.
    await place('stone', 0, support)
    await sendFence(actor)
    assert.ok(prop(mounted, 'powered', enabled) && prop(indicator, 'lit', enabled),
      'support restoration did not reconsider stationary occupied plate')
    await sleep(1100)
    assert.ok(prop(mounted, 'powered', enabled) && prop(indicator, 'lit', enabled),
      'scheduled recheck did not hold occupied restored plate')
    positionPacket(viewer, observer, true)
    await wait(() => prop(mounted, 'powered', false) && prop(indicator, 'lit', false),
      'restored plate did not release and downstream lamp did not go dark')
    console.log(`PASS ${actor.version}: direct support restoration presses stationary occupant plate, then releases normally (flag ${enabled}).`)
    return
  }
  if (partialContactFixture) {
    const floor = plate.offset(0, -1, 0)
    const side = floor.offset(1, 0, 0)
    await place('stone', 0, side)
    const support = new Item(actor.bot.registry.itemsByName[supportName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(support) })
    select(2)
    actor.bot._client.write('block_place', {
      hand: 0, location: side, direction: 4, cursorX: 0, cursorY: 0.875, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
    await wait(() => both(state => block(state, floor)?.name === supportName) &&
      prop(floor, stairContactFixture ? 'half' : 'type', 'top') && prop(floor, 'waterlogged', false),
    `actual dry top ${supportName} did not appear`)
  }
  const wood = actor.version === '1.16.5' ? 'crimson' : actor.version === '1.21.4' ? 'cherry' : 'pale_oak'
  const plateName = woodContactFixture ? `${wood}_pressure_plate` :
    blackstoneContactFixture ? 'polished_blackstone_pressure_plate' : 'stone_pressure_plate'
  await place(plateName, 0, plate)
  await place('redstone_lamp', 1, lamp)
  assert.ok(plateOn(false) && lampOn(false), 'empty floor fixture was unexpectedly powered')
  select(2)

  if (!enabled) {
    await mode(actor, 'survival')
    positionPacket(actor, foot, true)
    await sendFence()
    await sleep(1150)
    assert.ok(plateOn(false) && lampOn(false), 'control should not press inert plate')
    console.log(`PASS ${actor.version}: direct redstone alone leaves pressure plates inert.`)
    return
  }

  await mode(actor, 'spectator')
  positionPacket(actor, foot, true)
  await sendFence()
  await sleep(420)
  assert.ok(plateOn(false) && lampOn(false), 'spectator must not press the plate')
  positionPacket(actor, anchor, true)
  await Promise.all([mode(actor, 'survival'), mode(viewer, 'survival')])
  positionPacket(actor, foot, true)
  if (woodContactFixture) {
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual grounded Survival step onto the placed ${plateName}; spectator was inert.`)
  }
  if (blackstoneContactFixture) {
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual grounded Survival step onto a polished blackstone plate; spectator was inert.`)
  }
  if (partialContactFixture) {
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual grounded Survival step onto a real plate above the exact dry top ${supportName}; spectator was inert.`)
  }
  await wait(() => plateOn(true) && lampOn(true), 'supported Survival feet did not press and power lamp', (partialContactFixture || blackstoneContactFixture || woodContactFixture) ? 2500 : 700)
  await sleep(1150)
  assert.ok(plateOn(true) && lampOn(true), 'plate released while first occupant remained beyond a recheck')

  positionPacket(viewer, foot, true)
  await sendFence(viewer)
  positionPacket(actor, anchor, true)
  await sendFence(actor)
  await sleep(1200)
  assert.ok(plateOn(true) && lampOn(true), 'plate released despite its second occupant')

  const exit = performance.now()
  positionPacket(viewer, observer, true)
  await wait(() => plateOn(false), 'plate did not release after last occupant left', 1550)
  const plateTime = performance.now()
  assert.ok(lampOn(true), 'downstream lamp lost power immediately rather than delaying')
  await wait(() => lampOn(false), 'lamp did not finish its separate off delay', 750)
  assert.ok(performance.now() - plateTime >= 90, 'lamp went dark before several ticks')
  console.log(`PASS ${actor.version}: spectator ignored, two Survival occupants hold, last exit releases after ~${Math.round(plateTime - exit)} ms and lamp delays off; observer agrees.`)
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
