// Exercise opt-in static ground items on private loopback fixtures, never a live server.
// Run: MC_GROUND_ITEMS_BINARY=/path/to/morecore node tools/bots/ground-items.mjs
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
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-ground-items-'))
const binary = process.env.MC_GROUND_ITEMS_BINARY
  ? resolve(process.env.MC_GROUND_ITEMS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testOffhandStack = process.env.MC_GROUND_ITEM_OFFHAND_STACK === '1'
const testSelectedStack = testOffhandStack || process.env.MC_GROUND_ITEM_SELECTED_STACK === '1'
const testPickupBounds = process.env.MC_GROUND_ITEM_PICKUP_BOUNDS === '1'
const testSharedPickup = process.env.MC_GROUND_ITEM_SHARED_PICKUP === '1'
const testCollect = process.env.MC_GROUND_ITEM_COLLECT === '1'
const testItemPlate = process.env.MC_GROUND_ITEM_WOODEN_PRESSURE_PLATE === '1'
const testCactusContact = process.env.MC_GROUND_ITEM_CACTUS_CONTACT === '1'
const testStaticMerge = process.env.MC_STATIC_ITEM_MERGING === '1' || process.env.MC_STATIC_ITEM_PARTIAL_MERGING === '1'
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `Ground${index}`, level: 3 }))
const otherProfile = { version: '1.21.11', name: 'GroundOutOfView', level: 2 }
const anchor = [5.5, 4, 5.5]
const pickup = [7.5, 4, 5.5]
const itemCoords = [7.5, 4.125, 5.5]
const localChunk = '0,0'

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

