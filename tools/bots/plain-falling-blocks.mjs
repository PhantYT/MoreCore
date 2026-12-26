// Exercise ordinary falling blocks with real loopback clients.
// Run: MC_FALLING_BLOCKS_BINARY=/path/to/morecore node tools/bots/plain-falling-blocks.mjs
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

const spectatorFixture = process.env.MC_FALLING_SPECTATOR_CLEARANCE === '1'
const waterStartFixture = process.env.MC_FALLING_WATER_SOURCE_START === '1'
const waterLandingFixture = waterStartFixture || process.env.MC_FALLING_WATER_SOURCE_LANDING === '1'
const waterLandingFlowing = process.env.MC_FALLING_WATER_SOURCE_FLOWING_CONTROL === '1'
const powderContactFixture = process.env.MC_FALLING_POWDER_WATER === '1'
const contactFlowing = process.env.MC_FALLING_POWDER_FLOWING_WATER === '1'
const powderFixture = process.env.MC_FALLING_CONCRETE_POWDER === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-falling-blocks-'))
const binary = process.env.MC_FALLING_BLOCKS_BINARY
  ? resolve(process.env.MC_FALLING_BLOCKS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `FlatFallActor${index}`, level: 3 },
  { version, index, name: `FlatFallViewer${index}`, level: 3 }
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

