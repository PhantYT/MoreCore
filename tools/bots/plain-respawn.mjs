// Exercise opt-in same-world respawn with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_RESPAWN_BINARY=/path/to/morecore node tools/bots/plain-respawn.mjs
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { gunzipSync } from 'node:zlib'
import mineflayer from 'mineflayer'
import nbt from 'prismarine-nbt'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-respawn-'))
const binary = process.env.MC_PLAIN_RESPAWN_BINARY
  ? resolve(process.env.MC_PLAIN_RESPAWN_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const crossDimensionDeath = process.env.MC_PLAIN_RESPAWN_CROSS_DIMENSION === '1'
const commandKill = process.env.MC_PLAIN_RESPAWN_KILL === '1'
const testDeathWorkbench = process.env.MC_PLAIN_RESPAWN_WORKBENCH === '1'
const commandWeather = process.env.MC_PLAIN_RESPAWN_WEATHER === '1'
const commandSpawn = process.env.MC_PLAIN_RESPAWN_SPAWN === '1'
const persistentSpawn = process.env.MC_PLAIN_RESPAWN_PERSISTENT_SPAWN === '1'
const testMagmaSpawnFloor = process.env.MC_PLAIN_RESPAWN_MAGMA_FLOOR === '1'
const testMissingSpawnFloor = process.env.MC_PLAIN_RESPAWN_MISSING_FLOOR === '1'
const testObstructedSpawn = process.env.MC_PLAIN_RESPAWN_OBSTRUCTED_SPAWN === '1'
const commandPersonalPitch = process.env.MC_PLAIN_RESPAWN_PERSONAL_PITCH === '1'
const commandPersonal = commandPersonalPitch || process.env.MC_PLAIN_RESPAWN_PERSONAL === '1'
const commandImplicitSpawn = process.env.MC_PLAIN_RESPAWN_IMPLICIT_SPAWN === '1'
const commandSpawnYaw = process.env.MC_PLAIN_RESPAWN_SPAWN_YAW === '1'
const commandSpawnPitch = process.env.MC_PLAIN_RESPAWN_SPAWN_PITCH === '1'
assert.ok(!(commandSpawnYaw && commandSpawnPitch), 'choose a single world rotation fixture')
const wet = (thunder) => [['start_raining', 0], ['rain_level_change', 1], ['thunder_level_change', thunder]]
const clearSky = [['stop_raining', 0], ['rain_level_change', 0], ['thunder_level_change', 0]]
const weatherReasons = new Set([...wet(1), ...clearSky].map(([reason]) => reason))
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `PlainRespawn${index}`, level: 3 }))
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