async function launch (label, experimental, merging = false) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=survival', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify([...profiles, otherProfile].map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  // No key at all in the default fixture: this verifies the actual default.
  if (experimental) {
    await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-ground-items = true\n' +
      (merging ? 'experimental-static-item-merging = true\n' : '') +
      (label === 'item-plate-on' ? 'experimental-pressure-plates = true\nexperimental-block-use = true\n' : '') +
      (label === 'item-cactus-on' ? 'experimental-cactus-item-contact = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Ground-item fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, drops: [], metadata: [], removals: [], slots: [], chunks: new Set(), messages: [] }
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
  bot.on('messagestr', text => state.messages.push(text))
  bot._client.on('position', p => {
    state.positions++
    state.position = [p.x, p.y, p.z]
  })
  bot._client.on('map_chunk', p => state.chunks.add(`${p.x},${p.z}`))
  bot._client.on('unload_chunk', p => state.chunks.delete(`${p.chunkX},${p.chunkZ}`))
  bot._client.on('spawn_entity', p => {
    if (p.type === bot.registry.entitiesByName.item.id) state.drops.push(p)
  })
  bot._client.on('entity_metadata', p => state.metadata.push(p))
  state.collects = []
  bot._client.on('collect', p => state.collects.push(p))
  bot._client.on('entity_destroy', p => state.removals.push(...p.entityIds))
  bot._client.on('set_slot', p => state.slots.push(p))
  return state
}

function positionPacket (state, at) {
  const [x, y, z] = at
  state.bot.entity.position.set(x, y, z)
  state.bot.entity.onGround = true
  const flags = state.legacy ? { onGround: true } : {
    flags: { onGround: true, hasHorizontalCollision: false }
  }
  state.bot._client.write('position', { x, y, z, ...flags })
}

async function teleport (server, state, at) {
  const fail = () => problem(server, state)
  const [x, y, z] = at
  await until(() => state.bot.entity && state.positions, state.name + ': initial spawn not observed', fail)
  const previous = state.positions
  state.bot.chat('/tp ' + at.join(' '))
  await until(() => state.positions > previous && at.every((n, i) => n === state.position[i]),
    state.name + ': fixture teleport not observed', fail)
  await until(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === 'grass_block',
    state.name + ': fixture terrain not loaded', fail)
  positionPacket(state, at)
  await sleep(130)
}

async function mode (server, state, name, operator = state) {
  operator.bot.chat(state === operator ? `/gamemode ${name}` : `/gamemode ${name} ${state.name}`)
  await until(() => state.bot.game.gameMode === name, state.name + ': gamemode did not become ' + name,
    () => problem(server, state))
  await sleep(80)
}

function inventoryCount (state, material) {
  return state.bot.inventory.items().filter(item => item.name === material)
    .reduce((sum, item) => sum + item.count, 0)
}

function drops (state, id) {
  return state.drops.filter(p => p.entityId === id)
}

function removalCount (state, id) {
  return state.removals.filter(entityId => id === entityId).length
}

function stackEntries (state, id) {
  return state.metadata.filter(p => p.entityId === id)
    .flatMap(p => p.metadata.filter(entry => entry.key === (state.legacy ? 7 : 8)))
}

async function checkDefault () {
  const server = await launch('default-off', false)
  const states = profiles.map(profile => enter(server, profile))
  await Promise.all(states.map(state => teleport(server, state, anchor)))
  for (const state of states) {
    state.bot.chat('/morecore test-item stone 5')
    await until(() => state.messages.some(text => /ground items are disabled/i.test(text)),
      state.version + ': default should reject test item', () => problem(server, state))
  }
  await sleep(350)
  for (const state of states) {
    assert.equal(state.drops.length, 0)
    assert.deepEqual(state.collects, [])
    assert.equal(inventoryCount(state, 'stone'), 0)
    console.log(`PASS ${state.version}: no ground-item entity or inventory item with default configuration.`)
  }
  await stop(server, true)
}

async function checkEnabled () {
  const server = await launch('opt-in', true)
  const states = profiles.map(profile => enter(server, profile))
  const far = enter(server, otherProfile)
  await Promise.all([...states.map(state => teleport(server, state, anchor)), teleport(server, far, [256.5, 4, 256.5])])
  assert.ok(states.every(state => state.chunks.has(localChunk)), 'Near clients never received fixture chunk')
  assert.ok(!far.chunks.has(localChunk), 'Far client unexpectedly has fixture chunk')
  far.bot.chat('/morecore test-item stone 64')
  await until(() => far.messages.some(text => /permission|unknown|operator|not allowed|level 3|access/i.test(text)),
    'Level-2 operator did not receive authorization denial', () => problem(server, far))
  assert.equal(far.drops.length, 0, 'Lower-level operator spawned a ground item')

  async function spawnOnce (issuer, material, count) {
    const initial = issuer.drops.length
    const received = issuer.messages.length
    issuer.bot.chat(`/morecore test-item ${material} ${count}`)
    await until(() => issuer.drops.length > initial ||
      issuer.messages.slice(received).some(text => /must|floor|usage|limit|denied/i.test(text)),
    issuer.name + ': no item appearance', () => problem(server, issuer))
    const spawn = issuer.drops[initial]
    assert.ok(spawn, issuer.messages.slice(received).join(' | '))
    assert.deepEqual([spawn.x, spawn.y, spawn.z], itemCoords)
    const id = spawn.entityId
    await Promise.all(states.map(state => until(() => drops(state, id).length && stackEntries(state, id).length,
      state.name + ': a sent-chunk viewer missed spawn/stack', () => problem(server, state))))
    for (const state of states) {
      assert.equal(drops(state, id).length, 1, state.name + ': duplicate spawn')
      assert.equal(stackEntries(state, id).length, 1, state.name + ': duplicate initial stack')
      const [entry] = stackEntries(state, id)
      assert.equal(entry.value.itemId, state.bot.registry.itemsByName[material].id)
      assert.equal(entry.value.itemCount, count)
      if (state.legacy) assert.equal(entry.value.present, true)
    }
    assert.equal(drops(far, id).length, 0, 'Far client received spawn')
    assert.equal(stackEntries(far, id).length, 0, 'Far client received metadata')
    return id
  }

  for (let i = 0; i < states.length; i++) {
    const actor = states[i]
    const spectator = states[(i + 1) % states.length]
    const watcher = states[(i + 2) % states.length]
    const material = ['stone', 'cobblestone', 'diorite'][i]
    const count = 5 + i
    const before = states.map(state => inventoryCount(state, material))
    await mode(server, spectator, 'spectator')
    const id = await spawnOnce(actor, material, count)

    if (i === 0) {
      // A spectator can see, but touching the item after the delay must not grant inventory.
      positionPacket(spectator, pickup)
      await sleep(650)
      assert.equal(removalCount(actor, id), 0, 'Spectator collected the fixture')
      assert.equal(inventoryCount(spectator, material), before[(i + 1) % states.length])
      // A viewer leaves and returns while the item exists; require one remove and one respawn.
      await teleport(server, watcher, [160.5, 4, 160.5])
      await until(() => removalCount(watcher, id) === 1,
        'Viewer leaving item chunk did not get removal', () => problem(server, watcher))
      await teleport(server, watcher, anchor)
      await until(() => drops(watcher, id).length === 2 && stackEntries(watcher, id).length === 2,
        'Returning viewer did not receive one fresh spawn+stack', () => problem(server, watcher))
    } else {
      positionPacket(spectator, pickup)
    }
    positionPacket(actor, pickup)

    if (i === 1) {
      // At rest on loopback the item still exists in the first few ticks after touch.
      await sleep(100)
      assert.equal(removalCount(actor, id), 0, 'Item was available before its pickup delay')
      assert.equal(inventoryCount(actor, material), before[i])
    }
    await Promise.all(states.map(state => until(() => removalCount(state, id) > (i === 0 && state === watcher ? 1 : 0),
      state.name + ': picked-up item was not removed', () => problem(server, state))))
    await until(() => inventoryCount(actor, material) === before[i] + count,
      actor.name + ': stack not added to authoritative inventory', () => problem(server, actor))
    assert.ok(actor.slots.some(p => p.item?.itemId === actor.bot.registry.itemsByName[material].id &&
      p.item.itemCount === count), 'Missing authoritative slot packet')
    await sleep(130)
    for (const [j, state] of states.entries()) {
      const expected = i === 0 && state === watcher ? 2 : 1
      assert.equal(drops(state, id).length, expected, state.name + ': duplicate item respawn')
      assert.equal(removalCount(state, id), expected, state.name + ': duplicate removal')
      assert.equal(inventoryCount(state, material), before[j] + (state === actor ? count : 0),
        state.name + ': fixture stack duplicated or went to an ineligible player')
    }
    assert.equal(drops(far, id).length, 0)
    assert.equal(removalCount(far, id), 0)
    assert.equal(stackEntries(far, id).length, 0)
    positionPacket(actor, anchor)
    positionPacket(spectator, anchor)
    await mode(server, spectator, 'survival')
    console.log(`PASS ${actor.version}: real spawn, remapped metadata, scoped visibility, single pickup and removal.`)
  }

  // Put two eligible players in range on the same tick; winner is intentionally unspecified.
  const material = 'granite'
  const before = states.map(state => inventoryCount(state, material))
  const id = await spawnOnce(states[0], material, 11)
  positionPacket(states[0], pickup)
  positionPacket(states[1], pickup)
  await until(() => states.every(state => removalCount(state, id) === 1),
    'Contended item did not disappear once', () => problem(server))
  await until(() => states.reduce((sum, state, i) => sum + inventoryCount(state, material) - before[i], 0) === 11,
    'Contended item count did not arrive in inventory', () => problem(server))
  await sleep(150)
  assert.deepEqual(states.map((state, i) => inventoryCount(state, material) - before[i]).sort((a, b) => a - b),
    [0, 0, 11], 'Simultaneous pickup duplicated or split the unlimited-capacity fixture')
  for (const state of states) {
    assert.equal(drops(state, id).length, 1)
    assert.equal(removalCount(state, id), 1)
  }
  assert.equal(drops(far, id).length, 0)
  assert.equal(removalCount(far, id), 0)
  console.log('PASS competing players can consume exactly one stack; no duplicate or far-viewer leakage.')
  await stop(server, true)
}

async function checkSelectedStack () {
  const server = await launch('selected-pickup-stack', true)
  const states = profiles.map(profile => enter(server, profile))
  await Promise.all(states.map(async (state, index) => {
    const x = anchor[0] + index * 160
    const [y, z] = [anchor[1], anchor[2]]
    const wait = (ready, message) => until(ready, state.version + ': ' + message, () => problem(server, state))
    await teleport(server, state, [x, y, z])
    const stoneAt = slot => {
      const item = state.bot.inventory.slots[slot]
      return item?.name === 'stone' ? item.count : 0
    }
    const swap = sequence => state.bot._client.write('block_dig', {
      status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence
    })
    if (testOffhandStack) {
      state.bot.chat('/give @s minecraft:stone 4')
      await wait(() => stoneAt(36) === 4, 'offhand fixture stack did not arrive')
      swap(1)
      await wait(() => stoneAt(45) === 4 && stoneAt(36) === 0, 'spare trusted stack did not move to offhand')
      for (const [amount, primary, other] of [[64, 64, 0], [7, 64, 7]]) {
        state.bot.chat('/give @s minecraft:stone ' + amount)
        await wait(() => stoneAt(36) === primary && stoneAt(37) === other && stoneAt(45) === 4,
          'ordinary give should not merge offhand')
      }
      state.bot.chat('/clear @s minecraft:stone 1')
      await wait(() => stoneAt(36) === 63 && stoneAt(37) === 7 && stoneAt(45) === 4,
        'selected backed stack did not gain exactly one free space')
    } else {
      state.bot.chat('/give @s minecraft:stone 63')
      await wait(() => stoneAt(36) === 63, 'first backed stack did not arrive')
      swap(1)
      await wait(() => stoneAt(45) === 63 && stoneAt(36) === 0, 'first stack was not moved into offhand')
      state.bot.chat('/give @s minecraft:stone 4')
      await wait(() => stoneAt(36) === 4, 'second backed stack did not arrive')
      state.bot._client.write('held_item_slot', { slotId: 1 })
      swap(2)
      await wait(() => stoneAt(37) === 63 && stoneAt(45) === 0, 'first stack was not moved into selected hotbar')
      assert.equal(stoneAt(36), 4)
    }

    state.bot.chat('/morecore test-item stone 2')
    const drop = () => state.drops.find(p => p.x === x + 2 && p.y === y + 0.125 && p.z === z)
    await wait(() => drop() && stackEntries(state, drop().entityId).at(-1)?.value?.itemCount === 2,
      'exact nearby drop did not appear')
    const id = drop().entityId
    positionPacket(state, [x + 2, y, z])
    const total = testOffhandStack ? 76 : 69
    const backedCount = () => inventoryCount(state, 'stone') + stoneAt(45)
    await wait(() => backedCount() === total && removalCount(state, id) === 1,
      'ground pickup did not consume both backed stones once')
    const expected = testOffhandStack ? [64, 7, 5] : [5, 64, 0]
    assert.deepEqual([stoneAt(36), stoneAt(37), stoneAt(45)], expected,
      'pickup priority must be selected, matching backed offhand, then backpack')
    await sleep(220)
    assert.equal(backedCount(), total)
    assert.equal(removalCount(state, id), 1)
    console.log(`PASS ${state.version}: picked up two stones once, filling the exact selected stack before ${testOffhandStack ? 'matching offhand' : 'its neighbor'}.`)
  }))
  await stop(server, true)
}

async function checkPickupBounds () {
  const server = await launch('pickup-box', true)
  const states = profiles.map(profile => enter(server, profile))
  await Promise.all(states.map(async (state, index) => {
    const x = anchor[0] + index * 160
    const [y, z] = [anchor[1], anchor[2]]
    const wait = (ready, message) => until(ready, state.version + ': ' + message, () => problem(server, state))
    await teleport(server, state, [x, y, z])
    state.bot.chat('/morecore test-item stone 3')
    const drop = () => state.drops.find(p => p.x === x + 2 && p.y === y + 0.125 && p.z === z)
    await wait(() => drop() && stackEntries(state, drop().entityId).at(-1)?.value?.itemCount === 3,
      'the exact private fixture item did not arrive')
    const id = drop().entityId
    positionPacket(state, [x + 3.6, y, z + 1.2])
    await sleep(650)
    assert.equal(inventoryCount(state, 'stone'), 0, 'pickup reached beyond one horizontal box face')
    assert.equal(removalCount(state, id), 0)
    positionPacket(state, [x + 3.2, y, z + 1.2])
    await wait(() => inventoryCount(state, 'stone') === 3 && removalCount(state, id) === 1,
      'eligible pickup box corner did not transfer exactly three items')
    await sleep(180)
    assert.equal(inventoryCount(state, 'stone'), 3)
    assert.equal(removalCount(state, id), 1)
    positionPacket(state, [x, y, z])
    // Use a fence so the second stack originates from the initial anchor.
    state.bot.chat('/me mcbox_ready_' + index)
    await wait(() => state.messages.some(m => m.includes('mcbox_ready_' + index)), 'second drop anchor not processed')
    state.bot.chat('/morecore test-item cobblestone 2')
    const second = () => state.drops.find(p => p.entityId !== id && p.x === x + 2 && p.z === z)
    await wait(second, 'second stack did not spawn at the same item coordinates')
    positionPacket(state, [x + 2, y + 0.9, z])
    await sleep(700)
    assert.equal(inventoryCount(state, 'cobblestone'), 0, 'pickup reached below the inflated player box')
    assert.equal(removalCount(state, second().entityId), 0)
    console.log(`PASS ${state.version}: one box-corner pickup consumes three exact items; outside face and lower floor remain untouched.`)
  }))
  await stop(server, true)
}

async function checkWoodenItemPlate (enabled) {
  const server = await launch(enabled ? 'item-plate-on' : 'item-plate-off', true)
  const states = profiles.map(profile => enter(server, profile))
  const actor = states[0]
  await Promise.all(states.map(state => teleport(server, state, anchor)))
  const check = (ready, message) => until(ready, message, () => problem(server, actor))
  const bot = actor.bot
  const Item = prismarineItem(bot.registry)
  const pos = new Vec3(Math.floor(itemCoords[0]), 4, Math.floor(itemCoords[2]))
  const have = name => states.every(state => state.bot.blockAt(pos)?.name === name)
  const powered = value => states.every(state => String(state.bot.blockAt(pos)?.getProperties()?.powered) === String(value))
  let sequence = 0
  for (const name of ['stone_pressure_plate', 'oak_pressure_plate']) {
    await mode(server, actor, 'creative')
    const before = actor.drops.length
    bot.chat('/morecore test-item stone 1')
    await check(() => actor.drops.length === before + 1, 'fixture did not spawn a real stone entity')
    const id = actor.drops[before].entityId
    await check(() => states.every(state => stackEntries(state, id)[0]?.value?.itemCount === 1),
      'each viewer must observe the original single stone')
    bot._client.write('set_creative_slot', { slot: 44,
      item: Item.toNotch(new Item(bot.registry.itemsByName[name].id, 1)) })
    bot._client.write('held_item_slot', { slotId: 8 })
    bot._client.write('block_place', {
      hand: 0, location: pos.offset(0, -1, 0), direction: 1,
      cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false,
      sequence: ++sequence
    })
    await check(() => have(name), 'native plate placement was not replicated')
    const itemPress = enabled && name === 'oak_pressure_plate'
    if (itemPress) await check(() => powered(true), 'only grounded item should press the wooden plate')
    await sleep(1150)
    assert.ok(powered(itemPress), 'item plate did not hold through a release check or a negative control changed')
    assert.ok(states.every(state => removalCount(state, id) === 0), 'plate consumed its item')
    await mode(server, actor, 'survival')
    positionPacket(actor, pickup)
    await check(() => removalCount(actor, id) === 1 && actor.collects.some(p => p.collectedEntityId === id),
      'the same genuine item was not picked up once')
    positionPacket(actor, anchor)
    await check(() => powered(false), 'wooden plate did not release after the item and player left')
    await mode(server, actor, 'creative')
    bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++sequence })
    await check(() => have('air'), 'plate fixture did not clear')
  }
  console.log(`PASS all three native viewers: only wooden plate responds to stationary item (flag ${enabled}), pickup and release exact.`)
  await stop(server, true)
}

