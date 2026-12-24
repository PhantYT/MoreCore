// Exercise opt-in Q and Ctrl+Q ground drops on private loopback fixtures.
// Run: MC_PLAIN_DROP_BINARY=/path/to/morecore node tools/bots/plain-drop.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-drop-'))
const binary = process.env.MC_PLAIN_DROP_BINARY
  ? resolve(process.env.MC_PLAIN_DROP_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testViewReentry = process.env.MC_PLAIN_DROP_VIEW_REENTRY === '1'
const testPartialPickup = process.env.MC_PLAIN_DROP_PARTIAL_PICKUP === '1'
const dropPlate = process.env.MC_PLAIN_DROP_PRESSURE_PLATE
if (dropPlate && !['oak', 'stone'].includes(dropPlate)) throw new Error('MC_PLAIN_DROP_PRESSURE_PLATE must be oak or stone')
const testGroundState = process.env.MC_PLAIN_DROP_GROUND_STATE === '1'
const slabFallMode = testGroundState ? 'stone_top' : process.env.MC_PLAIN_DROP_SLAB_FALL
const testSlabFall = ['1', 'oak_bottom', 'stone_top'].includes(slabFallMode)
const testCarpetFall = process.env.MC_PLAIN_DROP_CARPET_FALL === '1'
const testFarmlandFall = process.env.MC_PLAIN_DROP_FARMLAND_FALL === '1'
const testDirtPathFall = process.env.MC_PLAIN_DROP_DIRT_PATH_FALL === '1'
const testSoulSandFall = process.env.MC_PLAIN_DROP_SOUL_SAND_FALL === '1'
const testBedFall = process.env.MC_PLAIN_DROP_BED_FALL === '1'
const testSnowFall = process.env.MC_PLAIN_DROP_SNOW_FALL === '1'
const testTrapdoorFall = process.env.MC_PLAIN_DROP_TRAPDOOR_FALL === '1'
const testPartialFall = testTrapdoorFall || testSnowFall || testBedFall || testCarpetFall || testFarmlandFall || testDirtPathFall || testSoulSandFall
const testPlacement = process.env.MC_PLAIN_PLACEMENT_PROVENANCE === '1'
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `PlainDrop${index}`, level: 3 }))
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
    'gamemode=survival', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  // Keep the drop key absent in the control fixture, but enable the test-item source.
  await writeFile(join(cwd, 'morecore.toml'),
    '[world]\nexperimental-ground-items = true\n' +
    (dropPlate ? 'experimental-pressure-plates = true\n' : '') +
    (dropPlate || testDirtPathFall ? 'experimental-block-use = true\n' : '') +
    (experimental ? 'experimental-ground-drops = true\n' : ''))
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
  const state = { name, version, legacy: version === '1.16.5', positions: 0, drops: [], metadata: [], removals: [], moves: [], slots: [], collections: [], pickupEvents: [], sequence: 0 }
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
  bot._client.on('spawn_entity', p => {
    if (p.type === bot.registry.entitiesByName.item.id) state.drops.push(p)
  })
  bot._client.on(state.legacy ? 'entity_teleport' : 'sync_entity_position', p => state.moves.push(p))
  bot._client.on('entity_metadata', p => state.metadata.push(p))
  bot._client.on('entity_destroy', p => {
    state.removals.push(...p.entityIds)
    for (const id of p.entityIds) state.pickupEvents.push({ kind: 'remove', id })
  })
  bot._client.on('collect', p => {
    state.collections.push(p)
    state.pickupEvents.push({ kind: 'collect', id: p.collectedEntityId,
      collector: p.collectorEntityId, count: p.pickupItemCount })
  })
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

function inventoryCount (state) {
  return state.bot.inventory.items().filter(item => item.name === 'stone')
    .reduce((sum, item) => sum + item.count, 0)
}

function drop (state, whole) {
  state.bot._client.write('block_dig', {
    status: whole ? 3 : 4, location: { x: 0, y: 0, z: 0 }, face: 0,
    sequence: ++state.sequence
  })
}

