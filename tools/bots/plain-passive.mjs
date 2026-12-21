// Static passive entity lifecycle using real local protocol clients, never a production server.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mcData from 'minecraft-data'
import prismarineItem from 'prismarine-item'
import { openClient, versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-passive-'))
const binary = process.env.MC_PASSIVE_BINARY
  ? resolve(process.env.MC_PASSIVE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const tetherReacquire = process.env.MC_PASSIVE_TETHER_REACQUIRE === '1'
const tethering = tetherReacquire || process.env.MC_PASSIVE_TETHER === '1'
const stepping = process.env.MC_PASSIVE_STEP === '1'
const avoiding = process.env.MC_PASSIVE_AVOID === '1'
const descending = process.env.MC_PASSIVE_DESCEND === '1'
const lureOwnership = process.env.MC_PASSIVE_COW_LURE_OWNER === '1'
const cowLure = lureOwnership || process.env.MC_PASSIVE_COW_LURE === '1'
const chickenCropLure = process.env.MC_PASSIVE_CHICKEN_CROP_LURE === '1'
assert.ok(!chickenCropLure || (!cowLure && process.env.MC_PASSIVE_COW !== '1'), 'Run the chicken crop lure separately')
const luring = cowLure || chickenCropLure
const cow = cowLure || process.env.MC_PASSIVE_COW === '1'
const passiveSpecies = cow ? 'cow' : 'chicken'
const spawnCommand = '/morecore test-chicken spawn' + (cow ? ' cow' : '')
const climbing = descending || process.env.MC_PASSIVE_CLIMB === '1'
const wandering = avoiding || climbing || process.env.MC_PASSIVE_WANDER === '1'
const navigateExit = process.env.MC_PASSIVE_NAVIGATE_EXIT === '1'
const navigateRepair = process.env.MC_PASSIVE_NAVIGATE_REPAIR === '1'
const invalidateCorner = process.env.MC_PASSIVE_INVALIDATE_CORNER === '1'
const navigateCorner = invalidateCorner || process.env.MC_PASSIVE_NAVIGATE_CORNER === '1'
assert.ok(Number(navigateExit) + Number(navigateRepair) + Number(navigateCorner) <= 1, 'Run navigation scenarios separately')
const navigating = navigateExit || navigateRepair || navigateCorner || process.env.MC_PASSIVE_NAVIGATE === '1'
const following = process.env.MC_PASSIVE_FOLLOW === '1'
const fleeing = process.env.MC_PASSIVE_FLEE === '1'
const staleAttack = process.env.MC_PASSIVE_STALE_ATTACK === '1'
assert.ok(!staleAttack || !fleeing, 'Run stale-attack proof without flee')
const sparring = staleAttack || fleeing || process.env.MC_PASSIVE_SPAR === '1'
const glowing = process.env.MC_PASSIVE_GLOW === '1'
const pecking = process.env.MC_PASSIVE_PECK === '1'
const touching = process.env.MC_PASSIVE_TOUCH === '1'
const beetFeeding = process.env.MC_PASSIVE_BEET_FEED === '1'
const feeding = process.env.MC_PASSIVE_FEED === '1' || beetFeeding
assert.ok(Number(stepping) + Number(wandering) + Number(following) + Number(navigating) + Number(pecking) + Number(glowing) + Number(sparring) + Number(touching) + Number(feeding) + Number(luring) + Number(tethering) <= 1, 'Run passive features separately')
const clients = []
const lines = []
const gameTimeSamples = []
let proc, serverError, exit, port

function operator (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return { name, uuid: h.replace(/^(........)(....)(....)(....)/, '$1-$2-$3-$4-'), level: 3 }
}

async function until (ready, message, observers = []) {
  const end = performance.now() + 10_000
  while (!ready()) {
    if (serverError) throw serverError
    const err = observers.find(viewer => viewer.error)
    if (err) throw new Error(`${err.username}: ${err.error}`)
    if (performance.now() > end) throw new Error(`${message}: ${lines.slice(-12).join(' | ')}`)
    await sleep(20)
  }
}

function enter (version, username) {
  const viewer = openClient(port, version, username)
  const kind = version === '1.16.5' ? 'spawn_entity_living' : 'spawn_entity'
  const type = mcData(version).entitiesByName[passiveSpecies].id
  viewer.events = []
  viewer.responses = []
  if (lureOwnership) viewer.client.once('login', ({ entityId }) => { viewer.ownEntityId = entityId })
  viewer.blocks = new Map()
  viewer.slots = Array(46).fill(null)
  viewer.client.on('packet', (packet, meta) => {
    if (meta.name === kind && packet.type === type) {
      viewer.events.push({ event: 'chicken', id: packet.entityId, uuid: packet.objectUUID ?? packet.entityUUID,
        pos: [packet.x, packet.y, packet.z], yaw: packet.yaw, pitch: packet.pitch & 255, head: packet.headPitch })
    } else if (['entity_teleport', 'sync_entity_position'].includes(meta.name)) {
      viewer.events.push({ event: 'move', id: packet.entityId, pos: [packet.x, packet.y, packet.z],
        yaw: packet.yaw, pitch: packet.pitch, ground: packet.onGround })
    } else if (meta.name === 'entity_look') {
      viewer.events.push({ event: 'look', id: packet.entityId, yaw: packet.yaw,
        pitch: packet.pitch & 255, ground: packet.onGround })
    } else if (meta.name === 'entity_head_rotation') {
      viewer.events.push({ event: 'head', id: packet.entityId, yaw: packet.headYaw })
    } else if (meta.name === 'entity_metadata') {
      const flags = packet.metadata.find(entry => entry.key === 0)
      if (flags) viewer.events.push({ event: 'flags', id: packet.entityId, value: flags.value })
    } else if (meta.name === 'entity_destroy') {
      for (const id of packet.entityIds) viewer.events.push({ event: 'remove', id })
    } else if (meta.name === 'map_chunk') {
      viewer.events.push({ event: 'chunk', x: packet.x, z: packet.z })
    } else if (meta.name === 'unload_chunk') {
      viewer.events.push({ event: 'forget', x: packet.chunkX, z: packet.chunkZ })
    } else if (meta.name === 'respawn') {
      viewer.events.push({ event: 'respawn' })
    } else if (meta.name === 'hurt_animation' || (meta.name === 'entity_status' && packet.entityStatus === 2)) {
      viewer.events.push({ event: 'hurt', id: packet.entityId })
    } else if (meta.name === 'entity_status' && packet.entityStatus === 18) {
      viewer.events.push({ event: 'fed', id: packet.entityId })
    } else if (meta.name === 'set_slot' && packet.windowId === 0) {
      viewer.slots[packet.slot] = packet.item
    } else if (meta.name === 'window_items' && packet.windowId === 0) {
      viewer.slots = packet.items.slice()
    } else if (meta.name === 'block_change') {
      const { x, y, z } = packet.location
      viewer.blocks.set(`${x},${y},${z}`, packet.type)
    } else if (['chat', 'system_chat'].includes(meta.name)) {
      viewer.responses.push(JSON.stringify(packet))
    }
  })
  clients.push(viewer)
  return viewer
}

function count (viewer, event, id = undefined) {
  return viewer.events.filter(e => e.event === event && (id === undefined || e.id === id)).length
}

function ready (viewer) { return viewer.joined && viewer.centerChunkReady }
function consoleCommand (command) { proc.stdin.write(`${command}\n`) }

async function queryAge () {
  const previous = gameTimeSamples.length
  consoleCommand('time query gametime')
  let text
  await until(() => {
    text = gameTimeSamples[previous]
    return text !== undefined
  }, 'Could not query local fixture age')
  return Number(text.match(/commands\.time\.query (\d+)/)[1])
}

async function waitGameTicks (ticks) {
  const start = await queryAge()
  for (let i = 0; i < 50; i++) {
    await sleep(100)
    if (await queryAge() >= start + ticks) return
  }
  assert.fail(`Local server did not advance ${ticks} ticks`)
}

function checkSpawnInChunk (viewer, id) {
  const spawnAt = viewer.events.findIndex(e => e.event === 'chicken' && e.id === id)
  assert.ok(spawnAt > 0)
  assert.ok(viewer.events.slice(0, spawnAt).some(e => e.event === 'chunk' && e.x === 0 && e.z === 0),
    `${viewer.version}: chicken arrived before its terrain`)
}

try {
  await writeFile(join(root, 'eula.txt'), 'eula=true\n') // MoreCore's local test fixture only.
  await writeFile(join(root, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n')
  // The plain-block fixture command may edit dirt but deliberately cannot edit grass
  // blocks with their own state. Keep the same four-layer spawn height.
  const floor = stepping ? 'flat-layers = "minecraft:bedrock,3*minecraft:dirt"\n' : ''
  const harvest = feeding ? 'experimental-crop-soil = true\nexperimental-ground-items = true\nexperimental-wheat-harvest = true\n' +
    (beetFeeding ? 'experimental-beetroot-harvest = true\n' : '') : ''
  await writeFile(join(root, 'morecore.toml'), `[world]\nmultiworld = true\n${floor}${harvest}[threading]\ntick-threads = 2\n`)
  await writeFile(join(root, 'ops.json'), JSON.stringify([operator('PassiveOp')]))
  proc = spawn(binary, [], { cwd: root, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' } })
  proc.once('error', error => { serverError = error })
  proc.stdin.on('error', error => { serverError ??= error })
  exit = new Promise(resolve => proc.once('close', (code, signal) => {
    serverError ??= new Error(`Fixture exited: ${code ?? signal}`)
    resolve({ code, signal })
  }))
  for (const stream of [proc.stdout, proc.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      if (/commands\.time\.query \d+/.test(line)) gameTimeSamples.push(line)
      lines.push(line)
      if (lines.length > 200) lines.shift()
      const listener = line.match(/Starting Minecraft server on 127\.0\.0\.1:(\d+)/)
      if (listener) port = Number(listener[1])
    })
  }
  await until(() => port && lines.some(line => line.includes('Done (')), 'Fixture did not bind')
  const admin = enter('1.21.11', 'PassiveOp')
  const near = versions.map((version, i) => enter(version, `PassiveNear${i}`))
  const far = enter('1.21.11', 'PassiveFar')
  await until(() => [admin, ...near, far].every(ready), 'Clients did not receive terrain', [admin, ...near, far])
  assert.ok(clients.every(c => count(c, 'chicken') === 0), 'Entity appeared without explicit spawn')

  near[0].client.chat(spawnCommand)
  await until(() => near[0].responses.some(p => p.includes('command.unknown.command')),
    'Guest did not get permission refusal', [near[0]])
  assert.ok(clients.every(c => count(c, 'chicken') === 0))

  consoleCommand('tp PassiveFar 256.5 4 0.5')
  await until(() => far.x === 256.5 && ready(far), 'Distant player did not teleport', [far])
  admin.client.chat(spawnCommand)
  await until(() => [admin, ...near].every(c => count(c, 'chicken') === 1), 'Versioned chicken packets were not received', [admin, ...near])
  const first = admin.events.find(e => e.event === 'chicken')
  assert.deepEqual(first.pos, [2.5, 4, 0.5])
  for (const viewer of [admin, ...near]) {
    assert.deepEqual(viewer.events.find(e => e.event === 'chicken'), first)
    checkSpawnInChunk(viewer, first.id)
  }
  assert.equal(count(far, 'chicken'), 0)

  admin.client.chat('/morecore test-chicken spawn')
  await until(() => admin.responses.some(p => p.includes(`One passive ${passiveSpecies} already exists.`)),
    'Repeated spawn did not honor the cap', [admin])
  assert.equal(count(admin, 'chicken'), 1)

  let expectedPose = first
  if (cow && !luring) {
    const watchers = [admin, ...near]
    await sleep(1150)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 0), 'Cow wandered before explicit opt-in')
    consoleCommand('morecore test-chicken spar on\nmorecore test-chicken wander on')
    await until(() => lines.some(line => line.includes('This action requires a chicken fixture.'))
      && watchers.every(c => count(c, 'move', first.id) === 1), 'Cow did not use shared bounded wandering', watchers)
    consoleCommand('morecore test-chicken wander off')
    for (const watcher of watchers) {
      const move = watcher.events.find(e => e.id === first.id && e.event === 'move')
      assert.deepEqual(move.pos, [3.5, 4, 0.5])
    }
    expectedPose = { ...first, pos: [3.5, 4, 0.5], yaw: -64, head: -64 }
  }
  if (luring) {
    const watchers = [admin, ...near]
    const Item = prismarineItem(admin.version)
    const registry = mcData(admin.version)
    const held = item => {
      const stack = item && new Item(registry.itemsByName[item].id, 1)
      admin.client.write('set_creative_slot', { slot: 44, item: Item.toNotch(stack) })
      admin.client.write('held_item_slot', { slotId: 8 })
    }
    const fence = async () => {
      const cut = admin.responses.length
      admin.client.chat('/list')
      await until(() => admin.responses.slice(cut).some(p => p.includes('commands.list.players')),
        'Owner packets were not processed in order', [admin])
    }
    const rejectedItem = chickenCropLure ? 'pumpkin' : 'wheat_seeds'
    const lureItem = chickenCropLure ? 'pumpkin_seeds' : 'wheat'
    consoleCommand('gamemode creative PassiveOp\ntp PassiveOp 6.5 4 0.5\nmorecore test-chicken wander lure')
    await until(() => admin.x === 6.5 && lines.some(line => line.includes('Passive chicken wandering: lure.')),
      `Could not start ${passiveSpecies} luring goal`, watchers)
    held(rejectedItem)
    await fence()
    if (lureOwnership) {
      // A real, distinct player on the opposite side holds wheat. Observe
      // the server's applied main-hand equipment, not merely our input packet.
      const guest = near[2]
      let guestWheatObserved = false
      admin.client.on('entity_equipment', packet => {
        if (packet.entityId !== guest.ownEntityId) return
        const held = packet.equipments.find(entry => entry.slot === 0)
        if (held && Item.fromNotch(held.item)?.name === 'wheat') guestWheatObserved = true
      })
      consoleCommand('gamemode creative PassiveNear2\ntp PassiveNear2 -0.5 4 0.5')
      await until(() => guest.x === -0.5 && ready(guest), 'Guest lure distance was not established', [guest])
      guest.client.write('set_creative_slot', { slot: 44, item: Item.toNotch(new Item(registry.itemsByName.wheat.id, 1)) })
      guest.client.write('held_item_slot', { slotId: 8 })
      await until(() => guestWheatObserved, 'Server did not confirm the guest wheat equipment', [admin, guest])
    }

    await waitGameTicks(25)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 0), `${passiveSpecies} followed the rejected ${rejectedItem}`)
    held(lureItem)
    await fence()
    await until(() => watchers.every(c => count(c, 'move', first.id) === 1),
      `${passiveSpecies} did not follow ${lureItem}`, watchers)
    held(null)
    await fence()
    await waitGameTicks(25)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 1), `${passiveSpecies} followed after ${lureItem} was removed`)
    held(lureItem)
    await fence()
    await until(() => watchers.every(c => count(c, 'move', first.id) === 2),
      `${passiveSpecies} did not resume toward the restored lure`, watchers)
    for (const watcher of watchers) {
      const moves = watcher.events.filter(e => e.id === first.id && e.event === 'move')
      assert.deepEqual(moves.map(e => e.pos), [[3.5, 4, 0.5], [4.5, 4, 0.5]])
      assert.equal(count(watcher, 'fed', first.id), 0)
    }
    consoleCommand('morecore test-chicken wander off')
    expectedPose = { ...first, pos: [4.5, 4, 0.5], yaw: -64, head: -64 }
    console.log(chickenCropLure
      ? 'PASS passive chicken crop lure: pumpkin and empty hand fail; pumpkin seeds attract across all three observers without feeding.'
      : 'PASS passive cow lure: wheat seeds and empty hand fail; wheat attracts without chicken interactions.')
    if (lureOwnership) console.log('PASS passive cow lure ownership: held wheat was confirmed for a nearer guest but only the owner attracted the cow.')
  }
  if (tethering) {
    const watchers = [admin, ...near]
    consoleCommand('tp PassiveOp 6.5 4 0.5\nmorecore test-chicken wander tether')
    await until(() => admin.x === 6.5 && watchers.every(c => count(c, 'move', first.id) === 1),
      'Tether did not start with one owner-directed step', watchers)
    for (const watcher of watchers) {
      const firstStep = watcher.events.find(e => e.id === first.id && e.event === 'move')
      assert.deepEqual(firstStep.pos, [3.5, 4, 0.5])
    }
    const cut = admin.events.length
    consoleCommand('setblock 2 4 0 stone\ntp PassiveOp 256.5 4 0.5')
    await until(() => admin.x === 256.5 && admin.events.slice(cut)
      .some(e => e.event === 'remove' && e.id === first.id)
      && lines.some(line => line.includes('commands.setblock.success 2 4 0')),
    'Could not leave a blocked home while the owner went out of range', watchers)
    await waitGameTicks(25)
    assert.ok(near.every(c => count(c, 'move', first.id) === 1), 'Tether returned to an obstructed home')
    if (tetherReacquire) {
      // Keep home physically blocked until the same owner is observed back
      // in range. The first new step must be east toward the owner, not west.
      const ownerReturn = admin.events.length
      consoleCommand('tp PassiveOp 6.5 4 0.5')
      await until(() => admin.x === 6.5 && ready(admin) && admin.events.slice(ownerReturn)
        .some(e => e.event === 'chicken' && e.id === first.id), 'Owner did not reacquire the tethered mob', [admin])
      await until(() => near.every(c => count(c, 'move', first.id) === 2),
        'A valid owner did not supersede the pending return', near)
      consoleCommand('setblock 2 4 0 air')
      await waitGameTicks(45)
      for (const watcher of near) {
        const moves = watcher.events.filter(e => e.id === first.id && e.event === 'move')
        assert.deepEqual(moves.map(move => move.pos), [[3.5, 4, 0.5], [4.5, 4, 0.5]])
        assert.equal(count(watcher, 'remove', first.id), 0)
      }
      consoleCommand('morecore test-chicken wander off')
      expectedPose = { ...first, pos: [4.5, 4, 0.5], yaw: -64, head: -64 }
      console.log('PASS passive tether reacquisition: new owner tracking superseded pending return and clearing home did not revive it.')
    } else {
      consoleCommand('setblock 2 4 0 air')
      await until(() => near.every(c => count(c, 'move', first.id) === 2),
        'Tether did not use the safe route home after its owner became unavailable', near)
      await waitGameTicks(45)
      for (const watcher of near) {
        const moves = watcher.events.filter(e => e.id === first.id && e.event === 'move')
        assert.deepEqual(moves.map(move => move.pos), [[3.5, 4, 0.5], [2.5, 4, 0.5]])
        assert.equal(count(watcher, 'remove', first.id), 0)
      }
      consoleCommand('morecore test-chicken wander off\ntp PassiveOp 0.5 4 0.5')
      await until(() => admin.x === 0.5 && ready(admin), 'Owner did not return after tether test', [admin])
      expectedPose = { ...first, pos: [2.5, 4, 0.5], yaw: 64, head: 64 }
      console.log('PASS passive tether: prior follow armed return, blocked home was refused, then the fixture returned once and stopped.')
    }
  }
  if (stepping) {
    const watchers = [admin, ...near]
    const blocked = 'Spawn needs a safe floor and two clear blocks.'
    function blockedCount () { return lines.filter(line => line.includes(blocked)).length }
    consoleCommand('setblock 3 4 0 stone\nmorecore test-chicken step east')
    await until(() => blockedCount() === 1, 'A solid obstacle did not prevent the chicken step', watchers)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 0))
    consoleCommand('setblock 3 4 0 air\nsetblock 3 3 0 air\nmorecore test-chicken step east')
    await until(() => blockedCount() === 2 && lines.some(line => line.includes('commands.setblock.success 3 3 0')),
      'Removal of the destination floor did not prevent the chicken step', watchers)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 0))
    consoleCommand('setblock 3 3 0 dirt\nmorecore test-chicken step east\nmorecore test-chicken step west')
    await until(() => lines.filter(line => line.includes('commands.setblock.success 3 3 0')).length === 2
      && lines.some(line => line.includes("Wait for the passive chicken's step cooldown.")),
    'Floor restoration or consecutive-step cooldown was not confirmed', watchers)
    await until(() => watchers.every(c => count(c, 'move', first.id) === 1 && count(c, 'head', first.id) === 1),
      'Not all tracked versions received exactly one step and head rotation', watchers)
    for (const viewer of watchers) {
      const moved = viewer.events.findIndex(e => e.event === 'move' && e.id === first.id)
      const head = viewer.events.findIndex(e => e.event === 'head' && e.id === first.id)
      assert.ok(moved > 0 && head > moved, `${viewer.version}: angle arrived before the position`)
      assert.deepEqual(viewer.events[moved], { event: 'move', id: first.id, pos: [3.5, 4, 0.5],
        yaw: viewer.version === '1.16.5' ? -64 : -90, pitch: 0, ground: true })
      assert.equal(viewer.events[head].yaw, -64)
    }
    assert.equal(count(far, 'move', first.id), 0)
    assert.equal(count(far, 'head', first.id), 0)
    expectedPose = { ...first, pos: [3.5, 4, 0.5], yaw: -64, head: -64 }
  }
  if (wandering) {
    const watchers = [admin, ...near]
    await sleep(1150)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 0),
      'A chicken moved without explicit wander enable')
    // First choice East is a wall; the next scheduled choice South is clear.
    const mode = climbing ? 'climb' : avoiding ? 'avoid' : 'on'
    const next = climbing ? [3.5, 5, 0.5] : avoiding ? [1.5, 4, 0.5] : [2.5, 4, 1.5]
    const yaw = climbing ? -64 : avoiding ? 64 : 0
    const southWall = avoiding ? 'setblock 2 4 1 stone\n' : ''
    consoleCommand(`setblock 3 4 0 stone\n${southWall}morecore test-chicken wander ${mode}`)
    await until(() => lines.some(line => line.includes('commands.setblock.success 3 4 0'))
      && lines.some(line => line.includes(`Passive chicken wandering: ${mode}.`)), 'Could not start blocked-path scenario', watchers)
    await until(() => watchers.every(c => count(c, 'move', first.id) === 1 && count(c, 'head', first.id) === 1),
      'A scheduled unobstructed wander step did not appear on all versions', watchers)
    if (descending) {
      await until(() => watchers.every(c => count(c, 'move', first.id) === 2 && count(c, 'head', first.id) === 2),
        'A scheduled descent did not appear on all versions', watchers)
      for (const viewer of watchers) {
        const moves = viewer.events.filter(e => e.id === first.id && e.event === 'move')
        assert.deepEqual(moves[1], { event: 'move', id: first.id, pos: [3.5, 4, 1.5], yaw: 0, pitch: 0, ground: true })
      }
    }
    consoleCommand('morecore test-chicken wander off')
    await until(() => lines.some(line => line.includes('Passive chicken wandering: off.')), 'Could not disable wandering', watchers)
    for (const viewer of watchers) {
      const moved = viewer.events.findIndex(e => e.event === 'move' && e.id === first.id)
      const head = viewer.events.findIndex(e => e.event === 'head' && e.id === first.id)
      assert.ok(moved > 0 && head > moved)
      // Modern position sync carries degrees; legacy teleport and head yaw carry angle bytes.
      const moveYaw = viewer === near[0] ? yaw : climbing ? -90 : avoiding ? 90 : 0
      assert.deepEqual(viewer.events[moved], { event: 'move', id: first.id, pos: next,
        yaw: moveYaw, pitch: 0, ground: true })
      assert.equal(viewer.events[head].yaw, yaw)
    }
    await sleep(1150)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === (descending ? 2 : 1)),
      'An extra step happened after disabling wandering')
    assert.equal(count(far, 'move', first.id), 0)
    expectedPose = descending ? { ...first, pos: [3.5, 4, 1.5], yaw: 0, head: 0 }
      : { ...first, pos: next, yaw, head: yaw }
  }

  if (navigateCorner) {
    const watchers = [admin, ...near]
    // East and north are initially blocked. The south sidestep opens
    // reverse north toward the closer owner, but the selected detour must
    // continue east twice rather than return to its starting cell.
    consoleCommand('setblock 3 4 0 stone\nsetblock 2 4 -1 stone\ntp PassiveOp 5.1 4 -2')
    await until(() => admin.x === 5.1 && ready(admin)
      && lines.some(line => line.includes('commands.setblock.success 3 4 0'))
      && lines.some(line => line.includes('commands.setblock.success 2 4 -1')),
    'Could not prepare the exact corner layout', watchers)
    consoleCommand('morecore test-chicken wander navigate')
    const route = [[2.5, 4, 1.5], [3.5, 4, 1.5], [4.5, 4, 1.5]]
    if (invalidateCorner) {
      // Trigger from the owner's actual lateral movement packet, not a sleep.
      await until(() => count(admin, 'move', first.id) >= 1, 'No lateral step to invalidate', watchers)
      consoleCommand('setblock 3 4 1 stone')
      await until(() => lines.some(line => line.includes('commands.setblock.success 3 4 1')),
        'Could not block the promised continuation', watchers)
      route.splice(1, 2, first.pos)
    }
    await until(() => watchers.every(c => count(c, 'move', first.id) >= route.length),
      'Not all versions observed the expected detour steps', watchers)
    consoleCommand('morecore test-chicken wander off')
    await until(() => lines.some(line => line.includes('Passive chicken wandering: off.')),
      'Could not stop the corner scenario', watchers)
    for (const watcher of watchers) {
      const moves = watcher.events.filter(e => e.id === first.id && e.event === 'move')
      assert.deepEqual(moves.map(move => move.pos), route, watcher.version)
      const duringRoute = watcher.events.slice(watcher.events.indexOf(moves[0]))
      assert.ok(duringRoute.every(e => e.id !== first.id || !['chicken', 'remove'].includes(e.event)), watcher.version)
    }
    await waitGameTicks(25)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === route.length), 'Unexpected movement after stopping')
    assert.equal(count(far, 'move', first.id), 0)
    expectedPose = { ...first, pos: route.at(-1), yaw: invalidateCorner ? -128 : -64, head: invalidateCorner ? -128 : -64 }
    console.log(invalidateCorner
      ? 'PASS passive navigation blocked corner: the same chicken returned north instead of using stale continuation on all three versions.'
      : 'PASS passive navigation corner: the same chicken moved south, east, east without reversal on all three versions.')
  }

  if (navigating && !navigateCorner) {
    const watchers = [admin, ...near]
    consoleCommand('setblock 3 4 0 stone\ntp PassiveOp 6.5 4 0.5\nmorecore test-chicken wander follow')
    await until(() => admin.x === 6.5
      && lines.some(line => line.includes('Passive chicken wandering: follow.')),
    'Could not start blocked follow control', watchers)
    await sleep(1150)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 0), 'Ordinary follow detoured without opt-in')
    if (navigateRepair) {
      // Both side entrance cells are physically blocked before enabling the goal.
      consoleCommand('setblock 2 4 1 stone\nsetblock 2 4 -1 stone')
      await until(() => lines.some(line => line.includes('commands.setblock.success 2 4 1'))
        && lines.some(line => line.includes('commands.setblock.success 2 4 -1')),
      'Could not close both detour entrances', watchers)
    }
    consoleCommand('morecore test-chicken wander navigate')
    if (navigateRepair) {
      await until(() => lines.some(line => line.includes('Passive chicken wandering: navigate.')),
        'Could not enable blocked navigation goal', watchers)
      await waitGameTicks(45)
      assert.ok(watchers.every(c => count(c, 'move', first.id) === 0), 'Navigation used the obstructed route')
      // Reopen only the south entrance while keeping the goal and original wall.
      consoleCommand('setblock 2 4 1 air')
      await until(() => lines.filter(line => line.includes('commands.setblock.success 2 4 1')).length === 2,
        'Could not reopen the south entrance', watchers)
    }
    await until(() => watchers.every(c => count(c, 'move', first.id) === 1),
      'Passive navigation did not step around the blocked cell', watchers)
    if (!navigateExit) consoleCommand('morecore test-chicken wander off')
    for (const watcher of watchers) {
      const move = watcher.events.find(e => e.id === first.id && e.event === 'move')
      assert.deepEqual(move, { event: 'move', id: first.id, pos: [2.5, 4, 1.5], yaw: 0, pitch: 0, ground: true })
    }
    assert.equal(count(far, 'move', first.id), 0)
    expectedPose = { ...first, pos: [2.5, 4, 1.5], yaw: 0, head: 0 }
    if (navigateExit) {
      // Detour was admitted at the previous tick. Leave the fixture's area
      // before its next scheduled step, with independent observers remaining.
      const ownerCut = admin.events.length
      consoleCommand('tp PassiveOp 256.5 4 0.5')
      await until(() => admin.x === 256.5 && ready(admin)
        && admin.events.slice(ownerCut).some(e => e.event === 'remove' && e.id === first.id)
        && admin.events.slice(ownerCut).some(e => e.event === 'forget' && e.x === 0 && e.z === 0),
      'Owner did not exit the fixture view', [admin])
      await waitGameTicks(45)
      assert.ok(near.every(c => count(c, 'move', first.id) === 1), 'Navigation used the stale target')
      assert.ok(near.every(c => count(c, 'remove', first.id) === 0), 'Fixture vanished instead of pausing')
      const returnCut = admin.events.length
      consoleCommand('tp PassiveOp 6.5 4 0.5')
      await until(() => admin.x === 6.5 && ready(admin) && admin.events.slice(returnCut)
        .some(e => e.event === 'chicken' && e.id === first.id), 'Owner did not reacquire the original fixture', [admin])
      await until(() => near.every(c => count(c, 'move', first.id) === 2),
        'Navigation did not resume toward the reacquired owner', near)
      consoleCommand('morecore test-chicken wander off')
      for (const watcher of near) {
        const moves = watcher.events.filter(e => e.id === first.id && e.event === 'move')
        assert.deepEqual(moves[1].pos, [3.5, 4, 1.5])
      }
      expectedPose = { ...first, pos: [3.5, 4, 1.5], yaw: -64, head: -64 }
      console.log('PASS passive navigation departure: stale target did not move the fixture; the same entity resumed after reacquisition.')
    }
    if (navigateRepair) console.log('PASS passive navigation repair: blocked goal stayed put, then rechecked changed terrain and used the newly clear route.')
    console.log('PASS passive navigate: ordinary follow stops, explicit navigation avoids the wall on all three versions.')
  }

  if (following) {
    const watchers = [admin, ...near]
    consoleCommand('morecore test-chicken wander follow')
    await until(() => lines.some(line => line.includes('Passive chicken wandering: follow.')),
      'Could not enable passive follow', watchers)
    await sleep(1150)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 0), 'Chicken entered its stopping radius')
    consoleCommand('tp PassiveOp -1.5 4 0.5')
    await until(() => admin.x === -1.5, 'Owner did not reach follow target', [admin])
    await until(() => watchers.every(c => count(c, 'move', first.id) === 2),
      'Passive follow did not cover two bounded steps', watchers)
    await sleep(1150)
    for (const watcher of watchers) {
      const moves = watcher.events.filter(e => e.id === first.id && e.event === 'move')
      const yaw = watcher === near[0] ? 64 : 90
      assert.deepEqual(moves.map(e => [e.pos, e.yaw]), [[[1.5, 4, 0.5], yaw], [[0.5, 4, 0.5], yaw]])
    }
    assert.equal(count(far, 'move', first.id), 0)
    consoleCommand('morecore test-chicken wander off')
    expectedPose = { ...first, pos: [0.5, 4, 0.5], yaw: 64, head: 64 }
    console.log('PASS passive follow: two steps toward owner, stops at two blocks on all three versions.')
  }

  if (pecking) {
    const watchers = [admin, ...near]
    await sleep(2200)
    assert.ok(watchers.every(c => count(c, 'look', first.id) === 0), 'Pecking is disabled by default')
    consoleCommand('morecore test-chicken peck on')
    await until(() => watchers.every(c => count(c, 'look', first.id) === 2),
      'Peck down and recovery did not both arrive', watchers)
    consoleCommand('morecore test-chicken peck off')
    await until(() => lines.some(line => line.includes('Passive chicken pecking: off.')),
      'Could not stop passive pecking', watchers)
    await sleep(2200)
    for (const watcher of watchers) {
      const poses = watcher.events.filter(e => e.id === first.id && e.event === 'look')
      assert.deepEqual(poses.map(e => [e.yaw, e.pitch]), [[0, 32], [0, 0]])
      assert.equal(count(watcher, 'move', first.id), 0)
    }
    assert.equal(count(far, 'look', first.id), 0)
    console.log('PASS passive peck: opt-in look and recovery without movement on all three versions.')
  }

  if (touching) {
    const watchers = [admin, ...near]
    const actor = near[0]
    async function fence (viewer) {
      const after = viewer.responses.length
      viewer.client.chat('/list')
      await until(() => viewer.responses.slice(after).some(reply => reply.includes('commands.list.players')),
        'Passive touch connection fence did not return', [viewer])
    }
    const click = (viewer, hand = 0, target = first.id, precise = false) => {
      viewer.client.write('use_entity', { target, mouse: precise ? 2 : 0, hand, sneaking: false,
        ...(precise ? { x: 0, y: 0.35, z: 0 } : {}) })
    }
    const noTurn = () => assert.ok(watchers.every(c => count(c, 'look', first.id) === 0
      && count(c, 'head', first.id) === 0), 'A rejected contact changed the pose')

    click(actor) // Default gaze doesn't point east at the small hitbox.
    await fence(actor)
    click(far) // Guessed ID is not in this client's view or within reach.
    await fence(far)
    actor.client.write('look', { yaw: -90, pitch: 32.4, onGround: true })
    click(actor, 1)
    click(actor, 0, first.id + 1000)
    await fence(actor)
    noTurn()

    consoleCommand('setblock 1 4 0 stone\nsetblock 1 5 0 stone')
    await until(() => lines.some(line => line.includes('commands.setblock.success 1 5 0')),
      'Wall for contact fixture did not appear')
    click(actor)
    await fence(actor)
    noTurn()
    const edits = lines.filter(line => line.includes('commands.setblock.success 1 5 0')).length
    consoleCommand('setblock 1 4 0 air\nsetblock 1 5 0 air')
    await until(() => lines.filter(line => line.includes('commands.setblock.success 1 5 0')).length === edits + 1,
      'Wall for accepted contact was not removed')
    click(actor, 0, first.id, true)
    click(actor)
    await until(() => watchers.every(c => count(c, 'look', first.id) === 1 && count(c, 'head', first.id) === 1),
      'A clear native contact did not turn the chicken for all versions', watchers)
    for (const viewer of watchers) {
      const look = viewer.events.findIndex(e => e.event === 'look' && e.id === first.id)
      const head = viewer.events.findIndex(e => e.event === 'head' && e.id === first.id)
      assert.ok(look > 0 && head > look)
      assert.deepEqual(viewer.events[look], { event: 'look', id: first.id, yaw: 64, pitch: 237, ground: true })
      assert.equal(viewer.events[head].yaw, 64)
      assert.equal(count(viewer, 'move', first.id), 0)
    }
    assert.equal(count(far, 'look', first.id), 0)
    expectedPose = { ...first, yaw: 64, pitch: 237, head: 64 }
  }

  if (feeding) {
    const seedName = beetFeeding ? 'beetroot_seeds' : 'wheat_seeds'
    const crop = beetFeeding ? 'beetroots' : 'wheat'
    const watchers = [admin, ...near]
    const Registry = mcData(admin.version)
    const Item = prismarineItem(admin.version)
    const blockName = ({ x, y, z }) => Registry.blocksByStateId[admin.blocks.get(`${x},${y},${z}`)]?.name
    const seedsIn = slot => {
      const item = admin.slots[slot] && Item.fromNotch(admin.slots[slot])
      return item?.name === seedName ? item.count : 0
    }
    const select = slotId => admin.client.write('held_item_slot', { slotId })
    const creativeSlot = (name, count = 1) => {
      const stack = name && new Item(Registry.itemsByName[name].id, count)
      admin.client.write('set_creative_slot', { slot: 44, item: Item.toNotch(stack) })
    }
    const aimAtChicken = () => admin.client.write('look', {
      yaw: -90, pitch: 32.4, flags: { onGround: true, hasHorizontalCollision: false }
    })
    const feed = hand => admin.client.write('use_entity', { target: first.id, mouse: 0, hand, sneaking: false })
    async function ownCommand (line, match) {
      const from = admin.responses.length
      admin.client.chat(line)
      await until(() => admin.responses.slice(from).some(p => p.includes(match)),
        `Expected fixture command reply: ${line}`, [admin])
    }
    const mode = value => ownCommand(`/gamemode ${value}`, 'commands.gamemode.success.self')
    const fence = () => ownCommand('/list', 'commands.list.players')
    let sequence = 0
    const dig = location => admin.client.write('block_dig', { status: 0, location, face: 1, sequence: ++sequence })
    const place = location => admin.client.write('block_place', {
      hand: 0, location, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++sequence
    })

    // Start with an untrusted, client-authored seed in Creative. Transitioning to
    // Survival does not attest it, and clicking must produce no feedback.
    await mode('creative')
    creativeSlot(seedName, 2)
    select(8)
    await mode('survival')
    aimAtChicken()
    feed(0)
    await fence()
    assert.ok(watchers.every(c => count(c, 'fed', first.id) === 0))

    // Naturally earned, exact one-seed harvests. Move only the other players
    // out of pickup range, keeping every observer within the chicken view.
    for (const spectator of near) consoleCommand(`tp ${spectator.username} 8.5 4 0.5`)
    await until(() => near.every(c => c.x === 8.5 && ready(c)), 'Observers still overlap the pickup plots', near)
    await mode('creative')
    const plots = [{ x: -1, z: 0 }, { x: 0, z: -1 }]
    for (const { x, z } of plots) {
      const soil = { x, y: 3, z }
      const plant = { x, y: 4, z }
      dig(soil)
      await until(() => blockName(soil) === 'air', 'Creative fixture cleared no grass', [admin])
      creativeSlot('farmland')
      place({ x, y: 2, z })
      await until(() => blockName(soil) === 'farmland', 'Creative fixture failed to place farmland', [admin])
      creativeSlot(seedName)
      place(soil)
      await until(() => blockName(plant) === crop, `Creative fixture failed to sow ${crop}`, [admin])
    }
    creativeSlot(null)
    select(0)
    await mode('survival')
    for (const { x, z } of plots) {
      const plant = { x, y: 4, z }
      dig(plant)
      await until(() => blockName(plant) === 'air', `Survival fixture failed to harvest ${crop}`, [admin])
    }
    await until(() => seedsIn(36) === 2, 'The owner did not pick up two trusted seeds', [admin])
    console.log('PASS passive feed setup: two genuine trusted seeds in the selected hotbar slot.')

    aimAtChicken()
    feed(1)
    await fence()
    assert.equal(seedsIn(36), 2)
    assert.ok(watchers.every(c => count(c, 'fed', first.id) === 0))
    feed(0)
    await until(() => seedsIn(36) === 1 && watchers.every(c => count(c, 'fed', first.id) === 1),
      'A valid owner feed did not commit one seed and emit one event to all clients', watchers)
    for (const watcher of watchers) {
      const events = watcher.events
      const look = events.findIndex(e => e.id === first.id && e.event === 'look')
      const head = events.findIndex(e => e.id === first.id && e.event === 'head')
      const fed = events.findIndex(e => e.id === first.id && e.event === 'fed')
      assert.ok(look > 0 && head > look && fed > head)
      assert.deepEqual(events[look], { event: 'look', id: first.id, yaw: 64, pitch: 237, ground: true })
      assert.equal(events[head].yaw, 64)
    }
    expectedPose = { ...first, yaw: 64, pitch: 237, head: 64 }
    // Wait beyond the contact cooldown to prove the lifetime feed cap, not
    // just rejection in the same tick.
    await sleep(600)
    feed(0)
    await fence()
    assert.equal(seedsIn(36), 1)
    assert.ok(watchers.every(c => count(c, 'fed', first.id) === 1 && count(c, 'look', first.id) === 1 && count(c, 'move', first.id) === 0))
    assert.equal(count(far, 'fed', first.id), 0)
    assert.equal(count(far, 'look', first.id), 0)
  }

  if (glowing) {
    const watchers = [admin, ...near]
    assert.ok(watchers.every(c => count(c, 'flags', first.id) === 0))
    consoleCommand('morecore test-chicken glow on')
    await until(() => watchers.every(c => count(c, 'flags', first.id) === 1), 'Glow was not sent', watchers)
    consoleCommand('morecore test-chicken glow on')
    await sleep(250)
    for (const watcher of watchers) {
      assert.deepEqual(watcher.events.filter(e => e.id === first.id && e.event === 'flags').map(e => e.value), [64])
    }
  }

  const legacy = near[0]
  // Earlier setup can cause a legitimate remove/retrack. Assert only the packets
  // caused by this trip, not the first matching ID over the entire connection.
  const exitCut = legacy.events.length
  consoleCommand('tp PassiveNear0 256.5 4 0.5')
  await until(() => {
    const leaving = legacy.events.slice(exitCut)
    return legacy.x === 256.5 && ready(legacy)
      && leaving.some(e => e.event === 'remove' && e.id === first.id)
      && leaving.some(e => e.event === 'forget' && e.x === 0 && e.z === 0)
  }, 'Legacy viewer did not leave its original terrain and load the destination', [legacy])
  const legacyReply = legacy.responses.length
  legacy.client.chat('/list')
  await until(() => legacy.responses.slice(legacyReply).some(reply => reply.includes('commands.list.players')),
    'The distant legacy viewer did not cross the teleport confirmation fence', [legacy])
  const returnCut = legacy.events.length
  consoleCommand('tp PassiveNear0 0.5 4 0.5')
  await until(() => legacy.events.slice(returnCut).some(e => e.event === 'chicken' && e.id === first.id),
    'Legacy viewer got no spawn on re-entry', [legacy])
  const returned = legacy.events.slice(returnCut)
  const resentAt = returned.findIndex(e => e.event === 'chunk' && e.x === 0 && e.z === 0)
  const spawnAt = returned.findIndex(e => e.event === 'chicken' && e.id === first.id)
  assert.ok(resentAt !== -1 && resentAt < spawnAt, 'Legacy chicken returned before its terrain')
  assert.equal(legacy.events.slice(exitCut).filter(e => e.event === 'remove' && e.id === first.id).length, 1)
  assert.deepEqual(returned[spawnAt], expectedPose)

  const cross = near[1]
  const cut = cross.events.length
  let netherPositionReceived = false
  // openClient registers its position handler first and sends ConfirmTeleport.
  cross.client.once('position', () => { netherPositionReceived = true })
  consoleCommand('morecore dimension nether PassiveNear1')
  await until(() => cross.events.slice(cut).some(e => e.event === 'respawn'), 'Nether transition did not arrive', [cross])
  const respawnAt = cross.events.findIndex((e, i) => i >= cut && e.event === 'respawn')
  assert.ok(cross.events.slice(cut, respawnAt).some(e => e.event === 'remove' && e.id === first.id),
    'Source chicken was not removed before the dimension respawn packet')
  await until(() => netherPositionReceived && cross.events.slice(respawnAt + 1).some(e => e.event === 'chunk'),
    'Nether position and terrain did not arrive', [cross])
  assert.equal(cross.events.slice(cut).filter(e => e.event === 'chicken' && e.id === first.id).length, 0)
  // Seeing a chunk does not prove that the queued confirmation has been processed.
  // A response to an ordered command on the same connection is a server-side fence.
  const replyCut = cross.responses.length
  cross.client.chat('/list')
  await until(() => cross.responses.slice(replyCut).some(reply => reply.includes('commands.list.players')),
    'The Nether viewer did not cross the teleport confirmation fence', [cross])
  consoleCommand('morecore dimension overworld PassiveNear1')
  await until(() => cross.events.slice(cut).some(e => e.event === 'chicken' && e.id === first.id),
    'Returning Overworld viewer got no chicken', [cross])
  assert.equal(cross.events.slice(cut).filter(e => e.event === 'remove' && e.id === first.id).length, 1)

  const old = near[2]
  old.client.end('reconnect fixture')
  await until(() => old.ended && lines.some(line => line.includes('PassiveNear2 left the game')),
    'Old connection was not removed')
  const fresh = enter('1.21.11', 'PassiveNear2')
  await until(() => count(fresh, 'chicken', first.id) === 1, 'Reconnected player did not get the same entity', [fresh])
  checkSpawnInChunk(fresh, first.id)
  assert.deepEqual(fresh.events.find(e => e.event === 'chicken'), expectedPose)

  const active = [admin, legacy, cross, fresh]
  if (glowing) {
    const retained = [legacy, cross, fresh]
    await until(() => retained.every(watcher => {
      const spawnAt = watcher.events.findLastIndex(e => e.id === first.id && e.event === 'chicken')
      return spawnAt >= 0 && watcher.events.slice(spawnAt + 1)
        .some(e => e.id === first.id && e.event === 'flags' && e.value === 64)
    }), 'Glowing state did not follow the re-tracked spawn', retained)
    consoleCommand('morecore test-chicken glow off')
    await until(() => active.every(c => c.events.findLast(e => e.id === first.id && e.event === 'flags')?.value === 0),
      'Glow was not cleared', active)
    assert.equal(count(far, 'flags', first.id), 0)
    console.log('PASS passive glow: three versions latch, re-track and clear the opt-in flag.')
  }
  const removals = active.map(c => count(c, 'remove', first.id))
  consoleCommand('morecore test-chicken remove')
  await until(() => active.every((c, i) => count(c, 'remove', first.id) === removals[i] + 1),
    'Explicit despawn did not remove the entity for every tracked viewer', active)
  assert.equal(count(far, 'remove', first.id), 0)
  await sleep(250)
  assert.ok(active.every((c, i) => count(c, 'remove', first.id) === removals[i] + 1))
  assert.equal(count(fresh, 'chicken', first.id), 1)

  if (sparring) {
    consoleCommand('gamemode survival PassiveOp')
    admin.client.chat('/morecore test-chicken spawn')
    const spawned = c => c.events.find(e => e.event === 'chicken' && e.id !== first.id)
    await until(() => active.every(spawned), 'Spar fixture did not spawn', active)
    const second = spawned(admin).id
    const hit = (watcher, target = second) => {
      watcher.client.write('look', { yaw: -90, pitch: 32.4, flags: { onGround: true, hasHorizontalCollision: false } })
      watcher.client.write('use_entity', { target, mouse: 1, sneaking: false })
    }
    const fence = async () => {
      const prior = admin.responses.length
      admin.client.chat('/list')
      await until(() => admin.responses.slice(prior).some(reply => reply.includes('commands.list.players')),
        'Spar command fence did not return', [admin])
    }
    hit(admin)
    await fence()
    assert.ok(active.every(c => count(c, 'hurt', second) === 0))
    const mode = fleeing ? 'flee' : 'on'
    consoleCommand(`morecore test-chicken spar ${mode}`)
    await until(() => lines.some(line => line.includes(`Passive chicken sparring: ${mode}.`)),
      'Could not enable sparring', active)
    hit(legacy)
    await sleep(150)
    assert.ok(active.every(c => count(c, 'hurt', second) === 0), 'A non-owner hurt the fixture')
    if (fleeing) {
      hit(admin)
      await until(() => active.every(c => count(c, 'move', second) === 1), 'Spar fixture did not flee', active)
      await sleep(650)
      for (const watcher of active) {
        const events = watcher.events.filter(e => e.id === second && ['hurt', 'move'].includes(e.event))
        assert.deepEqual(events, [
          { event: 'hurt', id: second },
          { event: 'move', id: second, pos: [3.5, 4, 0.5], yaw: watcher === legacy ? -64 : -90, pitch: 0, ground: true }
        ])
      }
      assert.equal(count(far, 'move', second), 0)
      console.log('PASS passive flee: accepted hit precedes exactly one away step on all three versions.')
    } else for (let i = 1; i <= 4; i++) {
      hit(admin)
      await until(() => active.every(c => count(c, 'hurt', second) === i), 'Expected one new hurt reaction', active)
      if (i < 4) {
        hit(admin)
        await fence()
        assert.ok(active.every(c => count(c, 'hurt', second) === i && count(c, 'remove', second) === 0))
        await sleep(550)
      }
    }
    if (!fleeing) {
      await until(() => active.every(c => count(c, 'remove', second) === 1), 'Spar fixture did not retire', active)
      console.log('PASS passive spar: owner-only bounded hits and one retire on all three versions.')
    }
    if (staleAttack) {
      // The exact slot is reused, at the same spot, by the same live operator.
      // Only the never-recycled wire identity distinguishes the two packets.
      admin.client.chat('/morecore test-chicken spawn')
      const next = c => c.events.find(e => e.event === 'chicken' && e.id !== first.id && e.id !== second)
      await until(() => active.every(next), 'Spar slot was not reused after retirement', active)
      const replacement = next(admin)
      assert.deepEqual(replacement.pos, spawned(admin).pos)
      const starts = lines.filter(line => line.includes('Passive chicken sparring: on.')).length
      consoleCommand('morecore test-chicken spar on')
      await until(() => lines.filter(line => line.includes('Passive chicken sparring: on.')).length > starts,
        'Replacement sparring was not enabled', active)
      hit(admin, second)
      admin.client.write('use_entity', { target: second, mouse: 0, hand: 0, sneaking: false })
      await fence()
      for (const watcher of active) {
        assert.equal(count(watcher, 'hurt', second), 4, 'Retired fixture accepted another hit')
        assert.equal(count(watcher, 'remove', second), 1, 'Retired fixture was removed again')
        assert.equal(count(watcher, 'hurt', replacement.id), 0, 'Stale ID hurt the replacement')
        assert.equal(count(watcher, 'look', replacement.id), 0, 'Stale ID turned the replacement')
      }
      hit(admin, replacement.id)
      await until(() => active.every(watcher => count(watcher, 'hurt', replacement.id) === 1),
        'Current ID did not work under the same authorization', active)
      console.log('PASS passive stale input: a retired ID could not target the same-slot replacement; the current ID worked.')
    }
    assert.equal(count(far, 'hurt', second), 0)
  }

  if (lureOwnership || process.env.MC_PASSIVE_OWNER_DISCONNECT === '1') {
    admin.client.chat(spawnCommand)
    const viewers = [legacy, cross, fresh]
    const spawned = c => c.events.find(e => e.event === 'chicken' && e.id !== first.id)
    await until(() => viewers.every(spawned), 'Second fixture was not visible', viewers)
    const second = spawned(legacy).id
    assert.ok(viewers.every(c => spawned(c).id === second))
    if (lureOwnership) {
      consoleCommand('tp PassiveOp 13.5 4 0.5\nmorecore test-chicken wander lure')
      await until(() => viewers.every(c => count(c, 'move', second) === 1),
        'Second cow did not have an active lure goal before logout', viewers)
    }
    admin.client.end('owner disconnect fixture')
    await until(() => lines.some(line => line.includes('PassiveOp left the game'))
      && viewers.every(c => count(c, 'remove', second) === 1),
      'Fixture survived its owner connection', viewers)
    const replacement = enter('1.21.11', 'PassiveOp')
    await until(() => ready(replacement), 'Replacement owner did not receive terrain', [replacement])
    replacement.client.chat(spawnCommand)
    const third = c => c.events.find(e => e.event === 'chicken' && e.id !== first.id && e.id !== second)
    await until(() => viewers.every(third), 'New owner could not use the cleared fixture slot', viewers)
    const thirdId = third(legacy).id
    assert.ok(viewers.every(c => third(c).id === thirdId && count(c, 'chicken', thirdId) === 1))
    assert.equal(count(replacement, 'chicken', second), 0)
    assert.ok(viewers.every(c => count(c, 'remove', second) === 1))
    console.log('PASS passive owner disconnect: every version sees one removal and the slot can be reused.')
    if (lureOwnership) console.log('PASS passive cow lure disconnect: active goal retired with its original connection; relog did not inherit it.')
  }

  proc.stdin.end('stop\n')
  assert.deepEqual(await exit, { code: 0, signal: null })
  console.log('PASS passive chicken: native spawn after chunk (three versions), isolation, cap, matched removal/re-entry/dimension/reconnect, explicit despawn.')
  if (stepping) console.log('PASS passive step: obstacle and missing floor reject; one valid step and east-facing angle observed across all three versions; re-entry keeps the new pose.')
  if (avoiding) console.log('PASS passive avoidance: east and south blocked, west selected in all three versions.')
  if (cow && !luring) console.log('PASS passive cow: versioned living spawn, shared bounded wandering and clean despawn on all three versions.')
  if (descending) console.log('PASS passive descent: all three versions return to the original ground layer.')
  else if (climbing) console.log('PASS passive climb: one-block elevated landing and re-entry pose on three versions.')
  if (wandering && !avoiding && !climbing) console.log('PASS passive wander: starts disabled, skips blocked east, moves south with wire updates across three versions, stops when disabled, persists pose only in the current session.')
  if (beetFeeding) console.log('PASS passive beet feed: one naturally harvested beetroot seed spent; all tracked clients saw one feed and no movement.')
  else if (feeding) console.log('PASS passive feed: one server-attested owner wheat seed spent, one gaze and animal feedback for each tracked client, no movement or repeat/offhand/far effects.')
  if (touching) {
    assert.equal(count(admin, 'look', first.id), 1)
    assert.equal(count(admin, 'head', first.id), 1)
    console.log('PASS passive contact: wrong gaze, wall, offhand and distant/spurious IDs do nothing; one clear main-hand contact rotates yaw and pitch for all three client versions, no movement.')
  }
} finally {
  for (const viewer of clients) if (!viewer.ended) viewer.client.end('fixture finished')
  if (proc && proc.exitCode === null && proc.signalCode === null) {
    proc.kill()
    const timer = setTimeout(() => proc.kill('SIGKILL'), 10_000)
    try { await exit } finally { clearTimeout(timer) }
  }
  await rm(root, { force: true, recursive: true })
}