async function checkCactusContact (enabled) {
  const server = await launch(enabled ? 'item-cactus-on' : 'item-cactus-off', true)
  const states = profiles.map(profile => enter(server, profile))
  const actor = states[0]
  await Promise.all(states.map(state => teleport(server, state, anchor)))
  const check = (ready, message) => until(ready, message, () => problem(server, actor))
  const bot = actor.bot
  const Item = prismarineItem(bot.registry)
  const cell = new Vec3(Math.floor(itemCoords[0]), 4, Math.floor(itemCoords[2]))
  let sequence = 0
  const use = face => bot._client.write('block_place', {
    hand: 0, location: cell.offset(0, face, 0), direction: 1,
    cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false,
    sequence: ++sequence
  })
  const equip = name => {
    bot._client.write('set_creative_slot', { slot: 44,
      item: Item.toNotch(new Item(bot.registry.itemsByName[name].id, 1)) })
    bot._client.write('held_item_slot', { slotId: 8 })
  }
  await mode(server, actor, 'creative')
  bot._client.write('block_dig', { status: 0, location: cell.offset(0, -1, 0), face: 1, sequence: ++sequence })
  await check(() => states.every(state => state.bot.blockAt(cell.offset(0, -1, 0))?.name === 'air'),
    'native break did not prepare a support slot')
  equip('sand')
  use(-2)
  await check(() => states.every(state => state.bot.blockAt(cell.offset(0, -1, 0))?.name === 'sand'),
    'native placement did not finish the sand floor')
  const before = actor.drops.length
  bot.chat('/morecore test-item stone 3')
  await check(() => actor.drops.length === before + 1, 'trusted ordinary stack did not reach its wire entity')
  const first = actor.drops[before].entityId
  await check(() => states.every(state => stackEntries(state, first)[0]?.value?.itemCount === 3),
    'watchers did not receive the exact initial stone stack')
  equip('cactus')
  use(-1)
  await check(() => states.every(state => state.bot.blockAt(cell)?.name === 'cactus'),
    'native cactus was not placed over the existing drop')
  if (enabled) {
    await check(() => states.every(state => removalCount(state, first) === 1), 'contact did not retire the actual item entity')
  } else {
    await sleep(350)
    assert.ok(states.every(state => removalCount(state, first) === 0), 'cactus destroyed an item with contact disabled')
  }
  assert.ok(states.every(state => state.collects.every(p => p.collectedEntityId !== first) &&
    inventoryCount(state, 'stone') === 0), 'cactus retirement must not simulate or credit pickup')
  assert.equal(actor.drops.length, before + 1)
  console.log(`PASS all three native watchers (cactus contact=${enabled}): exact initial drop and ${enabled ? 'single destruction without pickup' : 'unchanged item'}.`)
  await stop(server, true)
}