async function launch (label, experimental, { persistent = false, restart = false } = {}) {
  const cwd = join(root, label)
  if (!restart) {
    await mkdir(cwd)
    await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
    await writeFile(join(cwd, 'server.properties'), [
      'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
      'gamemode=survival', 'spawn-protection=0', ''
    ].join('\n'))
    await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
      name, uuid: uuid(name), level, bypassesPlayerLimit: false
    }))))
    await writeFile(join(cwd, 'morecore.toml'),
      '[world]\nexperimental-vitals = true\nexperimental-ground-items = true\nexperimental-ground-drops = true\n' +
      (persistent ? 'persistent = true\n' : '') +
      (experimental ? 'experimental-death = true\n' : '') +
      (crossDimensionDeath ? 'multiworld = true\n' : '') +
      (experimental && testDeathWorkbench
        ? 'experimental-plain-inventory = true\nexperimental-plain-crafting = true\nexperimental-workbench = true\nflat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:crafting_table"\n'
        : '') +
      (experimental && commandWeather ? 'experimental-weather = true\n' : ''))
  }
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
  return state?.error ?? server.error ?? (server.done ? new Error('Plain-respawn fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, spawnPoints: [], spawnAngles: [], spawnPitches: [], health: [], deaths: [], respawns: [], chunks: 0, messages: [], drops: [], removals: [], slots: Array(46).fill(null), atmospheric: [], fence: 0, sequence: 0 }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true, physicsEnabled: false, respawn: false
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${name} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked ${name}: ${JSON.stringify(reason)}`) })
  bot._client.on('spawn_position', p => {
    const { x, y, z } = p.globalPos?.location ?? p.location
    state.spawnPoints.push([x, y, z])
    state.spawnAngles.push(p.yaw ?? p.angle)
    state.spawnPitches.push(p.pitch)
  })
  bot._client.on('position', p => {
    state.positions++
    state.position = [p.x, p.y, p.z]
    state.yaw = p.yaw
    state.pitch = p.pitch
  })
  bot._client.on('spawn_entity', p => {
    if (p.type === bot.registry.entitiesByName.item.id) state.drops.push(p)
  })
  bot._client.on('entity_destroy', p => state.removals.push(...p.entityIds))
  bot._client.on('set_slot', p => {
    if (p.windowId === 0 || p.windowId === -2) state.slots[p.slot] = p.item
  })
  bot._client.on('window_items', p => {
    if (p.windowId === 0) state.slots = [...p.items]
  })
  if (testDeathWorkbench) {
    state.menus = []
    state.menuSnapshots = []
    state.menuLifecycle = []
    bot._client.on('open_window', p => state.menus.push(p))
    bot._client.on('window_items', p => {
      if (p.windowId !== 0) state.menuSnapshots.push(p)
      else state.menuLifecycle.push(['inventory', p.items[36]?.itemCount ?? 0])
    })
    bot._client.on('close_window', p => state.menuLifecycle.push(['close', p.windowId]))
  }
  bot._client.on(state.legacy ? 'combat_event' : 'death_combat_event', p => {
    if (!state.legacy || p.event === 2) {
      state.deaths.push(p)
      if (testDeathWorkbench) state.menuLifecycle.push(['death'])
    }
  })
  bot._client.on('game_state_change', ({ reason, gameMode }) => {
    if (weatherReasons.has(reason)) state.atmospheric.push([reason, gameMode])
  })
  bot._client.on('respawn', p => {
    state.respawns.push(p)
    state.atmospheric.push(['respawn'])
  })
  bot._client.on('map_chunk', () => state.chunks++)
  bot._client.on('update_health', p => state.health.push([p.health, p.food, p.foodSaturation]))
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

const same = (values, expected) => values?.length === expected.length &&
  expected.every((value, i) => Math.abs(value - values[i]) < 0.00001)

async function check (server, state, index, enabled) {
  const x = 5.5 + index * 160
  const z = 5.5
  const fixtureFloor = enabled && testDeathWorkbench ? 'crafting_table' : 'grass_block'
  const fail = () => problem(server, state)
  const wait = (ready, message) => until(ready, state.version + ': ' + message, fail)
  await wait(() => state.bot.entity && state.positions && state.health.some(p => same(p, [20, 20, 5])),
    'initial spawn and baseline vitals not observed')
  const spawn = [...state.position]
  const entityId = state.bot.entity.id
  const world = state.bot.game.dimension
  const sendFence = async () => {
    const marker = `mcrespawn_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(p => p.includes(marker)), 'server did not process follow-up command')
    await sleep(120)
  }
  const expect = async (before, expected, message) => {
    await wait(() => state.health.slice(before).some(p => same(p, expected)), message)
    const changes = state.health.slice(before)
    assert.equal(changes.length, 1, message + ': number of health updates')
    assert.ok(same(changes[0], expected), message + ': packet contents')
  }
  const command = async (text, expected) => {
    const before = state.health.length
    state.bot.chat('/morecore test-vitals ' + text)
    await expect(before, expected, text)
  }
  const respawn = () => state.bot._client.write('client_command', { actionId: 'perform_respawn' })
  const dropWhole = () => state.bot._client.write('block_dig', {
    status: 3, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: ++state.sequence
  })

  if (commandWeather && !enabled) {
    state.bot.chat('/weather rain 1')
    await wait(() => state.messages.some(p => p.includes('Experimental weather is disabled')), 'weather did not refuse default mode')
    await sendFence()
    assert.deepEqual(state.atmospheric, [])
  } else if (commandWeather) {
    await wait(() => state.atmospheric.length >= 3, 'wet-weather join snapshot missing')
    assert.deepEqual(state.atmospheric, wet(1))
  }

  if (!enabled) {
    await command('damage 20', [1, 20, 5])
    const baseline = state.health.length
    if (commandKill) {
      state.bot.chat('/kill')
      await wait(() => state.messages.some(p => p.includes('Experimental death is disabled')), 'kill did not refuse default mode')
    }
    respawn()
    await sendFence()
    assert.equal(state.deaths.length, 0, 'nonlethal control unexpectedly sent combat death')
    assert.equal(state.respawns.length, 0, 'living control unexpectedly respawned')
    assert.equal(state.health.length, baseline, 'control reset vitals without explicit opt-in')
    console.log(`PASS ${state.version}: default vitals stay nonlethal and ignore respawn requests.`)
    return
  }

  const previous = state.positions
  const anchor = [x, 4, z]
  state.bot.chat('/tp ' + anchor.join(' '))
  await wait(() => state.positions > previous && same(state.position, anchor), 'fixture teleport not observed')
  await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), 3, Math.floor(z)))?.name === fixtureFloor,
    'flat grass terrain not loaded')
  await sendFence()
  state.bot.chat('/morecore test-item stone 3')
  await wait(() => state.drops.some(p => Math.abs(p.x - (x + 2)) < 0.1 && Math.abs(p.z - z) < 0.1),
    'source stack not spawned')
  const source = state.drops.find(p => Math.abs(p.x - (x + 2)) < 0.1 && Math.abs(p.z - z) < 0.1)
  positionPacket(state, [x + 2, 4, z], true)
  const stone = state.bot.registry.itemsByName.stone.id
  const heldCount = () => state.slots[36]?.itemId === stone ? state.slots[36].itemCount : 0
  await wait(() => heldCount() === 3 && state.removals.includes(source.entityId),
    'cannot pick up server-known stack before death')
  await command('exhaust 20', [20, 20, 0])
  await command('exhaust 4', [20, 19, 0])
  let deathWindow
  let lifecycleMark
  if (testDeathWorkbench) {
    state.bot._client.write('block_place', {
      hand: 0, location: { x: Math.floor(x + 2), y: 3, z: Math.floor(z) },
      direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
    })
    await wait(() => state.menus.length === 1, 'real workbench menu did not open')
    deathWindow = state.menus[0].windowId
    const initial = () => state.menuSnapshots.find(row => row.windowId === deathWindow)
    await wait(() => initial()?.items[37]?.itemCount === 3, 'canonical stack not projected into workbench')
    if (state.legacy) state.bot._client.removeAllListeners('transaction')
    const click = { windowId: deathWindow, slot: 37, mouseButton: 0, mode: 0 }
    state.bot._client.write('window_click', state.legacy
      ? { ...click, action: 1, item: { present: false } }
      : { ...click, stateId: initial().stateId, changedSlots: [],
          cursorItem: state.version === '1.21.4' ? { itemCount: 0 } : undefined })
    await wait(() => state.menuSnapshots.slice(1).some(row =>
      row.windowId === deathWindow && !row.items[37]?.itemCount), 'genuine projected cursor did not reserve the stack')
    lifecycleMark = state.menuLifecycle.length
    await command('damage 1', [19, 19, 0])
    assert.deepEqual(state.menuLifecycle.slice(lifecycleMark), [], 'nonlethal damage closed the workbench')
  }
  if (commandKill) {
    const before = state.health.length
    state.bot.chat('/kill @a')
    await wait(() => state.messages.some(p => /no player|not found|argument.entity.notfound.player/i.test(p)), 'kill did not refuse bulk targets')
    assert.equal(state.health.length, before, 'bulk kill changed health')
    if (index === 0) state.bot.chat('/kill')
    else server.proc.stdin.write(`kill ${state.name}\n`)
    await expect(before, [0, 19, 0], 'kill did not send exactly one lethal health packet')
  } else {
    await command('damage 20', [0, 19, 0])
  }
  await wait(() => state.deaths.length === 1, 'no combat death event')
  if (commandKill) assert.match(JSON.stringify(state.deaths[0].message), /Killed by a server command/)
  assert.equal(state.deaths[0].playerId, entityId, 'death event player ID')
  assert.ok(state.deaths[0].message, 'death event has no message')

  if (testDeathWorkbench) {
    assert.deepEqual(state.menuLifecycle.slice(lifecycleMark),
      [['close', deathWindow], ['inventory', 3], ['death']],
      'death did not close the workbench and restore the canonical stack before its death packet')
    assert.equal(state.respawns.length, 0, 'workbench closed only after an unexpected respawn')
  }
  const nearbyDrops = () => state.drops.filter(p => Math.hypot(p.x - (x + 2), p.z - z) < 4).length
  const stillDead = { packets: state.positions, health: state.health.length, drops: nearbyDrops() }
  // This large but finite move would normally produce a movement correction.
  // Dead input must not route it or the ground-drop packet through gameplay.
  positionPacket(state, [x + 23, 4, z], true)
  dropWhole()
  await sleep(450)
  assert.equal(state.positions, stillDead.packets, 'gameplay movement processed while dead')
  assert.equal(nearbyDrops(), stillDead.drops, 'dead player dropped server-known items')
  assert.equal(heldCount(), 3, 'items changed while dead')
  assert.equal(state.health.length, stillDead.health, 'dead input changed vitals')
  assert.equal(state.deaths.length, 1, 'unexpected duplicate death')
  assert.equal(state.respawns.length, 0, 'unexpected automatic respawn')

  const chunks = state.chunks
  respawn()
  await wait(() => state.respawns.length === 1 && state.positions > stillDead.packets &&
    same(state.position, spawn), 'same-world respawn and spawn position not observed')
  await expect(stillDead.health, [20, 20, 5], 'respawn did not reset all vitals')
  if (commandWeather) {
    await wait(() => state.atmospheric.length >= 7, 'weather not restored after Respawn')
    assert.deepEqual(state.atmospheric.slice(3), [['respawn'], ...wet(1)])
  }
  assert.equal(state.bot.game.dimension, world, 'respawn changed dimension')
  assert.equal(state.bot.entity.id, entityId, 'respawn changed entity identity')
  // An unchanged nearby view can have no new chunk packets on some client
  // versions, so a valid post-respawn teleport/fence below also verifies play.
  await sendFence()
  const restoredPositions = state.positions
  const restoredHealth = state.health.length
  respawn()
  await sendFence()
  assert.equal(state.respawns.length, 1, 'living duplicate respawn request changed protocol state')
  assert.equal(state.positions, restoredPositions, 'duplicate respawn teleported again')
  assert.equal(state.health.length, restoredHealth, 'duplicate respawn reset health again')
  assert.equal(heldCount(), 3, 'same-world respawn did not preserve the exact stack')

  const destination = [x + 1, 4, z + 2]
  state.bot.chat('/tp ' + destination.join(' '))
  await wait(() => state.positions > restoredPositions && same(state.position, destination),
    'could not teleport once alive again')
  await wait(() => state.chunks > chunks &&
    state.bot.blockAt(new Vec3(Math.floor(destination[0]), 3, Math.floor(destination[2])))?.name === fixtureFloor,
    'no chunks available to the revived player')
  await sendFence()
  dropWhole()
  // The missing hotbar stack proves inventory lived on the server, not just
  // as a preserved client-side snapshot after a copyMetadata respawn.
  await wait(() => heldCount() === 0, 'alive player could not drop the preserved stack')
  const sky = [destination[0], 28, destination[2]]
  const priorPosition = state.positions
  state.bot.chat('/tp ' + sky.join(' '))
  await wait(() => state.positions > priorPosition && same(state.position, sky),
    'cannot start natural death fixture')
  await sendFence()
  const byFall = state.health.length
  for (const height of [28, 24, 20, 16, 12, 8, 4]) {
    positionPacket(state, [sky[0], height, sky[2]], height === 4)
    await sleep(65)
  }
  await expect(byFall, [0, 20, 5], 'natural 24-block fall should be lethal')
  await wait(() => state.deaths.length === 2, 'natural fall did not send its separate combat death')
  assert.equal(state.deaths[1].playerId, entityId, 'natural fall death event player ID')
  console.log(`PASS ${state.version}: command/fall deaths, dead input gated, same-world respawn resets vitals and preserves inventory, duplicate ignored.`)
}