async function launch (label, experimental, persistent, baseY = 0, dimension = 'overworld', powder = false, wetPowder = false) {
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\n' +
    (experimental ? 'experimental-falling-blocks = true\n' : '') +
    (powder ? 'experimental-falling-concrete-powder = true\n' : '') +
    (wetPowder && !waterLandingFixture ? 'experimental-falling-powder-water-contact = true\n' : '') +
    (wetPowder && waterLandingFixture ? 'experimental-falling-water-sources = true\n' : '') +
    ((powderContactFixture || waterLandingFixture) ? `flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water[level=${contactFlowing || waterLandingFlowing ? 3 : 0}]"\n` : '') +
    (persistent ? 'persistent = true\n' : '') + `flat-base-y = ${baseY}\ndimension = "${dimension}"\n`)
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
  return state?.error ?? server.error ?? (server.done ? new Error('Falling-block fixture unexpectedly stopped') : undefined)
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
  const x = 8.5 + Number(actor.name.at(-1)) * 160
  const participants = [actor, viewer]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const fence = async (state = actor) => {
    const marker = `mcfall_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(m => m.includes(marker)), 'server did not process packet fence')
  }
  async function teleport (state, at) {
    await wait(() => state.bot.entity && state.positions, 'client did not join')
    const previous = state.positions
    state.bot.chat('/tp ' + at.join(' '))
    await wait(() => state.positions > previous && equal(state.position, at), 'fixture teleport missing')
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(at[0]), 3, Math.floor(at[2])))?.name === ((powderContactFixture || waterLandingFixture) ? 'water' : 'grass_block'),
      'flat terrain not loaded')
    positionPacket(state, at, true)
    await fence(state)
  }
  await Promise.all([teleport(actor, [x, 4, 5.5]), teleport(viewer, [x + 3, 4, 8.5])])
  const shapeData = actor.bot.registry.blockCollisionShapes
  for (const name of ['bricks', 'glass', 'obsidian', 'oak_planks', 'stone_bricks']) {
    const ids = [shapeData.blocks[name]].flat()
    assert.ok(ids.length, `${actor.version}: missing ${name} collision data`)
    for (const id of ids) assert.deepEqual(shapeData.shapes[id], [[0, 0, 0, 1, 1, 1]], `${actor.version}: ${name}`)
  }
  const logs = new Map()
  for (const state of participants) {
    const log = []
    const client = state.bot._client
    logs.set(state, log)
    client.on('spawn_entity', packet => {
      const falling = state.bot.registry.entitiesByName.falling_block.id
      const dropped = state.bot.registry.entitiesByName.item.id
      if (packet.type === falling || packet.type === dropped) {
        log.push({ event: packet.type === falling ? 'flight' : 'item', packet })
      }
    })
    client.on('entity_metadata', packet => log.push({ event: 'metadata', packet }))
    client.on(state.legacy ? 'entity_teleport' : 'sync_entity_position',
      packet => log.push({ event: 'motion', packet }))

    client.on('entity_destroy', packet => {
      for (const id of packet.entityIds) log.push({ event: 'remove', packet: { entityId: id } })
    })
  }
  const inColumn = (entry, pos) =>
    entry.packet.x === pos.x + 0.5 && entry.packet.z === pos.z + 0.5
  const observed = (state, event, pos) => logs.get(state).filter(entry => entry.event === event && inColumn(entry, pos))
  const fallingMotion = (state, id) => {
    const log = logs.get(state)
    const start = log.findIndex(e => e.event === 'flight' && e.packet.entityId === id)
    assert.ok(start >= 0)
    const end = log.findIndex((e, i) => i > start && e.event === 'remove' && e.packet.entityId === id)
    return log.slice(start + 1, end < 0 ? undefined : end)
      .filter(e => e.event === 'motion' && e.packet.entityId === id).map(e => e.packet)
  }
  const checkMotion = (state, spawn, sourceY, minimumSteps = 1) => {
    assert.ok(Math.abs(spawn.y - (sourceY - 0.04)) < 1e-9, 'wrong falling position at first spawn')
    const motions = fallingMotion(state, spawn.entityId)
    assert.ok(motions.length >= minimumSteps, 'no falling position updates before despawn')
    let py = spawn.y
    let vy = -0.04 * 0.98
    for (const p of motions) {
      const falling = vy - 0.04
      const nextY = py + falling
      vy = falling * 0.98
      assert.equal(p.x, spawn.x)
      assert.equal(p.z, spawn.z)
      assert.equal(p.onGround, false)
      assert.ok(Math.abs(p.y - nextY) < 1e-9 && p.y < py, 'fall packet has incorrect vertical trajectory')
      if (!state.legacy) {
        assert.equal(p.dx, 0)
        assert.equal(p.dz, 0)
        assert.ok(Math.abs(p.dy - vy) < 1e-9, 'fall packet has incorrect vertical velocity')
      }
      py = p.y
    }
    return motions
  }

  const has = (pos, name) => participants.every(state => state.bot.blockAt(pos)?.name === name)
  const Item = prismarineItem(actor.bot.registry)
  const provision = name => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: 0 })
  }
  const use = (support, direction = 1) => actor.bot._client.write('block_place', {
    hand: 0, location: support, direction, cursorX: direction === 4 ? 0 : 0.5,
    cursorY: direction === 1 ? 1 : 0.5, cursorZ: 0.5,
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  async function place (item, support, target) {
    provision(item)
    use(support)
    await wait(() => has(target, item), `did not place ${item} at ${target}`)
  }
  const dig = location => actor.bot._client.write('block_dig', {
    status: 0, location, face: 1, sequence: ++actor.sequence
  })

  const first = new Vec3(Math.floor(x), 4, 7)
  const second = first.offset(1, 0, 0)
  const slab = first.offset(-1, 0, 0)
  const wall = slab.offset(-1, 0, 0)
  if (spectatorFixture) {
    const support = first.offset(0, 2, 0)
    const source = support.offset(0, 1, 0)
    actor.bot.chat(`/setblock ${support.x} ${support.y} ${support.z} stone`)
    await wait(() => has(support, 'stone'), 'raised support not installed')
    await place('sand', support, source)
    viewer.bot.chat('/gamemode survival')
    await wait(() => viewer.bot.game.gameMode === 'survival', 'viewer did not enter Survival')
    const occupied = [first.x + 0.5, first.y, first.z + 0.5]
    positionPacket(viewer, occupied, true)
    await fence(viewer)
    await wait(() => {
      const pos = actor.bot.players[viewer.name]?.entity?.position
      return pos && [pos.x, pos.y, pos.z].every((v, i) => Math.abs(v - occupied[i]) < 0.0001)
    }, 'actor did not see the Survival obstruction')
    dig(support)
    await wait(() => has(support, 'air'), 'support was not removed')
    if (enabled) {
      await wait(() => has(source, 'air') && participants.every(state => observed(state, 'flight', first).length === 1),
        'unsupported sand did not enter the real flight path')
    }
    await sleep(650)
    assert.ok(has(first, 'air'), 'collidable Survival player did not block landing')
    viewer.bot.chat('/gamemode spectator')
    await wait(() => viewer.bot.game.gameMode === 'spectator', 'viewer did not enter Spectator')
    await fence(viewer)
    if (enabled) {
      await wait(() => has(first, 'sand') && has(source, 'air') && participants.every(state => {
        const [flight] = observed(state, 'flight', first)
        return logs.get(state).some(e => e.event === 'remove' && e.packet.entityId === flight.packet.entityId)
      }), 'stationary spectator still blocked the same flight')
      for (const state of participants) {
        const flights = observed(state, 'flight', first)
        assert.equal(flights.length, 1)
        assert.equal(logs.get(state).filter(e =>
          e.event === 'remove' && e.packet.entityId === flights[0].packet.entityId).length, 1)
        assert.equal(observed(state, 'item', first).length, 0)
      }
    } else {
      await sleep(350)
      assert.ok(has(first, 'air') && has(source, 'sand'))
      assert.ok(participants.every(state => observed(state, 'flight', first).length === 0))
    }
    console.log(`PASS ${actor.version}: Survival obstruction ${enabled ? 'clears in place on Spectator without duplicating sand' : 'leaves guarded gravity inactive'}.`)
    return
  }
  if (waterStartFixture) {
    const source = first
    const target = first.offset(0, -1, 0)
    const side = target.offset(1, 0, 0)
    const level = waterLandingFlowing ? '3' : '0'
    const exactWater = pos => has(pos, 'water') && participants.every(state =>
      String(state.bot.blockAt(pos)?.getProperties()?.level) === level)
    assert.ok(has(source, 'air') && exactWater(target) && exactWater(side))
    const scaffold = source.offset(1, 0, 0)
    actor.bot.chat(`/setblock ${scaffold.x} ${scaffold.y} ${scaffold.z} stone`)
    await wait(() => has(scaffold, 'stone'), 'side support for real placement was not installed')
    provision('sand')
    use(scaffold, 4)
    await wait(() => has(source, 'sand') || participants.every(state => observed(state, 'flight', source).length === 1),
      'sand directly above water was not set')
    const landed = enabled && !waterLandingFlowing
    if (landed) {
      await wait(() => has(target, 'sand') && has(source, 'air') && participants.every(state =>
        observed(state, 'flight', source).length === 1 && logs.get(state).some(e =>
          e.event === 'remove' && e.packet.entityId === observed(state, 'flight', source)[0].packet.entityId)),
      'direct-water start did not spawn, land and retire')
    } else {
      await sleep(350)
      assert.ok(has(source, 'sand') && exactWater(target), 'unsupported start changed sand or water')
      assert.ok(participants.every(state => observed(state, 'flight', source).length === 0))
    }
    await fence()
    assert.ok(exactWater(side) && participants.every(state => observed(state, 'item', source).length === 0))
    console.log(`PASS ${actor.version}: direct sand start above water level ${level}, opted in ${enabled}, settled ${landed}.`)
    return
  }
  if (waterLandingFixture) {
    const target = first.offset(0, -1, 0)
    const scaffold = first.offset(0, 1, 0)
    const source = scaffold.offset(0, 1, 0)
    const side = target.offset(1, 0, 0)
    const waterLevel = waterLandingFlowing ? '3' : '0'
    const exactWater = (pos) => has(pos, 'water') && participants.every(state =>
      String(state.bot.blockAt(pos)?.getProperties()?.level) === waterLevel)
    assert.ok(exactWater(side) && exactWater(target))
    actor.bot.chat(`/setblock ${scaffold.x} ${scaffold.y} ${scaffold.z} stone`)
    await wait(() => has(scaffold, 'stone'), 'dry raised support not installed')
    await place('sand', scaffold, source)
    dig(scaffold)
    await wait(() => has(source, 'air') && participants.every(state => observed(state, 'flight', first).length === 1),
      'dry-start falling sand did not enter the real entity path')
    const landed = enabled && !waterLandingFlowing
    if (landed) {
      await wait(() => has(target, 'sand'), 'falling sand did not replace its exact source above the floor')
    } else {
      await wait(() => participants.every(state => observed(state, 'item', first).length === 1),
        'unsupported descent did not recover its sand item')
    }
    await fence()
    for (const state of participants) {
      const [flight] = observed(state, 'flight', first)
      assert.equal(state.bot.registry.blocksByStateId[flight.packet.objectData]?.name, 'sand')
      assert.equal(logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === flight.packet.entityId).length, 1)
      const drops = observed(state, 'item', first)
      assert.equal(drops.length, landed ? 0 : 1)
      if (!landed) {
        const [item] = drops
        await wait(() => logs.get(state).some(e => e.event === 'metadata' &&
          e.packet.entityId === item.packet.entityId &&
          e.packet.metadata?.some(m => m.key === (state.legacy ? 7 : 8) &&
            m.value?.itemCount === 1 && m.value?.itemId === state.bot.registry.itemsByName.sand.id)),
        'recovered item was not one sand')
      }
    }
    assert.ok(exactWater(side) && (landed ? has(target, 'sand') : exactWater(target)))
    assert.ok(has(target.offset(0, -1, 0), 'dirt') && has(source, 'air'))
    console.log(`PASS ${actor.version}: dry-start sand water level ${waterLevel}, opted in ${enabled}, settled ${landed} without duplicate.`)
    return
  }
  if (powderContactFixture) {
    const powder = 'lime_concrete_powder'
    const contact = first.offset(0, -1, 0)
    const source = first.offset(0, 2, 0)
    const sideWater = contact.offset(1, 0, 0)
    const liquidUnchanged = () => has(sideWater, 'water') && participants.every(state =>
      String(state.bot.blockAt(sideWater)?.getProperties()?.level) === (contactFlowing ? '3' : '0'))
    assert.ok(liquidUnchanged(), 'wrong initial contact source')
    await place('stone', contact.offset(0, -1, 0), contact)
    await place('stone', contact, first)
    await place('stone', first, first.offset(0, 1, 0))
    await place(powder, first.offset(0, 1, 0), source)
    for (const pos of [contact, first, first.offset(0, 1, 0)]) dig(pos)
    await wait(() => has(source, 'air') && participants.every(state => observed(state, 'flight', first).length === 1),
      'dry initial powder flight not admitted')
    const result = enabled && !contactFlowing ? 'lime_concrete' : 'air'
    if (result === 'lime_concrete') {
      await wait(() => has(contact, result), 'opted-in active lime powder did not harden in its swept air cell', 12000)
    } else {
      await wait(() => participants.every(state => {
        const [item] = observed(state, 'item', first)
        return item && logs.get(state).some(e => e.event === 'metadata' &&
          e.packet.entityId === item.packet.entityId &&
          e.packet.metadata?.some(m => m.key === (state.legacy ? 7 : 8) && m.value?.itemCount === 1))
      }), 'disabled or flowing contact did not recover powder as one item', 12000)
    }
    await fence()
    for (const state of participants) {
      const [flight] = observed(state, 'flight', first)
      const id = flight.packet.entityId
      assert.equal(state.bot.registry.blocksByStateId[flight.packet.objectData]?.name, powder)
      assert.equal(logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === id).length, 1)
      if (result === 'lime_concrete') {
        assert.equal(observed(state, 'item', first).length, 0, 'successful hardening also emitted a recovery item')
      } else {
        const [item] = observed(state, 'item', first)
        assert.equal(item.packet.entityId, id)
        assert.equal(item.packet.objectUUID, flight.packet.objectUUID)
        const key = state.legacy ? 7 : 8
        const packet = logs.get(state).find(e => e.event === 'metadata' && e.packet.entityId === id &&
          e.packet.metadata?.some(m => m.key === key && m.value?.itemCount === 1))?.packet
        const stack = packet?.metadata.find(m => m.key === key)?.value
        assert.equal(state.bot.registry.items[stack?.itemId]?.name, powder)
      }
    }
    assert.ok(has(contact, result) && has(first, 'air') && has(source, 'air') && liquidUnchanged())
    console.log(`PASS ${actor.version}: ${result === 'lime_concrete' ? 'falling lime powder hardens once without consuming water' : 'unsupported water contact recovers one lime powder'}.`)
    return
  }
  if (powderFixture) {
    const fall = 'red_concrete_powder'
    const recover = 'blue_concrete_powder'
    const fallingSource = first.offset(0, 1, 0)
    const recoverySource = second.offset(0, 2, 0)
    await place('stone', first.offset(0, -1, 0), first)
    await place(fall, first, fallingSource)
    await place('stone_slab', second.offset(0, -1, 0), second)
    await place('stone', second, second.offset(0, 1, 0))
    await place(recover, second.offset(0, 1, 0), recoverySource)
    dig(first)
    dig(second.offset(0, 1, 0))
    if (!enabled) {
      await wait(() => has(first, 'air') && has(second.offset(0, 1, 0), 'air'),
        'disabled powder support breaks were not replicated')
      await sleep(600)
      assert.ok(has(fallingSource, fall) && has(recoverySource, recover))
      assert.ok(participants.every(state => logs.get(state).every(e => e.event !== 'flight')))
      console.log(`PASS ${actor.version}: ordinary gravity alone and persistent guard do not admit powder.`)
      return
    }
    await wait(() => has(first, fall) && has(fallingSource, 'air') && has(recoverySource, 'air'),
      'dry concrete powder did not land intact and remove both sources')
    const recovered = state => {
      const item = observed(state, 'item', second)
      if (item.length !== 1) return
      const { entityId } = item[0].packet
      const key = state.legacy ? 7 : 8
      const packet = logs.get(state).find(e => e.event === 'metadata' && e.packet.entityId === entityId &&
        e.packet.metadata?.some(m => m.key === key && m.value?.itemCount === 1))?.packet
      return packet?.metadata.find(m => m.key === key)?.value
    }
    await wait(() => participants.every(state => recovered(state)), 'unsupported floor did not recover exact powder item', 10000)
    for (const state of participants) {
      const [land] = observed(state, 'flight', first)
      const [blocked] = observed(state, 'flight', second)
      assert.equal(observed(state, 'flight', first).length, 1)
      assert.equal(observed(state, 'flight', second).length, 1)
      assert.equal(observed(state, 'item', first).length, 0)
      assert.equal(state.bot.registry.blocksByStateId[land.packet.objectData]?.name, fall)
      assert.equal(state.bot.registry.blocksByStateId[blocked.packet.objectData]?.name, recover)
      const [item] = observed(state, 'item', second)
      assert.equal(item.packet.entityId, blocked.packet.entityId)
      assert.equal(item.packet.objectUUID, blocked.packet.objectUUID)
      assert.equal(item.packet.y, recoverySource.y + 0.125)
      assert.equal(state.bot.registry.items[recovered(state).itemId]?.name, recover)
      for (const flight of [land, blocked]) {
        const events = logs.get(state).filter(e => e.packet.entityId === flight.packet.entityId)
        const order = events.filter(e => ['flight', 'remove', 'item'].includes(e.event)).map(e => e.event)
        assert.deepEqual(order, flight === land ? ['flight', 'remove'] : ['flight', 'remove', 'item'])
      }
    }
    assert.ok(has(first, fall) && has(second, 'stone_slab') && has(second.offset(0, 1, 0), 'air'))
    console.log(`PASS ${actor.version}: dry red powder lands once; blocked blue powder conserves one same-ID, same-color item.`)
    return
  }
  for (const [pos, name] of [[first, 'sand'], [second, 'red_sand']]) {
    await place('stone', pos.offset(0, -1, 0), pos)
    await place(name, pos, pos.offset(0, 1, 0))
  }
  await place('stone_slab', slab.offset(0, -1, 0), slab)
  await place('stone', slab, slab.offset(0, 1, 0))
  await place('gravel', slab.offset(0, 1, 0), slab.offset(0, 2, 0))
  for (let y = 0; y < 3; y++) await place('stone', wall.offset(0, y - 1, 0), wall.offset(0, y, 0))
  const blockedSource = slab.offset(0, 2, 0)
  for (const target of [first, second, slab.offset(0, 1, 0)]) dig(target)
  if (!enabled) {
    await wait(() => has(first, 'air') && has(second, 'air') &&
      has(slab.offset(0, 1, 0), 'air'), 'support breaks not observed in disabled fixture')
    await sleep(350)
    assert.ok(has(first.offset(0, 1, 0), 'sand') && has(second.offset(0, 1, 0), 'red_sand') &&
      has(blockedSource, 'gravel'))
    assert.ok(participants.every(state => logs.get(state).every(e => e.event !== 'flight')))
    console.log(`PASS ${actor.version}: disabled/persistent leaves unsupported blocks unchanged.`)
    return
  }

  await wait(() => has(first, 'sand') && has(second, 'red_sand') && has(blockedSource, 'air') &&
    participants.every(state => observed(state, 'flight', slab).length === 1), 'falling did not land/freeze correctly')
  provision('stone')
  // Adjacent support west of the reserved origin: click its east face.
  actor.bot._client.write('block_place', { hand: 0, location: wall.offset(0, 2, 0), direction: 5,
    cursorX: 1, cursorY: 0.5, cursorZ: 0.5, insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence })
  await fence()
  assert.ok(has(blockedSource, 'air'), 'block write overwrote reserved recovery origin')
  const outsideReservation = blockedSource.offset(0, 0, -1)
  const coordinates = pos => `${pos.x} ${pos.y} ${pos.z}`
  const fillReservationPair = () => actor.bot.chat(
    `/fill ${coordinates(outsideReservation)} ${coordinates(blockedSource)} stone`)
  assert.ok(has(outsideReservation, 'air'))
  actor.bot.chat(`/setblock ${coordinates(blockedSource)} stone`)
  await fence()
  assert.ok(has(blockedSource, 'air'), 'operator setblock overwrote the reserved source')
  fillReservationPair()
  await fence()
  assert.ok(has(outsideReservation, 'air') && has(blockedSource, 'air'),
    'operator fill either overwrote reserved source or committed unrelated earlier cell')
  await wait(() => participants.every(state => observed(state, 'item', slab).length === 1),
    'blocked flight did not recover into an item', 8000)
  await wait(() => participants.every(state => {
    const [{ packet: { entityId } }] = observed(state, 'item', slab)
    return logs.get(state).some(e => e.event === 'metadata' && e.packet.entityId === entityId &&
      e.packet.metadata?.some(m => m.key === (state.legacy ? 7 : 8) && m.value?.itemCount === 1))
  }), 'recovered stack metadata did not arrive')
  for (const state of participants) {
    const log = logs.get(state)
    for (const [pos, block] of [[first, 'sand'], [second, 'red_sand'], [slab, 'gravel']]) {
      const flights = observed(state, 'flight', pos)
      assert.equal(flights.length, 1, `duplicate/missing ${block} flight`)
      const { entityId, objectUUID, objectData } = flights[0].packet
      assert.equal(state.bot.registry.blocksByStateId[objectData]?.name, block, 'wrong falling block wire state')
      const removed = log.filter(e => e.event === 'remove' && e.packet.entityId === entityId)
      assert.equal(removed.length, 1, 'falling removal must happen exactly once')
      assert.ok(log.indexOf(removed[0]) > log.indexOf(flights[0]))
      if (block === 'gravel') {
        const [item] = observed(state, 'item', pos)
        assert.equal(item.packet.entityId, entityId, 'recovery allocated a second entity ID')
        assert.equal(item.packet.objectUUID, objectUUID, 'recovery allocated a second entity UUID')
        assert.ok(log.indexOf(removed[0]) < log.indexOf(item), 'item spawn preceded falling removal')
        const metadata = log.find(e => e.event === 'metadata' && e.packet.entityId === entityId &&
          e.packet.metadata?.some(m => m.key === (state.legacy ? 7 : 8) && m.value?.itemCount === 1))
        const stack = metadata.packet.metadata.find(m => m.key === (state.legacy ? 7 : 8) && m.value?.itemCount === 1).value
        assert.equal(state.bot.registry.items[stack.itemId]?.name, 'gravel')
      } else {
        checkMotion(state, flights[0].packet, pos.y + 1)
        assert.equal(observed(state, 'item', pos).length, 0)
      }
    }
  }
  assert.ok(has(first.offset(0, 1, 0), 'air') && has(second.offset(0, 1, 0), 'air') &&
    has(blockedSource, 'air') && has(slab, 'stone_slab'))
  console.log(`PASS ${actor.version}: sand/red sand land; blocked gravel respawns exactly once as a same-ID item.`)
  // The change caused by starting one flight must schedule the block above it.
  // Three layers and only a single original support removal distinguish a real cascade.
  const stacked = first.offset(0, 0, -3)
  await place('stone', stacked.offset(0, -1, 0), stacked)
  const stack = ['sand', 'gravel', 'red_sand']
  for (const [i, block] of stack.entries()) {
    await place(block, stacked.offset(0, i, 0), stacked.offset(0, i + 1, 0))
  }
  dig(stacked)
  await wait(() => stack.every((block, i) => has(stacked.offset(0, i, 0), block)) &&
    has(stacked.offset(0, 3, 0), 'air'), 'stacked cascade did not finish in order', 7000).catch(error => {
    for (const state of participants) {
      console.error(state.version, state.name,
        [0, 1, 2, 3].map(y => state.bot.blockAt(stacked.offset(0, y, 0))?.name),
        logs.get(state).filter(e => inColumn(e, stacked)).map(e => [e.event, e.packet.entityId, e.packet.y, e.packet.objectData]))
    }
    throw error
  })
  for (const state of participants) {
    const flights = observed(state, 'flight', stacked)
    assert.equal(flights.length, stack.length, 'the stack spawned an extra or missing flight')
    assert.deepEqual(flights.map(e => state.bot.registry.blocksByStateId[e.packet.objectData]?.name), stack)
    assert.equal(new Set(flights.map(e => e.packet.entityId)).size, stack.length)
    const previouslyUsed = new Set([
      actor.bot.entity.id,
      viewer.bot.entity.id,
      ...observed(state, 'item', slab).map(e => e.packet.entityId)
    ])
    assert.ok(flights.every(e => !previouslyUsed.has(e.packet.entityId)), 'new flight reused another entity ID')
    for (const { packet } of flights) {
      assert.equal(logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === packet.entityId).length, 1)
    }
    assert.equal(observed(state, 'item', stacked).length, 0, 'successful cascade should not emit item drops')
  }
  // These two packets enter the same TCP stream without a fence between them.
  // Even if split across ticks, the configured two-tick deadline permits restoration.
  const restored = stacked.offset(1, 0, 0)
  await place('stone', restored.offset(0, -1, 0), restored)
  await place('sand', restored, restored.offset(0, 1, 0))
  provision('stone')
  dig(restored)
  use(restored.offset(0, -1, 0))
  await fence()
  await sleep(350)
  assert.ok(has(restored, 'stone') && has(restored.offset(0, 1, 0), 'sand'), 'support restoration failed')
  assert.ok(participants.every(state => !observed(state, 'flight', restored).length &&
    !observed(state, 'item', restored).length), 'restored support should prevent new entities')
  console.log(`PASS ${actor.version}: stacked cascade lands three blocks exactly once and restored support cancels the flight.`)
  const ranged = first.offset(1, 0, 2)
  await place('stone_slab', ranged.offset(0, -1, 0), ranged)
  await place('stone', ranged, ranged.offset(0, 1, 0))
  await place('gravel', ranged.offset(0, 1, 0), ranged.offset(0, 2, 0))
  dig(ranged.offset(0, 1, 0))
  await wait(() => participants.every(state => observed(state, 'flight', ranged).length === 1), 'range fixture did not start')
  const [initial] = observed(viewer, 'flight', ranged)
  const id = initial.packet.entityId
  await teleport(viewer, [x + 80, 4, 8.5])
  const removed = state => logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === id)
  await wait(() => removed(viewer).length === 1, 'viewer outside range did not discard flight')
  assert.equal(removed(actor).length, 0, 'continuous viewer should not discard flight early')
  await teleport(viewer, [x + 3, 4, 8.5])
  await wait(() => observed(viewer, 'flight', ranged).length === 2, 'viewer returning to range missed surviving flight')
  const [, reappeared] = observed(viewer, 'flight', ranged)
  assert.equal(reappeared.packet.entityId, id)
  assert.equal(reappeared.packet.objectUUID, initial.packet.objectUUID)
  assert.ok(logs.get(viewer).indexOf(removed(viewer)[0]) < logs.get(viewer).indexOf(reappeared))
  assert.equal(observed(actor, 'flight', ranged).length, 1)
  await wait(() => participants.every(state => observed(state, 'item', ranged).length === 1),
    'range fixture recovery item missing', 8000)
  assert.equal(removed(actor).length, 1)
  assert.equal(removed(viewer).length, 2)
  assert.ok(participants.every(state => observed(state, 'item', ranged)[0].packet.entityId === id))
  console.log(`PASS ${actor.version}: leaving/re-entering view preserves the in-flight identity and one recovery.`)
  // The supported shape changes *after* flight starts, while the origin is
  // reserved. It is not a new block at origin, nor a newly triggered flight.
  const reshaped = first.offset(-1, 0, -2)
  await place('stone_slab', reshaped.offset(0, -1, 0), reshaped)
  await place('stone', reshaped, reshaped.offset(0, 1, 0))
  await place('red_sand', reshaped.offset(0, 1, 0), reshaped.offset(0, 2, 0))
  dig(reshaped.offset(0, 1, 0))
  await wait(() => participants.every(state => observed(state, 'flight', reshaped).length === 1), 'support-change fixture did not start')
  const motionCount = state => {
    const [active] = observed(state, 'flight', reshaped)
    return fallingMotion(state, active.packet.entityId).length
  }
  // With the initial move in the spawn, the following five under-gravity
  // steps approach the slab before the sixth would cross its cell boundary.
  await wait(() => participants.every(state => motionCount(state) >= 5), 'flight did not reach blocked approach')
  await fence()
  await sleep(200)
  for (const state of participants) {
    assert.equal(motionCount(state), 5, 'blocked flight still moving over slab')
  }
  assert.ok(has(reshaped, 'stone_slab') && has(reshaped.offset(0, 1, 0), 'air') &&
    has(reshaped.offset(0, 2, 0), 'air'))
  for (const state of participants) {
    const [active] = observed(state, 'flight', reshaped)
    assert.ok(!logs.get(state).some(e => e.event === 'remove' && e.packet.entityId === active.packet.entityId))
  }
  provision('glass')
  dig(reshaped)
  use(reshaped.offset(0, -1, 0))
  await fence()
  await wait(() => has(reshaped, 'glass') && has(reshaped.offset(0, 1, 0), 'red_sand') &&
    has(reshaped.offset(0, 2, 0), 'air'), 'active flight did not resume and land on player-built support')
  for (const state of participants) {
    const flights = observed(state, 'flight', reshaped)
    assert.equal(flights.length, 1, 'replacing the floor triggered a second flight')
    checkMotion(state, flights[0].packet, reshaped.y + 2)
    assert.equal(logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === flights[0].packet.entityId).length, 1)
    assert.equal(observed(state, 'item', reshaped).length, 0, 'resumed flight must not also recover as a drop')
  }
  console.log(`PASS ${actor.version}: active blocked flight resumes onto player-built full glass without a duplicate.`)
  console.log(`PASS ${actor.version}: actor and observer receive accurate falling motion and no stale motion while blocked.`)
  // A true double slab has a full-cube collision; the half floor already
  // used above remains an explicitly different, blocked case.
  const stackedSlab = first.offset(0, 0, 3)
  await place('stone_slab', stackedSlab.offset(0, -1, 0), stackedSlab)
  provision('stone_slab')
  use(stackedSlab)
  const slabBlock = state => state.bot.blockAt(stackedSlab)
  await wait(() => participants.every(state => slabBlock(state)?.getProperties()?.type === 'double'),
    'second slab did not merge into the original block')
  for (const state of participants) {
    const slab = slabBlock(state)
    assert.equal(String(slab.getProperties().waterlogged), 'false')
    const registry = state.bot.registry
    const shapes = registry.blockCollisionShapes
    const localState = slab.stateId - registry.blocksByName.stone_slab.minStateId
    assert.deepEqual(shapes.shapes[shapes.blocks.stone_slab[localState]], [[0, 0, 0, 1, 1, 1]])
  }
  await place('stone', stackedSlab, stackedSlab.offset(0, 1, 0))
  await place('gravel', stackedSlab.offset(0, 1, 0), stackedSlab.offset(0, 2, 0))
  dig(stackedSlab.offset(0, 1, 0))
  await wait(() => has(stackedSlab.offset(0, 1, 0), 'gravel') && has(stackedSlab.offset(0, 2, 0), 'air'),
    'dry double slab did not support landing')
  for (const state of participants) {
    const flights = observed(state, 'flight', stackedSlab)
    assert.equal(flights.length, 1)
    checkMotion(state, flights[0].packet, stackedSlab.y + 2)
    assert.equal(logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === flights[0].packet.entityId).length, 1)
    assert.equal(observed(state, 'item', stackedSlab).length, 0)
    assert.equal(slabBlock(state).getProperties().type, 'double')
  }
  console.log(`PASS ${actor.version}: dry player-built double stone slab catches gravel; halves stay unsupported.`)
  // The original blocked gravel recovery is still in view. With full
  // storage, approaching must leave the trusted stack on the ground.
  const recoveredId = observed(actor, 'item', slab)[0].packet.entityId
  const gravelCount = () => actor.bot.inventory.items().filter(item => item.name === 'gravel')
    .reduce((n, item) => n + item.count, 0)
  const removedCount = state => logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === recoveredId).length
  const itemCount = state => observed(state, 'item', slab).filter(e => e.packet.entityId === recoveredId).length
  // The earlier viewer-range case deliberately untracked prior items as
  // well. Account only for pickups after the current view interval started.
  const baseline = participants.map(state => ({ removes: removedCount(state), spawns: itemCount(state) }))
  const itemEvents = (removals) => participants.every((state, index) =>
    removedCount(state) === baseline[index].removes + removals && itemCount(state) === baseline[index].spawns)
  assert.ok(baseline.every(state => state.spawns > 0 && state.spawns === state.removes))
  const stone = new Item(actor.bot.registry.itemsByName.stone.id, 64)
  for (let slot = 9; slot <= 44; slot++) {
    actor.bot._client.write('set_creative_slot', { slot, item: Item.toNotch(stone) })
  }
  await fence()
  assert.equal(gravelCount(), 0)
  // Ordinary movement in the same chunk (rather than a server teleport)
  // preserves both tracking intervals and permits exact removal accounting.
  positionPacket(actor, [slab.x + 0.5, blockedSource.y + 0.125, slab.z + 0.5], false)
  await fence()
  await sleep(350)
  assert.equal(gravelCount(), 0, 'full authoritative storage somehow accepted gravel')
  assert.ok(itemEvents(0), 'item disappeared with no room to pick it up')
  actor.bot._client.write('set_creative_slot', { slot: 9, item: Item.toNotch(null) })
  await fence()
  await wait(() => actor.bot.inventory.slots[9]?.name === 'gravel' &&
    actor.bot.inventory.slots[9]?.count === 1 && itemEvents(1),
  'the reopened slot did not receive exactly one authoritative gravel and a final removal')
  await sleep(200)
  assert.equal(gravelCount(), 1)
  assert.ok(itemEvents(1))
  assert.ok(has(blockedSource, 'air'))
  console.log(`PASS ${actor.version}: full storage leaves recovery intact; one free slot gets exactly one gravel without respawn.`)
  // Return to the entrance before executing the successful post-recovery write.
  positionPacket(actor, [x, 4, 5.5], true)
  await fence()
  fillReservationPair()
  await wait(() => has(outsideReservation, 'stone') && has(blockedSource, 'stone'),
    'operator fill did not become available after source reservation released')
  actor.bot.chat(`/setblock ${coordinates(blockedSource)} air`)
  await wait(() => has(outsideReservation, 'stone') && has(blockedSource, 'air'),
    'operator setblock did not become available after recovery')
  assert.ok(itemEvents(1))
  console.log(`PASS ${actor.version}: setblock refusal and atomic fill during a flight; both work after recovery.`)
  // Start one block from ordinary side placement (without subsequent
  // digging), and two more from a single operator fill that removes support.
  const stackedAnchor = first.offset(-3, 0, 2)
  const sideLanding = stackedAnchor.offset(1, 0, 0)
  for (let dy = 0; dy <= 2; dy++) {
    await place('stone', stackedAnchor.offset(0, dy - 1, 0), stackedAnchor.offset(0, dy, 0))
  }
  provision('sand')
  actor.bot._client.write('block_place', {
    hand: 0, location: stackedAnchor.offset(0, 2, 0), direction: 5, cursorX: 1,
    cursorY: 0.5, cursorZ: 0.5, insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  await wait(() => has(sideLanding, 'sand') && has(sideLanding.offset(0, 2, 0), 'air'),
    'unsupported block placed on a wall side never fell')
  const filled = [first.offset(1, 0, -1), first.offset(2, 0, -1)]
  for (const pos of filled) {
    await place('stone', pos.offset(0, -1, 0), pos)
    await place('gravel', pos, pos.offset(0, 1, 0))
  }
  actor.bot.chat(`/fill ${coordinates(filled[0])} ${coordinates(filled[1])} air`)
  await wait(() => filled.every(pos => has(pos, 'gravel') && has(pos.offset(0, 1, 0), 'air')),
    'operator fill did not trigger both newly unsupported gravel blocks')
  for (const state of participants) {
    for (const [pos, name, sourceY] of [
      [sideLanding, 'sand', sideLanding.y + 2],
      ...filled.map(pos => [pos, 'gravel', pos.y + 1])
    ]) {
      const flights = observed(state, 'flight', pos)
      assert.equal(flights.length, 1)
      const [spawn] = flights
      assert.equal(state.bot.registry.blocksByStateId[spawn.packet.objectData]?.name, name)
      checkMotion(state, spawn.packet, sourceY)
      assert.equal(logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === spawn.packet.entityId).length, 1)
      assert.equal(observed(state, 'item', pos).length, 0)
    }
  }
  console.log(`PASS ${actor.version}: unsupported wall-side placement and operator support removal start exactly one flight each.`)
  // Both cases move an actual player into the flight only after it has started.
  const viewerHome = [x + 3, 4, 8.5]
  const observedViewerAt = expected => {
    const target = actor.bot.players[viewer.name]?.entity?.position
    return target && [target.x, target.y, target.z].every((v, i) => Math.abs(v - expected[i]) < 0.0001)
  }
  for (const [pos, sustained] of [[first.offset(-1, 0, 1), false], [first.offset(0, 0, 1), true]]) {
    for (let dy = 0; dy < 5; dy++) await place('stone', pos.offset(0, dy - 1, 0), pos.offset(0, dy, 0))
    const source = pos.offset(0, 5, 0)
    await place('gravel', source.offset(0, -1, 0), source)
    for (let dy = 4; dy >= 0; dy--) dig(pos.offset(0, dy, 0))
    await wait(() => participants.every(state => observed(state, 'flight', pos).length === 1), 'no flight before blocker enters')
    const [active] = observed(actor, 'flight', pos)
    const id = active.packet.entityId
    const blocker = [pos.x + 0.5, pos.y, pos.z + 0.5]
    positionPacket(viewer, blocker, true)
    await fence(viewer)
    await wait(() => observedViewerAt(blocker), 'actor never saw the blocker at its reserved test grid')
    // Standing bounds occupy y4 and y5; predict the last safe step.
    let feet = source.y
    let vy = 0
    let safeSteps = 0
    while (feet + vy - 0.04 >= pos.y + 2 && safeSteps < 40) {
      feet += vy - 0.04
      vy = (vy - 0.04) * 0.98
      safeSteps++
    }
    assert.ok(safeSteps > 1 && safeSteps < 40)
    await wait(() => participants.every(state => fallingMotion(state, id).length >= safeSteps - 1),
      'flight did not reach the player-clearance boundary')
    await sleep(250)
    for (const state of participants) {
      assert.equal(fallingMotion(state, id).length, safeSteps - 1, 'flight continued into a live player')
    }
    assert.ok(has(pos, 'air') && has(pos.offset(0, 1, 0), 'air'),
      'falling block intersected the player’s feet or head')
    if (sustained) {
      await wait(() => participants.every(state => observed(state, 'item', pos).length === 1),
        'sustained player obstruction did not recover', 9000)
      for (const state of participants) {
        const [item] = observed(state, 'item', pos)
        assert.equal(item.packet.entityId, id)
        assert.equal(item.packet.objectUUID, active.packet.objectUUID)
        assert.equal(item.packet.y, source.y + 0.125)
        await wait(() => logs.get(state).some(e => e.event === 'metadata' && e.packet.entityId === id &&
          e.packet.metadata?.some(m => m.key === (state.legacy ? 7 : 8) &&
            m.value?.itemCount === 1 && state.bot.registry.items[m.value.itemId]?.name === 'gravel')),
        'blocked player case did not recover exactly one gravel')
      }
      assert.ok(has(pos, 'air') && has(pos.offset(0, 1, 0), 'air'))
    } else {
      positionPacket(viewer, viewerHome, true)
      await fence(viewer)
      await wait(() => observedViewerAt(viewerHome), 'actor never saw the blocker leave its grid')
      await wait(() => has(pos, 'gravel'), 'flight did not resume once the player left the column')
      assert.ok(participants.every(state => observed(state, 'item', pos).length === 0))
    }
    for (const state of participants) {
      assert.equal(observed(state, 'flight', pos).length, 1)
      assert.equal(logs.get(state).filter(e => e.event === 'remove' && e.packet.entityId === id).length, 1)
      checkMotion(state, observed(state, 'flight', pos)[0].packet, source.y, safeSteps - 1)
    }
    assert.ok(has(source, 'air'))
    positionPacket(viewer, viewerHome, true)
    await fence(viewer)
  }
  console.log(`PASS ${actor.version}: live player clearance pauses flight, resumes on departure, and recovers when obstruction persists.`)









}

async function prepareHeightFixture (server, { label, playerY, targetY, ground = 'grass_block', expectedDimension }) {
  const legacy = enter(server, profiles[0])
  const actor = enter(server, profiles[2])
  const modern = enter(server, profiles[5])
  const participants = [legacy, actor, modern]
  for (const state of participants) state.bot._client.once('login', p => {
    state.fixtureDimension = p.worldState?.name ?? p.worldName
  })
  const wait = (ready, message, timeout) => until(ready, label + ": " + message,
    () => participants.map(state => problem(server, state)).find(Boolean), timeout)
  const teleport = async (state, x, z) => {
    await wait(() => state.bot.entity && state.positions, 'client did not join')
    const previous = state.positions
    const at = [x, playerY, z]
    state.bot.chat('/tp ' + at.join(' '))
    await wait(() => state.positions > previous && equal(state.position, at), 'fixture teleport missing')
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), playerY - 1, Math.floor(z)))?.name === ground,
      'ordinary flat terrain not loaded')
    positionPacket(state, at, true)
    const marker = `mcfall_height_${state.name}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(m => m.includes(marker)), 'teleport fence missing')
  }
  await Promise.all([teleport(actor, 8.5, 5.5), teleport(legacy, 11.5, 5.5), teleport(modern, 11.5, 8.5)])
  if (expectedDimension) for (const state of participants) assert.equal(state.fixtureDimension, expectedDimension)
  const logs = new Map()
  for (const state of participants) {
    const seen = { flight: [], item: [], moves: [], removes: [], ordered: [], metadata: [] }
    logs.set(state, seen)
    const client = state.bot._client
    client.on('spawn_entity', packet => {
      if (packet.x !== 8.5 || packet.z !== 7.5) return
      if (packet.type === state.bot.registry.entitiesByName.falling_block.id) {
        seen.flight.push(packet)
        seen.ordered.push(['flight', packet.entityId])
      }
      if (packet.type === state.bot.registry.entitiesByName.item.id) {
        seen.item.push(packet)
        seen.ordered.push(['item', packet.entityId])
      }
    })
    client.on(state.legacy ? 'entity_teleport' : 'sync_entity_position', packet => seen.moves.push(packet))
    client.on('entity_metadata', packet => seen.metadata.push(packet))
    client.on('entity_destroy', packet => {
      seen.removes.push(...packet.entityIds)
      for (const id of packet.entityIds) seen.ordered.push(['remove', id])
    })
  }
  const Item = prismarineItem(actor.bot.registry)
  const target = new Vec3(8, targetY, 7)
  const provision = name => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: 0 })
  }
  const place = async (name, pos) => {
    provision(name)
    actor.bot._client.write('block_place', {
      hand: 0, location: pos.offset(0, -1, 0), direction: 1, cursorX: 0.5,
      cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
    await wait(() => [actor, modern].every(state => state.bot.blockAt(pos)?.name === name),
      'could not place ' + name + ' at ' + pos)
  }
  return { actor, participants, wait, logs, target, place }
}

async function checkLegacyHeightBoundary (server) {
  const { actor, participants, wait, logs, target, place } = await prepareHeightFixture(server, {
    label: 'legacy height boundary', playerY: 254, targetY: 254
  })
  for (let dy = 0; dy < 5; dy++) await place('stone', target.offset(0, dy, 0))
  await place('gravel', target.offset(0, 5, 0))
  for (let dy = 4; dy >= 0; dy--) actor.bot._client.write('block_dig', {
    status: 0, location: target.offset(0, dy, 0), face: 1, sequence: ++actor.sequence
  })
  await wait(() => participants.every(state => state.bot.blockAt(target)?.name === 'gravel'),
    'gravel did not land inside all protocols’ height range')
  const baseline = logs.get(actor).flight[0]
  assert.ok(baseline.y > 256)
  for (const state of participants) {
    const seen = logs.get(state)
    assert.equal(seen.flight.length, 1)
    const [flight] = seen.flight
    assert.equal(flight.entityId, baseline.entityId)
    assert.equal(flight.objectUUID, baseline.objectUUID)
    assert.equal(state.bot.registry.blocksByStateId[flight.objectData]?.name, 'gravel')
    assert.equal(seen.removes.filter(id => id === flight.entityId).length, 1)
    assert.equal(seen.item.length, 0)
    const path = [flight, ...seen.moves.filter(p => p.entityId === flight.entityId)]
    assert.ok(path.length > 1)
    if (state.legacy) {
      assert.ok(path.every(p => p.y >= 0 && p.y < 256), '1.16.5 received an out-of-range height')
    } else {
      assert.ok(path[0].y > 256 && path.at(-1).y < 256, 'modern viewer missed the boundary crossing')
    }
  }
  console.log('PASS 1.16.5/1.21.4/1.21.11: falling entity enters legacy height range once without changing identity.')
}

async function checkBottomRecovery (server) {
  const { actor, participants, wait, logs, target, place } = await prepareHeightFixture(server, {
    label: 'bottom recovery', playerY: 4, targetY: 0
  })
  await place('stone', target.offset(0, 4, 0))
  await place('gravel', target.offset(0, 5, 0))
  for (let dy = 4; dy >= 0; dy--) actor.bot._client.write('block_dig', {
    status: 0, location: target.offset(0, dy, 0), face: 1, sequence: ++actor.sequence
  })
  await wait(() => participants.every(state => state.bot.blockAt(target)?.name === 'air'),
    'the actual bedrock corridor did not open')
  const recoveredStack = state => {
    const { item, metadata } = logs.get(state)
    return metadata.find(p => p.entityId === item[0]?.entityId &&
      p.metadata.some(m => m.key === (state.legacy ? 7 : 8) && m.value?.itemCount === 1))
      ?.metadata.find(m => m.key === (state.legacy ? 7 : 8))?.value
  }
  await wait(() => participants.every(state => logs.get(state).item.length === 1 && recoveredStack(state)),
    'blocked world-bottom flight did not recover a one-item stack', 14000)
  const baseline = logs.get(actor).flight[0]
  assert.ok(baseline.y > 4)
  for (const state of participants) {
    const seen = logs.get(state)
    assert.equal(seen.flight.length, 1)
    const [flight] = seen.flight
    const [item] = seen.item
    assert.equal(flight.entityId, baseline.entityId)
    assert.equal(flight.objectUUID, baseline.objectUUID)
    assert.equal(item.entityId, flight.entityId)
    assert.equal(item.objectUUID, flight.objectUUID)
    assert.equal(item.y, 5.125, 'recovery not at the reserved source')
    assert.equal(state.bot.registry.items[recoveredStack(state).itemId]?.name, 'gravel')
    assert.equal(state.bot.registry.blocksByStateId[flight.objectData]?.name, 'gravel')
    assert.deepEqual(seen.ordered.filter(([, id]) => id === flight.entityId).map(([event]) => event),
      ['flight', 'remove', 'item'])
    const path = [flight, ...seen.moves.filter(p => p.entityId === flight.entityId)]
    assert.ok(path.length > 1)
    if (state.legacy) {
      assert.ok(path.every(p => p.y >= 0 && p.y < 256), '1.16.5 received a negative flight height')
    } else {
      assert.ok(path.every(p => p.y >= -64) && path.at(-1).y < -62,
        'modern flight never reached its real lower height bound')
    }
    assert.equal(state.bot.blockAt(target.offset(0, 5, 0))?.name, 'air')
  }
  console.log('PASS 1.16.5/1.21.4/1.21.11: world-bottom flight recovers once at origin; legacy never receives negative heights.')
}

async function checkDimensionFloor (server, dimension, ground) {
  const { actor, participants, wait, logs, target, place } = await prepareHeightFixture(server, {
    label: dimension + ' floor', playerY: 64, targetY: 64, ground, expectedDimension: dimension
  })
  for (const state of participants) {
    const shapes = state.bot.registry.blockCollisionShapes
    const id = shapes.blocks[ground]
    assert.deepEqual(shapes.shapes[id], [[0, 0, 0, 1, 1, 1]])
    assert.equal(state.bot.blockAt(target.offset(0, -1, 0))?.name, ground)
  }
  await place('stone', target)
  await place('sand', target.offset(0, 1, 0))
  actor.bot._client.write('block_dig', { status: 0, location: target, face: 1, sequence: ++actor.sequence })
  await wait(() => participants.every(state => state.bot.blockAt(target)?.name === 'sand'),
    'ordinary sand did not land on the dimension’s native floor')
  const baseline = logs.get(actor).flight[0]
  for (const state of participants) {
    const seen = logs.get(state)
    assert.equal(seen.flight.length, 1)
    assert.equal(seen.flight[0].entityId, baseline.entityId)
    assert.equal(seen.flight[0].objectUUID, baseline.objectUUID)
    assert.equal(state.bot.registry.blocksByStateId[seen.flight[0].objectData]?.name, 'sand')
    assert.equal(seen.removes.filter(id => id === baseline.entityId).length, 1)
    assert.equal(seen.item.length, 0)
    assert.equal(state.bot.blockAt(target.offset(0, 1, 0))?.name, 'air')
    assert.equal(state.bot.blockAt(target.offset(0, -1, 0))?.name, ground)
  }
  console.log(`PASS 1.16.5/1.21.4/1.21.11: ${dimension} natively lands sand on ${ground} exactly once.`)
}

try {
  for (const [label, feature, persistent, powder, wetPowder] of (waterLandingFixture ? [
    ['water-source-off', true, false, false, false],
    ['water-source-on', true, false, false, true]
  ] : powderContactFixture ? [
    ['dry-only-powder', true, false, true, false],
    ['wet-powder-opt-in', true, false, true, true]
  ] : powderFixture ? [
    ['ordinary-gravity-only', true, false, false],
    ['persistent-powder-guard', true, true, true],
    ['volatile-powder-on', true, false, true]
  ] : [
    ['default-off', false, false],
    ['persistent-guard', true, true],
    ['volatile-on', true, false]
  ])) {
    const server = await launch(label, feature, persistent, 0, 'overworld', powder, wetPowder)
    await Promise.all(versions.map((_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), ((powderContactFixture || waterLandingFixture) ? wetPowder : feature && !persistent && (!powderFixture || powder)))))
    await stop(server, true)
  }
  if (!spectatorFixture && !powderFixture && !powderContactFixture && !waterLandingFixture) {
    const elevated = await launch('legacy-height-boundary', true, false, 250)
    await checkLegacyHeightBoundary(elevated)
    await stop(elevated, true)
    const bottom = await launch('world-bottom-recovery', true, false)
    await checkBottomRecovery(bottom)
    await stop(bottom, true)
    for (const [cfg, dimension, floor] of [
      ['nether', 'minecraft:the_nether', 'netherrack'],
      ['end', 'minecraft:the_end', 'end_stone']
    ]) {
      const server = await launch('default-floor-' + cfg, true, false, 0, cfg)
      await checkDimensionFloor(server, dimension, floor)
      await stop(server, true)
    }
  }
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