async function checkStaticMerge (enabled) {
  const server = await launch(enabled ? 'merge-opt-in' : 'merge-control', true, enabled)
  const states = profiles.map(profile => enter(server, profile))
  const actor = states[0]
  await Promise.all(states.map(state => teleport(server, state, anchor)))
  const check = (ready, message) => until(ready, message, () => problem(server))
  const spawn = async (item, count) => {
    const floor = actor.drops.length
    actor.bot.chat('/morecore test-item ' + item + ' ' + count)
    await check(() => actor.drops.length === floor + 1, 'drop did not appear')
    const { entityId: id, x, y, z } = actor.drops[floor]
    assert.deepEqual([x, y, z], itemCoords)
    await check(() => states.every(state => stackEntries(state, id)[0]?.value?.itemCount === count),
      'at least one watcher missed unmerged authoritative initial count')
    return id
  }
  const first = await spawn('stone', 30)
  const second = await spawn('stone', 30)
  if (enabled) {
    await check(() => states.every(state => stackEntries(state, first).at(-1)?.value?.itemCount === 60 &&
      removalCount(state, second) === 1), 'merged survivor metadata and donor removal not visible')
  } else {
    await sleep(900)
    assert.ok(states.every(state => removalCount(state, second) === 0 &&
      stackEntries(state, first).at(-1)?.value?.itemCount === 30))
  }
  const excess = await spawn('stone', 10)
  const unrelated = await spawn('cobblestone', 3)
  await sleep(900)
  for (const state of states) {
    assert.equal(removalCount(state, first), 0)
    assert.equal(removalCount(state, excess), 0)
    assert.equal(removalCount(state, unrelated), 0)
    assert.equal(stackEntries(state, first).at(-1)?.value?.itemCount, enabled ? 64 : 30)
    assert.equal(stackEntries(state, excess).at(-1)?.value?.itemCount, enabled ? 6 : 10)
    assert.equal(stackEntries(state, unrelated).at(-1)?.value?.itemCount, 3)
  }
  positionPacket(actor, pickup)
  await check(() => states.every(state => [first, second, excess, unrelated]
    .every(id => removalCount(state, id) === 1)) &&
    inventoryCount(actor, 'stone') === 70 && inventoryCount(actor, 'cobblestone') === 3,
  'merged or ordinary pickup failed exact total/once-only removal')
  assert.deepEqual(states.slice(1).map(state => inventoryCount(state, 'stone')), [0, 0])
  console.log(`PASS all three native watchers (merge=${enabled}): exact initial metadata, cap and live partial donor remainder, material separation, conserved one-time pickup.`)
  await stop(server, true)
}