async function checkWorldSpawn (server) {
  const states = profiles.map(profile => enter(server, profile))
  const wait = (ready, message) => until(ready, message, () => server.error ?? states.find(s => s.error)?.error)
  await wait(() => states.every(s => s.positions && s.chunks && s.spawnPoints.length === 1), 'World spawn fixture never joined')
  const baseline = states.map(s => s.positions)
  const feetY = states[0].spawnPoints[0][1]
  assert.ok(states.every(s => s.spawnPoints[0][1] === feetY))
  assert.ok(states.every(s => s.bot.blockAt(new Vec3(0, feetY - 1, 0))), 'Initial center is not yet loaded')
  const selected = [-2, feetY, 2]
  await wait(() => states.every(s => s.bot.blockAt(new Vec3(selected[0], feetY - 1, selected[2]))?.name === 'grass_block'),
    'Destination floor was not resident')
  async function consoleReply (line, marker) {
    // All patterns here are distinct. One busy runner may append more than
    // the rolling log length, so observe text rather than slicing by index.
    const count = () => server.lines.filter(message => message.includes(marker)).length
    const before = count()
    server.proc.stdin.write(line + '\n')
    await wait(() => count() > before, `No result for ${line}`)
  }
  if (commandImplicitSpawn) {
    const sourcePositions = [[-1.25, feetY, 2.75], [1.75, feetY, 4.25], [3.25, feetY, 5.25]]
    const floored = sourcePositions.map(pos => pos.map(Math.floor))
    const center = ([x, y, z]) => [x + 0.5, y, z + 0.5]
    const playerReply = async (state, line, marker) => {
      const before = state.messages.length
      state.bot.chat(line)
      await wait(() => state.messages.slice(before).some(text => text.includes(marker)), `No result for ${line}`)
    }
    for (const [i, state] of states.entries()) {
      await wait(() => states.every(s => s.bot.blockAt(new Vec3(floored[i][0], feetY - 1, floored[i][2]))?.name === 'grass_block'),
        'Implicit spawn test floor not loaded')
      positionPacket(state, sourcePositions[i], true)
      await playerReply(state, '/setworldspawn', 'World spawn updated.')
      await wait(() => states.every(s => same(s.spawnPoints.at(-1), floored[i])),
        'Implicit world spawn did not use the command source’s floored position')
      assert.ok(states.every(s => s.spawnPoints.length === i + 2))
      await playerReply(state, '/spawnpoint', 'Personal spawn updated for this session.')
    }
    await playerReply(states[0], `/spawnpoint ${states[2].name}`, 'Personal spawn updated for this session.')
    // The target stays put; it must later respawn at the issuer's location.
    assert.deepEqual(states.map(s => s.positions), baseline)
    await consoleReply('setworldspawn', 'World spawn unchanged.')
    await consoleReply('spawnpoint', '/spawnpoint [')
    assert.ok(states.every(s => s.spawnPoints.length === 4))
    const wanted = [floored[0], floored[1], floored[0]].map(center)
    for (const state of states) state.bot.chat('/morecore test-vitals damage 20')
    await wait(() => states.every(s => s.deaths.length === 1), 'Implicit personal spawn death fixture failed')
    for (const state of states) state.bot._client.write('client_command', { actionId: 'perform_respawn' })
    await wait(() => states.every((s, i) => s.respawns.length === 1 && same(s.position, wanted[i])),
      'Implicit personal spawn missed the command source location')
    assert.ok(states.every(s => same(s.spawnPoints.at(-1), floored[2])))
    console.log('PASS 1.16.5/1.21.4/1.21.11: implicit world and personal spawn use floored issuer position, preserve explicit guardrails and do not move current players.')
    return
  }
  await consoleReply('setworldspawn 30000000 4 0', 'outside the supported Overworld bounds')
  await consoleReply(`setworldspawn 300 ${feetY} 300`, 'already loaded terrain')
  await consoleReply(`setworldspawn 0 ${feetY + 1} 0`, 'safe floor and two clear blocks')
  assert.ok(states.every(s => s.spawnPoints.length === 1))
  await consoleReply('setworldspawn ' + selected.join(' '), 'World spawn updated')
  await wait(() => states.every(s => s.spawnPoints.length === 2), 'Spawn update was not broadcast')
  for (const [i, state] of states.entries()) {
    assert.deepEqual(state.spawnPoints.at(-1), selected)
    assert.equal(state.positions, baseline[i], 'Spawn update moved an existing client')
  }
  await consoleReply('setworldspawn ' + selected.join(' '), 'World spawn unchanged')
  assert.ok(states.every(s => s.spawnPoints.length === 2), 'Unchanged spawn was resent')
  if (commandSpawnPitch) {
    const command = 'setworldspawn ' + selected.join(' ')
    await consoleReply(command + ' 72.5', 'World spawn updated')
    await wait(() => states.every(s => s.spawnPoints.length === 3), 'Yaw prerequisite not broadcast')
    console.log('CONTROL spawn-pitch mode=volatile; position and prior yaw-only update passed.')
    await consoleReply(command + ' 72.5 -33.5', 'World spawn updated')
    await wait(() => states.every(s => s.spawnPoints.length === 4), 'Pitch-only change did not broadcast')
    for (const [i, state] of states.entries()) {
      assert.deepEqual(state.spawnPoints.at(-1), selected)
      assert.equal(state.spawnAngles.at(-1), state.legacy ? undefined : 72.5)
      assert.equal(state.spawnPitches.at(-1), state.version === '1.21.11' ? -33.5 : undefined)
      assert.equal(state.positions, baseline[i], 'Pitch-only change moved an existing client')
    }
    await consoleReply(command + ' 72.5 -33.5', 'World spawn unchanged')
    await consoleReply(command + ' 72.5', 'World spawn unchanged')
    await consoleReply(command + ' 72.5 -91', 'Expected an absolute spawn pitch')
    assert.ok(states.every(s => s.spawnPoints.length === 4))
    const late = profiles.map(profile => enter(server, { ...profile, name: `PitchProbe${profile.index}` }))
    await wait(() => late.every(s => s.positions && s.yaw === 72.5 && s.pitch === -33.5), 'New join missed world spawn pitch')
    for (const state of states) state.bot.chat('/morecore test-vitals damage 20')
    await wait(() => states.every(s => s.deaths.length === 1), 'Could not start pitch fixture death')
    for (const state of states) state.bot._client.write('client_command', { actionId: 'perform_respawn' })
    await wait(() => states.every(s => s.respawns.length === 1 && s.yaw === 72.5 && s.pitch === -33.5 &&
      s.health.at(-1)?.[0] === 20), 'World respawn did not reuse configured pitch')
    console.log('PASS 1.16.5/1.21.4/1.21.11: spawn-pitch mode=volatile; joins and respawns face the configured pitch without moving current players.')
    return
  }
  if (commandSpawnYaw) {
    const command = 'setworldspawn ' + selected.join(' ')
    await consoleReply(command + ' NaN', 'Expected an absolute spawn yaw')
    assert.ok(states.every(s => s.spawnPoints.length === 2))
    await consoleReply(command + ' 72.5', 'World spawn updated')
    await wait(() => states.every(s => s.spawnPoints.length === 3), 'Yaw-only change did not broadcast')
    for (const [i, state] of states.entries()) {
      assert.deepEqual(state.spawnPoints.at(-1), selected)
      assert.equal(state.spawnAngles.at(-1), state.legacy ? undefined : 72.5)
      assert.equal(state.positions, baseline[i], 'Yaw-only change moved an existing client')
    }
    await consoleReply(command + ' 72.5', 'World spawn unchanged')
    assert.ok(states.every(s => s.spawnPoints.length === 3))
    const late = profiles.map(profile => enter(server, { ...profile, name: `YawProbe${profile.index}` }))
    await wait(() => late.every(s => s.positions && s.yaw === 72.5), 'New join missed world spawn yaw')
    for (const state of states) state.bot.chat('/morecore test-vitals damage 20')
    await wait(() => states.every(s => s.deaths.length === 1), 'Could not start yaw fixture death')
    for (const state of states) state.bot._client.write('client_command', { actionId: 'perform_respawn' })
    await wait(() => states.every(s => s.respawns.length === 1 && s.yaw === 72.5 && s.health.at(-1)?.[0] === 20),
      'World respawn did not reuse configured yaw')
    console.log('PASS 1.16.5/1.21.4/1.21.11: world spawn yaw governs new joins and respawns without moving current players.')
    return
  }
  if (testObstructedSpawn || testMissingSpawnFloor || testMagmaSpawnFloor) {
    const [x, y, z] = selected
    const changingFloor = testMissingSpawnFloor || testMagmaSpawnFloor
    const disturbedY = y + (changingFloor ? -1 : 1)
    const disturbedBlock = testMagmaSpawnFloor ? 'magma_block' : testMissingSpawnFloor ? 'air' : 'stone'
    if (changingFloor) {
      // The exact setblock command refuses replacing grass. Use a genuine
      // Creative break and verify all observers see the missing support.
      const operator = states[0]
      operator.bot.chat('/gamemode creative')
      await wait(() => operator.bot.game.gameMode === 'creative', 'support-break fixture needs Creative')
      operator.bot._client.write('block_dig', {
        status: 0, location: { x, y: disturbedY, z }, face: 1, sequence: ++operator.sequence
      })
      await wait(() => states.every(s => s.bot.blockAt(new Vec3(x, disturbedY, z))?.name === 'air'),
        'real Creative break did not remove the spawn support')
      if (testMagmaSpawnFloor) {
        const Item = prismarineItem(operator.bot.registry)
        operator.bot._client.write('set_creative_slot', { slot: 44,
          item: Item.toNotch(new Item(operator.bot.registry.itemsByName.magma_block.id, 1)) })
        operator.bot._client.write('held_item_slot', { slotId: 8 })
        operator.bot._client.write('block_place', {
          hand: 0, location: { x, y: disturbedY - 1, z }, direction: 1,
          cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false,
          sequence: ++operator.sequence
        })
        await wait(() => states.every(s => s.bot.blockAt(new Vec3(x, disturbedY, z))?.name === 'magma_block'),
          'native floor replacement did not place magma')
      }
      operator.bot.chat('/gamemode survival')
      await wait(() => operator.bot.game.gameMode === 'survival', 'could not restore the operator to Survival')
    } else {
      await consoleReply(`setblock ${x} ${disturbedY} ${z} ${disturbedBlock}`, 'commands.setblock.success')
    }
    await consoleReply(`setblock ${x - 1} ${y} ${z} stone`, 'commands.setblock.success')
    await wait(() => states.every(s =>
      s.bot.blockAt(new Vec3(x, disturbedY, z))?.name === disturbedBlock &&
      s.bot.blockAt(new Vec3(x, y, z))?.name === 'air' &&
      s.bot.blockAt(new Vec3(x - 1, y, z))?.name === 'stone' &&
      s.bot.blockAt(new Vec3(x + 1, y - 1, z))?.name === 'grass_block'),
    'configured spawn and first neighbor did not have the required hazards')
    for (const state of states) state.bot.chat('/morecore test-vitals damage 20')
    await wait(() => states.every(s => s.deaths.length === 1), 'Could not start obstructed-spawn death')
    for (const state of states) state.bot._client.write('client_command', { actionId: 'perform_respawn' })
    const positions = states.map(s => s.positions)
    await wait(() => states.every((s, i) => s.respawns.length === 1 && s.positions > positions[i] && s.health.at(-1)?.[0] === 20),
      'No living respawn received')
    for (const state of states) {
      assert.deepEqual(state.position, [x + 1.5, y, z + 0.5],
        state.version + ': respawn ignored the first proven safe adjacent feet position')
      assert.deepEqual(state.spawnPoints.at(-1), selected, 'fallback unexpectedly changed configured spawn')
    }
    console.log(`PASS 1.16.5/1.21.4/1.21.11: ${testMagmaSpawnFloor ? 'magma-supported' : testMissingSpawnFloor ? 'unsupported' : 'obstructed'} world spawn uses first known safe adjacent landing without changing public spawn.`)
    return
  }
  const centered = [selected[0] + 0.5, selected[1], selected[2] + 0.5]
  const late = profiles.map(profile => enter(server, { ...profile, name: `SpawnProbe${profile.index}` }))
  await wait(() => late.every(s => s.spawnPoints.length && same(s.position, centered)), 'New joins missed the selected spawn')
  for (const state of late) assert.deepEqual(state.spawnPoints[0], selected)
  if (commandPersonal) {
    const points = states.map((_, i) => [i * 2 + 1, feetY, 3])
    const center = ([x, y, z]) => [x + 0.5, y, z + 0.5]
    await consoleReply(`spawnpoint @a 0 ${feetY} 0`, 'Expected one online player or @s')
    await consoleReply(`spawnpoint ${states[0].name} ${points[0].join(' ')} ~5`, 'Expected an absolute spawn yaw')
    const privateYaw = [33.5, -81, 0]
    const privatePitch = commandPersonalPitch ? [-33.25, 16.5, 0] : [0, 0, 0]
    for (const [i, state] of states.entries()) {
      await wait(() => state.bot.blockAt(new Vec3(points[i][0], feetY - 1, points[i][2]))?.name === 'grass_block',
        'Personal destination is not resident')
      const yaw = i === 2 ? '' : ` ${privateYaw[i]}`
      const command = `spawnpoint ${state.name} ${points[i].join(' ')}${yaw}`
      await consoleReply(command, 'Personal spawn updated for this session.')
      if (commandPersonalPitch && i < 2) {
        console.log(`CONTROL ${state.version}: personal-pitch scope=session; matching yaw-only setting accepted.`)
        await consoleReply(command + ` ${privatePitch[i]}`, 'Personal spawn updated for this session.')
        await consoleReply(command + ' 90.5', 'Expected an absolute spawn pitch')
      }
      assert.equal(state.positions, baseline[i], 'Personal spawn unexpectedly moved a player')
    }
    assert.ok(states.every(s => s.spawnPoints.length === 2), 'Personal spawn changed public spawn packets')
    async function dieAndRespawn (group, wanted, number, yaw, pitch) {
      for (const state of group) state.bot.chat('/morecore test-vitals damage 20')
      await wait(() => group.every(s => s.deaths.length === number), 'Could not start personal respawn')
      for (const state of group) state.bot._client.write('client_command', { actionId: 'perform_respawn' })
      await wait(() => group.every((s, i) => s.respawns.length === number && same(s.position, wanted[i]) &&
        s.yaw === yaw[i] && s.pitch === pitch[i] && s.health.at(-1)?.[0] === 20), 'Incorrect personal respawn location, rotation or vitals')
      for (const state of group) assert.deepEqual(state.spawnPoints.at(-1), selected, 'Compass spawn became personal')
      await sleep(175)
    }
    await dieAndRespawn(states, points.map(center), 1, privateYaw, privatePitch)
    const [x, y, z] = points[0]
    await consoleReply(`setblock ${x} ${y + 1} ${z} stone`, 'commands.setblock.success')
    await wait(() => states[0].bot.blockAt(new Vec3(x, y + 1, z))?.name === 'stone', 'Unsafe spawn was not prepared')
    await dieAndRespawn(states, [centered, ...points.slice(1).map(center)], 2, [0, ...privateYaw.slice(1)], [0, ...privatePitch.slice(1)])
    const previous = states[1]
    previous.bot.quit('personal spawn fixture reconnect')
    await until(() => server.lines.some(line => line.includes(`${previous.name} left the game`)), 'Original session did not leave', () => server.error)
    const replacement = enter(server, profiles[1])
    // Do not consult the intentionally closed connection in the shared wait helper.
    states[1] = replacement
    await wait(() => replacement.health.at(-1)?.[0] === 20 && same(replacement.position, centered) && replacement.chunks,
      'Replacement session did not reach world spawn')
    await dieAndRespawn([replacement], [centered], 1, [0], [0])
    console.log('PASS 1.16.5/1.21.4/1.21.11: private spawnpoint yaw, unsafe fallback and reconnect reset.')
    if (commandPersonalPitch) {
      console.log('PASS 1.16.5/1.21.4/1.21.11: personal-pitch scope=session; explicit and default angles, safe fallback and reconnect reset.')
    }
    return
  }
  for (const state of states) state.bot.chat('/morecore test-vitals damage 20')
  await wait(() => states.every(s => s.deaths.length === 1), 'Could not start same-world respawn')
  for (const state of states) state.bot._client.write('client_command', { actionId: 'perform_respawn' })
  await wait(() => states.every(s => s.respawns.length === 1 && same(s.position, centered)), 'Respawns missed the selected spawn')
  for (const state of states) assert.deepEqual(state.spawnPoints.at(-1), selected)
  console.log('PASS 1.16.5/1.21.4/1.21.11: guarded world spawn, current clients stay put, new joins and respawns match.')
}