async function check (server, state, index, enabled) {
  const x = 5.5 + index * 160
  const anchor = [x, 4, 5.5]
  const finish = [x, 4, 7.25]
  const fail = () => problem(server, state)
  const wait = (ready, message) => until(ready, state.version + ': ' + message, fail)
  await teleport(server, state, anchor)

  if (testViewReentry) {
    const stone = state.bot.registry.itemsByName.stone.id
    state.bot.chat('/morecore test-item stone 5')
    await wait(() => state.drops.length === 1, 'source did not produce one visible item')
    const { entityId: id } = state.drops[0]
    const counts = () => state.metadata.filter(p => p.entityId === id)
      .flatMap(p => p.metadata.filter(e => e.key === (state.legacy ? 7 : 8) &&
        e.value?.itemId === stone).map(e => e.value.itemCount))
    await wait(() => counts().length === 1, 'initial item metadata missing')
    await teleport(server, state, [x + 80, 4, 5.5])
    await wait(() => state.removals.includes(id), 'leaving view did not retire the item')
    assert.deepEqual(state.removals.filter(item => item === id), [id])
    await sleep(350)
    assert.equal(state.drops.length, 1)
    await teleport(server, state, anchor)
    await wait(() => state.drops.length === 2 && counts().length === 2, 'return did not restore the visible item')
    assert.equal(state.drops[1].entityId, id, 'item identity changed after re-entering view')
    assert.deepEqual(counts(), [5, 5])
    positionPacket(state, [x + 2, 4, 5.5])
    await wait(() => inventoryCount(state) === 5 && state.removals.filter(item => item === id).length === 2,
      'restored item could not be collected exactly once')
    await sleep(250)
    assert.deepEqual(state.removals.filter(item => item === id), [id, id])
    assert.equal(state.drops.length, 2)
    assert.deepEqual(state.collections.filter(p => p.collectedEntityId === id).map(p => p.pickupItemCount), [5])
    console.log(`PASS ${state.version}: returning to view restores the same ground item and permits one exact pickup.`)
    return
  }

  if (testPartialPickup) {
    const bot = state.bot
    const Item = prismarineItem(bot.registry)
    const cobble = bot.registry.itemsByName.cobblestone.id
    const stone = bot.registry.itemsByName.stone.id
    const touch = [x + 2, 4, 5.5]
    const metadataCounts = id => state.metadata.filter(p => p.entityId === id)
      .flatMap(p => p.metadata.filter(e => e.key === (state.legacy ? 7 : 8) &&
        e.value?.itemId === stone).map(e => e.value.itemCount))
    const collectCounts = id => state.collections.filter(p => p.collectedEntityId === id)
      .map(p => p.pickupItemCount)

    bot.chat('/gamemode creative')
    await wait(() => bot.game.gameMode === 'creative', 'cannot enter Creative for inventory setup')
    for (let slot = 9; slot <= 44; slot++) {
      if (slot !== 36) await bot.creative.setInventorySlot(slot, new Item(cobble, 64))
    }
    bot.chat('/gamemode survival')
    await wait(() => bot.game.gameMode === 'survival', 'cannot return to Survival')
    bot.chat('/morecore test-item stone 63')
    await wait(() => state.drops.length === 1, 'trusted 63-stack did not spawn')
    positionPacket(state, touch)
    await wait(() => inventoryCount(state) === 63 && state.removals.includes(state.drops[0].entityId),
      'trusted stack was not collected')
    positionPacket(state, anchor)
    await sleep(120)
    bot.chat('/morecore test-item stone 5')
    await wait(() => state.drops.length === 2, 'second stack did not spawn')
    const id = state.drops[1].entityId
    await wait(() => metadataCounts(id).includes(5), 'original ground count was not sent')
    positionPacket(state, touch)
    await wait(() => inventoryCount(state) === 64 && metadataCounts(id).includes(4),
      'single free unit did not leave the same four-item remainder')
    await sleep(250)
    assert.deepEqual(collectCounts(id), [1])
    assert.deepEqual(metadataCounts(id), [5, 4])
    assert.ok(!state.removals.includes(id), 'partially collected item was removed')

    positionPacket(state, anchor)
    bot.chat('/gamemode creative')
    await wait(() => bot.game.gameMode === 'creative', 'cannot free a fixture slot')
    await bot.creative.setInventorySlot(9, null)
    bot.chat('/gamemode survival')
    await wait(() => bot.game.gameMode === 'survival', 'cannot resume Survival pickup')
    positionPacket(state, touch)
    await wait(() => inventoryCount(state) === 68 && state.removals.includes(id), 'four-item remainder was not collected')
    assert.deepEqual(collectCounts(id), [1, 4])
    assert.equal(state.removals.filter(item => item === id).length, 1)
    assert.equal(state.drops.length, 2)
    console.log(`PASS ${state.version}: partial pickup keeps the same entity until the remaining four items are collected.`)
    return
  }

  state.bot.chat('/morecore test-item stone 5')
  await wait(() => state.drops.length === 1, 'source stack not spawned')
  positionPacket(state, [x + 2, 4, 5.5])
  await wait(() => inventoryCount(state) === 5 && state.removals.includes(state.drops[0].entityId),
    'cannot pick up trusted source stack')
  positionPacket(state, anchor)
  state.bot._client.write('look', {
    yaw: 0, pitch: 0, ...(state.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } })
  })
  await sleep(120)
  if (enabled && dropPlate) {
    state.bot.chat('/gamemode creative')
    await wait(() => state.bot.game.gameMode === 'creative', 'plate fixture needs Creative setup')
    positionPacket(state, [x + 1.5, 4, 5.5])
    const Item = prismarineItem(state.bot.registry)
    const pedestal = new Vec3(Math.floor(x), 4, 5)
    const plate = new Vec3(Math.floor(x), 4, 7)
    for (const [slot, name, cell] of [[2, 'cobblestone', pedestal], [3, dropPlate + '_pressure_plate', plate]]) {
      await state.bot.creative.setInventorySlot(36 + slot, new Item(state.bot.registry.itemsByName[name].id, 1))
      state.bot._client.write('held_item_slot', { slotId: slot })
      state.bot._client.write('block_place', {
        hand: 0, location: cell.offset(0, -1, 0), direction: 1,
        cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false,
        sequence: ++state.sequence
      })
      await wait(() => state.bot.blockAt(cell)?.name === name, 'native plate fixture setup failed')
    }
    const powered = () => state.bot.blockAt(plate)?.getProperties()?.powered
    assert.equal(powered(), false)
    state.bot._client.write('held_item_slot', { slotId: 0 })
    state.bot.chat('/gamemode survival')
    await wait(() => state.bot.game.gameMode === 'survival', 'throw requires Survival')
    positionPacket(state, [x, 5, 5.5])
    await sleep(120)
    drop(state, true)
    await wait(() => state.drops.length === 2 && inventoryCount(state) === 0, 'genuine elevated stack was not thrown')
    const { entityId: id } = state.drops[1]
    await wait(() => state.moves.some(p => p.entityId === id && p.onGround && p.y === 4.125),
      'thrown stack did not land through the collision-empty plate on the real floor')
    const expected = dropPlate === 'oak'
    if (expected) await wait(() => powered() === true, 'resting thrown item did not press the wooden plate')
    await sleep(1150)
    assert.equal(powered(), expected, 'item plate did not hold or stone wrongly became powered')
    positionPacket(state, [x, 4, 7.25])
    await wait(() => inventoryCount(state) === 5 && state.removals.includes(id), 'landed item was not picked exactly')
    positionPacket(state, [x, 5, 5.5])
    await wait(() => powered() === false, 'plate did not release after pickup and departure')
    assert.equal(state.removals.filter(entityId => entityId === id).length, 1)
    console.log(`PASS ${state.version}: thrown item lands through ${dropPlate} plate; item press=${expected}, pickup and release exact.`)
    return
  }
  if ((enabled && testSlabFall) || testPartialFall) {
    state.bot.chat('/gamemode creative')
    await wait(() => state.bot.game.gameMode === 'creative', 'landing fixture needs Creative setup')
    positionPacket(state, [x + 1.5, 4, 5.5])
    const Item = prismarineItem(state.bot.registry)
    const pedestal = new Vec3(Math.floor(x), 4, 5)
    const slab = new Vec3(Math.floor(x), 4, 7)
    const isTop = !testPartialFall && slabFallMode === 'stone_top'
    const surface = testTrapdoorFall ? 'closed lower oak trapdoor' : testSnowFall ? 'three snow layers' : testBedFall ? 'bed mattress' : testSoulSandFall ? 'soul sand' : testDirtPathFall ? 'dirt path' : testFarmlandFall ? 'farmland' : 'wool carpet'
    const slabName = testTrapdoorFall ? 'oak_trapdoor' : testSnowFall ? 'snow' : testBedFall ? 'red_bed' : testSoulSandFall ? 'soul_sand' : testDirtPathFall ? (state.version === '1.16.5' ? 'grass_path' : 'dirt_path') : testFarmlandFall ? 'farmland' : testCarpetFall ? 'red_carpet' : slabFallMode === 'oak_bottom' ? 'oak_slab' : 'stone_slab'
    const side = slab.offset(1, 0, 0)
    const supports = [[2, 'cobblestone', pedestal]]
    if (isTop) supports.push([2, 'cobblestone', side])
    async function place (slot, name, cell, location, direction, cursorY) {
      await state.bot.creative.setInventorySlot(36 + slot, new Item(state.bot.registry.itemsByName[name].id, 1))
      state.bot._client.write('held_item_slot', { slotId: slot })
      state.bot._client.write('block_place', {
        hand: 0, location, direction, cursorX: isTop && direction === 4 ? 0 : 0.5, cursorY, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
      })
      await wait(() => state.bot.blockAt(cell)?.name === name, 'real fixture block did not appear: ' + name)
    }
    for (const [slot, name, cell] of supports) await place(slot, name, cell, cell.offset(0, -1, 0), 1, 1)
    if (testDirtPathFall) {
      await place(3, 'grass_block', slab, slab.offset(0, -1, 0), 1, 1)
      await state.bot.creative.setInventorySlot(39, new Item(state.bot.registry.itemsByName.wooden_shovel.id, 1))
      state.bot._client.write('held_item_slot', { slotId: 3 })
      state.bot._client.write('block_place', {
        hand: 0, location: slab, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
      })
      await wait(() => state.bot.blockAt(slab)?.name === slabName, 'real dirt path did not appear')
    } else if (testSnowFall) {
      await place(3, 'snow', slab, slab.offset(0, -1, 0), 1, 1)
      assert.equal(Number(state.bot.blockAt(slab).getProperties().layers), 1)
      for (const layers of [2, 3]) {
        state.bot._client.write('block_place', {
          hand: 0, location: slab, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
          insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
        })
        await wait(() => Number(state.bot.blockAt(slab)?.getProperties().layers) === layers,
          'real snow stack did not accumulate layer ' + layers)
      }
    } else {
      await place(3, slabName, slab, isTop ? side : slab.offset(0, -1, 0), isTop ? 4 : 1, isTop ? 0.75 : 1)
    }
    if (testTrapdoorFall) {
      const { half, open, waterlogged } = state.bot.blockAt(slab).getProperties()
      assert.deepEqual({ half, open, waterlogged }, { half: 'bottom', open: false, waterlogged: false })
    }
    if (!testPartialFall) assert.deepEqual(state.bot.blockAt(slab).getProperties(), { type: isTop ? 'top' : 'bottom', waterlogged: false })
    state.bot._client.write('held_item_slot', { slotId: 0 })
    state.bot.chat('/gamemode survival')
    await wait(() => state.bot.game.gameMode === 'survival', 'could not restore Survival')
    positionPacket(state, [x, 5, 5.5])
    await sleep(120)
    const appearanceMark = state.drops.length
    const thrown = () => state.drops.slice(appearanceMark).find(packet => packet.x === x && packet.z === 7.25)
    drop(state, true)
    if (!enabled) {
      await sleep(500)
      assert.equal(thrown(), undefined, 'partial surface unexpectedly enabled a local throw')
      assert.equal(state.bot.blockAt(slab)?.name, slabName)
      console.log(`PASS ${state.version}: no thrown ground item over ${surface} without opt-in.`)
      return
    }
    await wait(() => (testPartialFall ? Boolean(thrown()) : state.drops.length === 2) && inventoryCount(state) === 0, 'genuine elevated stack was not thrown')
    const { entityId: id } = testPartialFall ? thrown() : state.drops[1]
    const land = () => state.moves.find(p => p.entityId === id && p.onGround && p.y === (testTrapdoorFall ? 4.3125 : testSnowFall ? 4.375 : testBedFall ? 4.6875 : testSoulSandFall ? 5 : testFarmlandFall || testDirtPathFall ? 5.0625 : testCarpetFall ? 4.1875 : isTop ? 5.125 : 4.625))
    await wait(land, 'thrown stack did not land on the exact surface top plus clearance')
    assert.deepEqual([land().x, land().z], [x, 7.25])
    const mark = state.moves.length
    await sleep(200)
    assert.ok(state.moves.slice(mark).every(p => p.entityId !== id), 'resting item continued moving into the slab')
    if (testGroundState) {
      state.bot.chat('/gamemode creative')
      await wait(() => state.bot.game.gameMode === 'creative', 'same-position fixture needs Creative')
      const cap = slab.offset(0, 1, 0)
      await place(2, 'cobblestone', cap, slab, 1, 1)
      const same = p => p.entityId === id && p.x === x && p.y === 5.125 && p.z === 7.25
      await wait(() => state.moves.slice(mark).some(p => same(p) && !p.onGround),
        'same-position frozen item did not clear onGround')
      const frozenMark = state.moves.length
      state.bot._client.write('block_dig', { status: 0, location: cap, face: 1, sequence: ++state.sequence })
      await wait(() => state.bot.blockAt(cap)?.name === 'air', 'cap was not removed')
      await wait(() => state.moves.slice(frozenMark).some(p => same(p) && p.onGround),
        'same-position thawed item did not restore onGround')
      assert.ok(state.moves.slice(mark).filter(p => p.entityId === id).every(same))
      state.bot.chat('/gamemode survival')
      await wait(() => state.bot.game.gameMode === 'survival', 'could not restore Survival after cap')
      console.log(`PASS ${state.version}: frozen and restored onGround updates keep the same item coordinates.`)
    }
    if (testPartialFall) {
      state.bot.chat('/gamemode creative')
      await wait(() => state.bot.game.gameMode === 'creative', 'partial surface removal needs Creative')
      state.bot._client.write('block_dig', { status: 0, location: slab, face: 1, sequence: ++state.sequence })
      await wait(() => state.bot.blockAt(slab)?.name === 'air', 'partial surface did not break')
      await wait(() => state.moves.slice(mark).some(p => p.entityId === id && p.onGround && p.y === 4.125 &&
        p.x === x && p.z === 7.25), 'same entity did not re-land on bare floor')
      state.bot.chat('/gamemode survival')
      await wait(() => state.bot.game.gameMode === 'survival', 'could not restore Survival after removal')
      positionPacket(state, finish)
      await wait(() => inventoryCount(state) === 5 && state.removals.includes(id), 'exact stack did not return')
      assert.equal(state.removals.filter(entityId => entityId === id).length, 1)
      console.log(`PASS ${state.version}: exact ${surface} landing, same item resumes after removal, and pickup recovers all five.`)
      return
    }
    positionPacket(state, [x, isTop ? 5 : 4.5, 7.25])
    await wait(() => inventoryCount(state) === 5 && state.removals.includes(id), 'exact landed stack did not return')
    assert.equal(state.removals.filter(entityId => entityId === id).length, 1)
    console.log(`PASS ${state.version}: thrown stack rests on dry ${isTop ? 'upper' : 'lower'} ${slabName} and is reclaimed once without count loss.`)
    return
  }
  if (testPlacement) {
    const target = new Vec3(Math.floor(x) + 1, 4, 5)
    const blocks = () => state.bot.blockAt(target)?.name
    const mark = state.slots.length
    state.bot._client.write('block_place', {
      hand: 0, location: target.offset(0, -1, 0), direction: 1,
      cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false,
      sequence: ++state.sequence
    })
    await wait(() => blocks() === 'stone', 'trusted Survival placement did not change the terrain')
    drop(state, false)
    if (!enabled) {
      await sleep(500)
      assert.equal(state.drops.length, 1, 'placement must not enable thrown entities by default')
      console.log(`PASS ${state.version}: successful Survival placement does not enable ground drops by default.`)
      return
    }
    await wait(() => inventoryCount(state) === 3 && state.drops.length === 2,
      'known stone remainder lost its provenance after placing exactly one')
    const getCount = slot => slot.item?.itemId === state.bot.registry.itemsByName.stone.id ? slot.item.itemCount : 0
    assert.deepEqual(state.slots.slice(mark).filter(packet => packet.slot === 36).map(getCount), [4, 3])
    drop(state, true)
    await wait(() => inventoryCount(state) === 0 && state.drops.length === 3, 'trusted remainder cannot be reclaimed')
    const counts = () => state.drops.slice(1).map(({ entityId }) =>
      state.metadata.find(packet => packet.entityId === entityId &&
        packet.metadata.some(entry => entry.key === (state.legacy ? 7 : 8) &&
          entry.value?.itemId === state.bot.registry.itemsByName.stone.id))
        ?.metadata.find(entry => entry.key === (state.legacy ? 7 : 8))?.value.itemCount)
    await wait(() => counts().every(count => count !== undefined), 'real remaining stone metadata missing')
    assert.deepEqual(counts(), [1, 3])
    positionPacket(state, finish)
    await wait(() => inventoryCount(state) === 4 && state.drops.slice(1).every(p => state.removals.includes(p.entityId)),
      'four remaining stones did not round-trip through real ground pickups')
    assert.equal(blocks(), 'stone')
    console.log(`PASS ${state.version}: five trusted stones become one placed block and four still-trusted dropped/reclaimed stones.`)
    return
  }
  const firstThrow = performance.now()
  drop(state, false)
  // The disabled implementation only updates its local slot prediction, not the wire.
  if (!enabled) {
    await sleep(500)
    assert.equal(state.drops.length, 1, 'Default unexpectedly enabled ground drops')
    console.log(`PASS ${state.version}: no ground entity without opt-in.`)
    return
  }

  await wait(() => inventoryCount(state) === 4 && state.drops.length === 2, 'Q did not release exactly one')
  const secondThrow = performance.now()
  drop(state, true)
  await wait(() => inventoryCount(state) === 0 && state.drops.length === 3, 'Ctrl+Q did not release the remainder')
  drop(state, true) // Empty-hand replay must not duplicate either stack.
  positionPacket(state, finish)
  await sleep(650)
  assert.equal(inventoryCount(state), 0, 'thrower immediately picked up a dropped stack')
  assert.ok(state.drops.slice(1).every(p => !state.removals.includes(p.entityId)),
    'thrown entities disappeared inside their pickup lockout')
  for (const [i, expectedCount] of [1, 4].entries()) {
    const packet = state.drops[i + 1]
    const id = packet.entityId
    assert.deepEqual([packet.x, packet.z], [x, 7.25])
    assert.ok(packet.y >= 4.835 - 1e-10 && packet.y <= 4.875, 'spawn must be at release height or one gravity step below')
    const entries = () => state.metadata.filter(p => p.entityId === id)
      .flatMap(p => p.metadata.filter(entry => entry.key === (state.legacy ? 7 : 8)))
    await wait(() => entries().length === 1, 'initial item metadata missing')
    assert.equal(entries()[0].value.itemId, state.bot.registry.itemsByName.stone.id)
    assert.equal(entries()[0].value.itemCount, expectedCount)
    const changes = () => state.moves.filter(p => p.entityId === id)
    await wait(() => changes().some(p => p.onGround && p.y === 4.125), 'item never fell to floor')
    const movement = changes()
    assert.ok(movement.length >= 2 && movement.some(p => p.y > 4.125 && p.y < 4.875))
    assert.ok(movement.every((p, i) => p.x === x && p.z === 7.25 &&
      p.y <= (i === 0 ? 4.875 : movement[i - 1].y)), 'fall must be vertical and monotonic')
  }

  positionPacket(state, finish)
  await wait(() => inventoryCount(state) === 5 &&
    state.drops.slice(1).every(p => state.removals.includes(p.entityId)), 'did not reclaim both stacks')
  assert.ok(performance.now() - firstThrow >= 1750 && performance.now() - secondThrow >= 1750,
    'raw throw was accepted before the forty-tick drop delay')
  await sleep(200)
  assert.equal(inventoryCount(state), 5, 'pickup duplicated or lost inventory')
  assert.equal(state.drops.length, 3, 'extra appearance after empty drop or pickup')
  assert.equal(new Set(state.drops.map(p => p.entityId)).size, 3)
  for (const { entityId } of state.drops) {
    assert.equal(state.removals.filter(id => id === entityId).length, 1)
  }
  for (const [i, count] of [1, 4].entries()) {
    const id = state.drops[i + 1].entityId
    assert.deepEqual(state.pickupEvents.filter(p => p.id === id), [
      { kind: 'collect', id, collector: state.bot.entity.id, count },
      { kind: 'remove', id }
    ], 'pickup animation must carry the exact collector and count before entity removal')
  }
  console.log(`PASS ${state.version}: exact collect packets precede removal for both thrown stacks.`)
  // Creative slot ingress does not prove a stack plain even when it has the same material.
  state.bot.chat('/gamemode creative')
  await wait(() => state.bot.game.gameMode === 'creative', 'cannot enter creative fixture')
  const Item = prismarineItem(state.bot.registry)
  const stone = state.bot.registry.itemsByName.stone.id
  await state.bot.creative.setInventorySlot(36, new Item(stone, 7))
  const previous = state.slots.length
  drop(state, true)
  await wait(() => state.slots.slice(previous).some(p => p.slot === 36 &&
    p.item?.itemId === stone && p.item.itemCount === 7), 'refused creative item not reconciled')
  assert.equal(state.drops.length, 3, 'untrusted creative stack produced a ground entity')
  assert.equal(inventoryCount(state), 7, 'untrusted creative stack was removed')
  console.log(`PASS ${state.version}: Q one, Ctrl+Q remainder, vertical fall, forty-tick pickup protection, exact pickup without duplication, untrusted creative slot refused.`)
}

try {
  if (testViewReentry) {
    for (const profile of profiles) {
      const server = await launch('view-reentry-' + profile.index, false)
      await check(server, enter(server, profile), profile.index, false)
      await stop(server, true)
    }
  } else {
    for (const enabled of testPartialPickup ? [false] : dropPlate || (testSlabFall && slabFallMode !== '1') ? [true] : [false, true]) {
      // All clients first join the default spawn before teleporting. An
      // earlier profile can throw there while another is still loading it,
      // which contaminates the latter's exact entity counts.
      for (const profile of profiles) {
        const mode = enabled ? 'opt-in' : 'default-off'
        const server = await launch(mode + '-' + profile.index, enabled)
        await check(server, enter(server, profile), profile.index, enabled)
        await stop(server, true)
      }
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