async function checkCollect () {
  const server = await launch('pickup-protocol', true)
  const [actor, receiver, watcher] = profiles.map(profile => enter(server, profile))
  const near = [actor, receiver, watcher]
  const far = enter(server, otherProfile)
  await Promise.all([...near.map(state => teleport(server, state, anchor)), teleport(server, far, [256.5, 4, 256.5])])
  const check = (ready, message) => until(ready, message, () => problem(server))
  await check(() => near.every(state => near.filter(other => other !== state)
    .every(other => state.bot.entities[other.bot.entity.id])), 'near players did not track each other')

  if (testSharedPickup) {
    const fill = async (state, existing) => {
      state.bot.chat('/give @s minecraft:stone ' + existing)
      await check(() => state.bot.inventory.slots[36]?.count === existing, 'backed merge pocket did not arrive')
      await mode(server, state, 'creative')
      const Item = prismarineItem(state.bot.registry)
      const dirt = new Item(state.bot.registry.itemsByName.dirt.id, 64)
      for (let slot = 9; slot < 45; slot++) {
        if (slot !== 36) state.bot._client.write('set_creative_slot', { slot, item: Item.toNotch(dirt) })
      }
      await mode(server, state, 'survival')
      positionPacket(state, pickup)
      const fence = 'mcshared_atpickup_' + state.name
      state.bot.chat('/me ' + fence)
      await check(() => state.messages.some(m => m.includes(fence)), 'collector position was not fenced')
    }
    await Promise.all([fill(actor, 63), fill(receiver, 62)])
    watcher.bot.chat('/morecore test-item stone 3')
    await check(() => watcher.drops.length === 1, 'source stack not spawned')
    const id = watcher.drops[0].entityId
    const allocated = (observer, player, amount) => observer.collects.filter(p =>
      p.collectedEntityId === id && p.collectorEntityId === player.bot.entity.id &&
      p.pickupItemCount === amount).length
    await check(() => near.every(s => allocated(s, actor, 1) === 1 &&
      allocated(s, receiver, 2) === 1 && removalCount(s, id) === 1) &&
      inventoryCount(actor, 'stone') === 64 && inventoryCount(receiver, 'stone') === 64,
    'shared pickup did not produce both backed amounts and one final removal')
    for (const state of near) {
      assert.deepEqual(stackEntries(state, id).map(row => row.value.itemCount), [3],
        'observers saw an intermediate remainder even though both collectors were already eligible')
    }
    assert.equal(inventoryCount(watcher, 'stone'), 0)
    assert.equal(removalCount(far, id), 0)
    console.log('PASS 1.16.5/1.21.4/1.21.11: two simultaneous backed pickups debit 1+2, observers receive exact counts and one final removal.')
    await stop(server, true)
    return
  }

  actor.bot.chat('/give @s minecraft:stone 63')
  await check(() => inventoryCount(actor, 'stone') === 63, 'trusted 63-item receptacle was not created')
  assert.equal(actor.bot.inventory.slots[36]?.count, 63)
  await mode(server, actor, 'creative')
  const Item = prismarineItem(actor.bot.registry)
  const dirt = new Item(actor.bot.registry.itemsByName.dirt.id, 64)
  for (let slot = 9; slot < 45; slot++) {
    if (slot !== 36) actor.bot._client.write('set_creative_slot', { slot, item: Item.toNotch(dirt) })
  }
  await mode(server, actor, 'survival')

  const before = actor.drops.length
  actor.bot.chat('/morecore test-item stone 3')
  await check(() => actor.drops.length === before + 1, 'drop did not spawn')
  const id = actor.drops[before].entityId
  await check(() => near.every(state => stackEntries(state, id)[0]?.value?.itemCount === 3),
    'watchers did not see the original stack')
  const packets = (state, collector, qty) => state.collects.filter(p => p.collectedEntityId === id &&
    p.collectorEntityId === collector.bot.entity.id && p.pickupItemCount === qty)
  positionPacket(actor, pickup)
  await check(() => near.every(state => packets(state, actor, 1).length === 1 &&
    stackEntries(state, id).at(-1)?.value?.itemCount === 2),
  'partial pickup did not animate the exact accepted count and publish remainder')
  assert.equal(inventoryCount(actor, 'stone'), 64)
  assert.ok(near.every(state => removalCount(state, id) === 0), 'partial pickup destroyed the remainder')
  await sleep(250)
  assert.ok(near.every(state => packets(state, actor, 1).length === 1))
  assert.equal(inventoryCount(receiver, 'stone'), 0)

  positionPacket(actor, anchor)
  positionPacket(receiver, pickup)
  await check(() => near.every(state => packets(state, receiver, 2).length === 1 && removalCount(state, id) === 1)
    && inventoryCount(receiver, 'stone') === 2, 'whole remainder pickup did not resolve exactly once')
  assert.equal(inventoryCount(actor, 'stone'), 64)
  assert.equal(inventoryCount(watcher, 'stone'), 0)
  assert.equal(far.collects.length, 0)
  for (const state of near) {
    assert.equal(state.collects.filter(p => p.collectedEntityId === id).length, 2)
    console.log(`PASS ${state.version}: CollectItem exact 1 then 2, correct collector identities, real remainder and no duplicate.`)
  }
  await stop(server, true)
}

try {
  if (testSelectedStack) {
    await checkDefault()
    await checkSelectedStack()
  } else if (testPickupBounds) {
    await checkDefault()
    await checkPickupBounds()
  } else if (testCollect || testSharedPickup) {
    await checkDefault()
    await checkCollect()
  } else if (testItemPlate) {
    await checkWoodenItemPlate(false)
    await checkWoodenItemPlate(true)
  } else if (testCactusContact) {
    await checkCactusContact(false)
    await checkCactusContact(true)
  } else if (testStaticMerge) {
    await checkStaticMerge(false)
    await checkStaticMerge(true)
  } else {
    await checkDefault()
    await checkEnabled()
  }
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