async function checkPersistentWorldSpawn () {
  const name = 'persistent-spawn'
  const server = await launch(name, false, { persistent: true })
  const states = profiles.map(profile => enter(server, profile))
  const fail = () => problem(server, states.find(s => s.error))
  await until(() => states.every(s => s.positions && s.spawnPoints.length === 1), 'Persistent fixture did not join', fail)
  const feetY = states[0].spawnPoints[0][1]
  const wanted = [-2, feetY, 2]
  await until(() => states.every(s => s.bot.blockAt(new Vec3(wanted[0], feetY - 1, wanted[2]))?.name === 'grass_block'),
    'Persistent spawn destination was not resident', fail)
  const positions = states.map(s => s.positions)
  server.proc.stdin.write('setworldspawn ' + wanted.join(' ') + ' 72.5\n')
  await until(() => server.lines.some(line => line.includes('Changing the world spawn angle requires a volatile world.')),
    'Managed world did not explicitly refuse changing world spawn yaw', fail)
  assert.ok(states.every(s => s.spawnPoints.length === 1), 'Rejected managed yaw updated spawn packets')
  server.proc.stdin.write('setworldspawn ' + wanted.join(' ') + '\n')
  await until(() => states.every(s => s.spawnPoints.length === 2), 'Persistent spawn update was not broadcast', fail)
  assert.deepEqual(states.map(s => s.positions), positions, 'Spawn command must not teleport current players')
  for (const state of states) assert.deepEqual(state.spawnPoints.at(-1), wanted)

  server.proc.stdin.write('save-all\n')
  await until(() => server.lines.some(line => line.includes('Save checkpoint completed:')), 'Spawn checkpoint was not acknowledged', fail)
  const levelPath = join(root, name, 'morecore-world', 'level.dat')
  const persisted = nbt.simplify(nbt.parseUncompressed(gunzipSync(await readFile(levelPath))))
  assert.deepEqual(persisted.Data.spawn.pos, wanted, 'Acknowledged checkpoint contains wrong spawn')
  await stop(server, true)

  const reopened = await launch(name, false, { restart: true })
  const newcomers = profiles.map((profile, i) => enter(reopened, { ...profile, name: `SpawnRestart${i}` }))
  await until(() => newcomers.every(s => s.positions && s.chunks && s.spawnPoints.length === 1),
    'Fresh players did not join after reopening', () => problem(reopened, newcomers.find(s => s.error)))
  for (const state of newcomers) {
    assert.deepEqual(state.spawnPoints[0], wanted)
    assert.deepEqual(state.position, [wanted[0] + 0.5, wanted[1], wanted[2] + 0.5])
  }
  await stop(reopened, true)
  console.log('PASS 1.16.5/1.21.4/1.21.11: managed spawn checkpoint persisted and fresh clients reopened at the saved coordinates.')
}

