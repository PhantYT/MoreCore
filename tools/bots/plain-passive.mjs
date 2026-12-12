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
import { openClient, versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-passive-'))
const binary = process.env.MC_PASSIVE_BINARY
  ? resolve(process.env.MC_PASSIVE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const stepping = process.env.MC_PASSIVE_STEP === '1'
const wandering = process.env.MC_PASSIVE_WANDER === '1'
const touching = process.env.MC_PASSIVE_TOUCH === '1'
assert.ok(Number(stepping) + Number(wandering) + Number(touching) <= 1, 'Run passive features separately')
const clients = []
const lines = []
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
  const type = mcData(version).entitiesByName.chicken.id
  viewer.events = []
  viewer.responses = []
  viewer.client.on('packet', (packet, meta) => {
    if (meta.name === kind && packet.type === type) {
      viewer.events.push({ event: 'chicken', id: packet.entityId, uuid: packet.objectUUID ?? packet.entityUUID,
        pos: [packet.x, packet.y, packet.z], yaw: packet.yaw, head: packet.headPitch })
    } else if (['entity_teleport', 'sync_entity_position'].includes(meta.name)) {
      viewer.events.push({ event: 'move', id: packet.entityId, pos: [packet.x, packet.y, packet.z],
        yaw: packet.yaw, pitch: packet.pitch, ground: packet.onGround })
    } else if (meta.name === 'entity_look') {
      viewer.events.push({ event: 'look', id: packet.entityId, yaw: packet.yaw,
        pitch: packet.pitch, ground: packet.onGround })
    } else if (meta.name === 'entity_head_rotation') {
      viewer.events.push({ event: 'head', id: packet.entityId, yaw: packet.headYaw })
    } else if (meta.name === 'entity_destroy') {
      for (const id of packet.entityIds) viewer.events.push({ event: 'remove', id })
    } else if (meta.name === 'map_chunk') {
      viewer.events.push({ event: 'chunk', x: packet.x, z: packet.z })
    } else if (meta.name === 'respawn') {
      viewer.events.push({ event: 'respawn' })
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
  await writeFile(join(root, 'morecore.toml'), `[world]\nmultiworld = true\n${floor}[threading]\ntick-threads = 2\n`)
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

  near[0].client.chat('/morecore test-chicken spawn')
  await until(() => near[0].responses.some(p => p.includes('command.unknown.command')),
    'Guest did not get permission refusal', [near[0]])
  assert.ok(clients.every(c => count(c, 'chicken') === 0))

  consoleCommand('tp PassiveFar 256.5 4 0.5')
  await until(() => far.x === 256.5 && ready(far), 'Distant player did not teleport', [far])
  admin.client.chat('/morecore test-chicken spawn')
  await until(() => [admin, ...near].every(c => count(c, 'chicken') === 1), 'Versioned chicken packets were not received', [admin, ...near])
  const first = admin.events.find(e => e.event === 'chicken')
  assert.deepEqual(first.pos, [2.5, 4, 0.5])
  for (const viewer of [admin, ...near]) {
    assert.deepEqual(viewer.events.find(e => e.event === 'chicken'), first)
    checkSpawnInChunk(viewer, first.id)
  }
  assert.equal(count(far, 'chicken'), 0)

  admin.client.chat('/morecore test-chicken spawn')
  await until(() => admin.responses.some(p => p.includes('One passive chicken already exists.')),
    'Repeated spawn did not honor the cap', [admin])
  assert.equal(count(admin, 'chicken'), 1)

  let expectedPose = first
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
    consoleCommand('setblock 3 4 0 stone\nmorecore test-chicken wander on')
    await until(() => lines.some(line => line.includes('commands.setblock.success 3 4 0'))
      && lines.some(line => line.includes('Passive chicken wandering: on.')), 'Could not start blocked-path scenario', watchers)
    await until(() => watchers.every(c => count(c, 'move', first.id) === 1 && count(c, 'head', first.id) === 1),
      'A scheduled unobstructed wander step did not appear on all versions', watchers)
    consoleCommand('morecore test-chicken wander off')
    await until(() => lines.some(line => line.includes('Passive chicken wandering: off.')), 'Could not disable wandering', watchers)
    for (const viewer of watchers) {
      const moved = viewer.events.findIndex(e => e.event === 'move' && e.id === first.id)
      const head = viewer.events.findIndex(e => e.event === 'head' && e.id === first.id)
      assert.ok(moved > 0 && head > moved)
      assert.deepEqual(viewer.events[moved], { event: 'move', id: first.id, pos: [2.5, 4, 1.5],
        yaw: 0, pitch: 0, ground: true })
      assert.equal(viewer.events[head].yaw, 0)
    }
    await sleep(1150)
    assert.ok(watchers.every(c => count(c, 'move', first.id) === 1),
      'An extra step happened after disabling wandering')
    assert.equal(count(far, 'move', first.id), 0)
    expectedPose = { ...first, pos: [2.5, 4, 1.5], yaw: 0, head: 0 }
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
      assert.deepEqual(viewer.events[look], { event: 'look', id: first.id, yaw: 64, pitch: 0, ground: true })
      assert.equal(viewer.events[head].yaw, 64)
      assert.equal(count(viewer, 'move', first.id), 0)
    }
    assert.equal(count(far, 'look', first.id), 0)
    expectedPose = { ...first, yaw: 64, head: 64 }
  }

  const legacy = near[0]
  consoleCommand('tp PassiveNear0 256.5 4 0.5')
  await until(() => count(legacy, 'remove', first.id) === 1, 'Legacy viewer got no removal on exit', [legacy])
  const exitAt = legacy.events.findIndex(e => e.event === 'remove' && e.id === first.id)
  consoleCommand('tp PassiveNear0 0.5 4 0.5')
  await until(() => count(legacy, 'chicken', first.id) === 2, 'Legacy viewer got no spawn on re-entry', [legacy])
  const returned = legacy.events.slice(exitAt + 1)
  assert.ok(returned.findIndex(e => e.event === 'chunk' && e.x === 0 && e.z === 0)
    < returned.findIndex(e => e.event === 'chicken' && e.id === first.id))
  assert.ok(returned.some(e => e.event === 'chunk' && e.x === 0 && e.z === 0))
  assert.equal(count(legacy, 'remove', first.id), 1)
  assert.deepEqual(returned.find(e => e.event === 'chicken' && e.id === first.id), expectedPose)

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
  assert.equal(count(cross, 'chicken', first.id), 1)
  // Seeing a chunk does not prove that the queued confirmation has been processed.
  // A response to an ordered command on the same connection is a server-side fence.
  const replyCut = cross.responses.length
  cross.client.chat('/list')
  await until(() => cross.responses.slice(replyCut).some(reply => reply.includes('commands.list.players')),
    'The Nether viewer did not cross the teleport confirmation fence', [cross])
  consoleCommand('morecore dimension overworld PassiveNear1')
  await until(() => count(cross, 'chicken', first.id) === 2, 'Returning Overworld viewer got no chicken', [cross])
  assert.equal(count(cross, 'remove', first.id), 1)

  const old = near[2]
  old.client.end('reconnect fixture')
  await until(() => old.ended && lines.some(line => line.includes('PassiveNear2 left the game')),
    'Old connection was not removed')
  const fresh = enter('1.21.11', 'PassiveNear2')
  await until(() => count(fresh, 'chicken', first.id) === 1, 'Reconnected player did not get the same entity', [fresh])
  checkSpawnInChunk(fresh, first.id)
  assert.deepEqual(fresh.events.find(e => e.event === 'chicken'), expectedPose)

  const active = [admin, legacy, cross, fresh]
  const removals = active.map(c => count(c, 'remove', first.id))
  consoleCommand('morecore test-chicken remove')
  await until(() => active.every((c, i) => count(c, 'remove', first.id) === removals[i] + 1),
    'Explicit despawn did not remove the entity for every tracked viewer', active)
  assert.equal(count(far, 'remove', first.id), 0)
  await sleep(250)
  assert.ok(active.every((c, i) => count(c, 'remove', first.id) === removals[i] + 1))
  assert.equal(count(fresh, 'chicken', first.id), 1)

  proc.stdin.end('stop\n')
  assert.deepEqual(await exit, { code: 0, signal: null })
  console.log('PASS passive chicken: native spawn after chunk (three versions), isolation, cap, matched removal/re-entry/dimension/reconnect, explicit despawn.')
  if (stepping) console.log('PASS passive step: obstacle and missing floor reject; one valid step and east-facing angle observed across all three versions; re-entry keeps the new pose.')
  if (wandering) console.log('PASS passive wander: starts disabled, skips blocked east, moves south with wire updates across three versions, stops when disabled, persists pose only in the current session.')
  if (touching) {
    assert.equal(count(admin, 'look', first.id), 1)
    assert.equal(count(admin, 'head', first.id), 1)
    console.log('PASS passive contact: wrong gaze, wall, offhand and distant/spurious IDs do nothing; one clear main-hand contact rotates all three client versions, no movement.')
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