async function checkCrossDimensionDeath (server, state, index, enabled) {
  const wait = (ready, message) => until(ready, state.version + ': ' + message, () => problem(server, state))
  const command = line => server.proc.stdin.write(line + '\n')
  await wait(() => state.positions && state.health.length && state.chunks, 'initial Overworld spawn did not settle')
  const normalSpawn = [...state.position]
  const target = [index * 2 + 2, normalSpawn[1], 0]
  if (enabled && index !== 1) {
    command(`spawnpoint ${state.name} ${target.join(' ')} 32.5 -15`)
    await wait(() => server.lines.some(line => line.includes('Personal spawn updated for this session.')), 'personal point was refused')
  }
  const respawn = () => state.bot._client.write('client_command', { actionId: 'perform_respawn' })
  for (const [commandName, clientName] of [['nether', 'the_nether'], ['end', 'the_end']]) {
    const before = state.respawns.length
    const positionBefore = state.positions
    command(`morecore dimension ${commandName} ${state.name}`)
    await wait(() => state.respawns.length === before + 1 && state.positions > positionBefore &&
      state.bot.game.dimension === clientName, 'did not enter ' + clientName)
    await sleep(220)
    const deaths = state.deaths.length
    const damageMark = state.health.length
    state.bot.chat('/morecore test-vitals damage 20')
    await wait(() => state.health.slice(damageMark).some(p => p[0] === (enabled ? 0 : 1)), 'test damage did not arrive')
    if (!enabled) {
      respawn()
      await sleep(250)
      assert.equal(state.deaths.length, deaths)
      assert.equal(state.respawns.length, before + 1)
      assert.equal(state.bot.game.dimension, clientName)
      // No second lethal simulation on the default-off client already at 1 HP.
      break
    }
    await wait(() => state.deaths.length === deaths + 1, 'did not die in ' + clientName)
    const expected = index === 1 ? normalSpawn : [target[0] + 0.5, target[1], target[2] + 0.5]
    const beforeRespawn = state.health.length
    respawn()
    await wait(() => state.respawns.length === before + 2 && state.bot.game.dimension === 'overworld' &&
      same(state.position, expected) && state.health.slice(beforeRespawn).some(p => same(p, [20, 20, 5])),
    'did not revive at the exact Overworld point')
    if (index !== 1) assert.deepEqual([state.yaw, state.pitch], [32.5, -15])
    // Use the same TCP connection: the command is processed after the native
    // client's teleport confirmation. Do not race it with the console.
    const marker = `cross_respawn_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(message => message.includes(marker)),
      'respawn teleport acknowledgement fence not observed')
    // A second client request after cross-world revival must not replay the
    // dimension transition, resubmit a teleport, or send a reset of vitals.
    const restored = [state.respawns.length, state.positions, state.health.length, state.deaths.length]
    respawn()
    const replayFence = `cross_respawn_replay_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + replayFence)
    await wait(() => state.messages.some(message => message.includes(replayFence)),
      'living duplicate respawn request fence not observed')
    assert.deepEqual([state.respawns.length, state.positions, state.health.length, state.deaths.length],
      restored, 'living duplicate cross-world respawn request produced new packets')
    assert.equal(state.bot.game.dimension, 'overworld')
    assert.deepEqual(state.position, expected)
  }
  console.log(`PASS ${state.version}: cross-dimension death and living replay guard profile=${enabled ? 'opt-in' : 'default-off'}.`)
}

try {
  if (crossDimensionDeath) {
    for (const enabled of [false, true]) {
      const server = await launch(enabled ? 'cross-on' : 'cross-off', enabled)
      for (const profile of profiles) {
        const state = enter(server, profile)
        await checkCrossDimensionDeath(server, state, profile.index, enabled)
      }
      await stop(server, true)
    }
  } else if (persistentSpawn) {
    await checkPersistentWorldSpawn()
  } else if (commandSpawn || commandPersonal || commandImplicitSpawn || commandSpawnYaw || commandSpawnPitch || testObstructedSpawn || testMissingSpawnFloor || testMagmaSpawnFloor) {
    const server = await launch('setworldspawn', true)
    await checkWorldSpawn(server)
    await stop(server, true)
  } else for (const enabled of [false, true]) {
    const server = await launch(enabled ? 'opt-in' : 'default-off', enabled)
    if (enabled && commandWeather) {
      // Establish wet state before any login; native joins must receive the snapshot.
      server.proc.stdin.write('weather thunder 120\n')
      await until(() => server.lines.some(p => p.includes('Weather updated.')), 'weather setup failed', () => problem(server))
    }
    const states = profiles.map(profile => enter(server, profile))
    await Promise.all(states.map((state, index) => check(server, state, index, enabled)))
    if (enabled && commandWeather) {
      let before = [...wet(1), ['respawn'], ...wet(1)]
      const rejected = () => server.lines.filter(line => line.includes('or a t/s/d duration of 1–72000 ticks')).length
      for (const bad of ['0t', '3.01d', '1.5']) {
        const previous = rejected()
        server.proc.stdin.write(`weather rain ${bad}\n`)
        await until(() => rejected() > previous, `weather accepted invalid duration ${bad}`, () => problem(server))
      }
      for (const state of states) assert.deepEqual(state.atmospheric, before)
      const durations = ['40t', '2s', '0.001666666666666667d']
      for (const [index, duration] of durations.entries()) {
        const raining = [...before, ...wet(0)]
        const expected = [...raining, ...clearSky]
        const started = performance.now()
        states[index].bot.chat(`/weather rain ${duration}`)
        await until(() => states.every(s => s.atmospheric.length >= raining.length),
          `explicit duration ${duration} did not begin rain`, () => problem(server))
        for (const state of states) assert.deepEqual(state.atmospheric, raining)
        await until(() => states.every(s => s.atmospheric.length >= expected.length),
          `rain did not expire to clear for ${duration}`, () => problem(server), 6500)
        assert.ok(performance.now() - started >= 1450, `40 ticks expired too soon for ${duration}`)
        await sleep(150)
        for (const state of states) assert.deepEqual(state.atmospheric, expected)
        before = expected
      }
      console.log('PASS 1.16.5/1.21.4/1.21.11: legacy unsuffixed weather, native login/respawn snapshots, rejected durations, and explicit tick expiry.')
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
