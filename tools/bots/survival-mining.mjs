// Exercise the opt-in empty-hand survival timer on private loopback fixtures, never a live server.
// Run: MC_SURVIVAL_MINING_BINARY=/path/to/morecore node tools/bots/survival-mining.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-survival-mining-'))
const binary = process.env.MC_SURVIVAL_MINING_BINARY
  ? resolve(process.env.MC_SURVIVAL_MINING_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testLanternCost = process.env.MC_SURVIVAL_MINING_SEA_LANTERN_EXHAUSTION === '1'
const testLantern = testLanternCost || process.env.MC_SURVIVAL_MINING_SEA_LANTERN === '1'
const testSlabFloor = process.env.MC_SURVIVAL_MINING_SLAB_FLOOR === '1'
const testGlass = process.env.MC_SURVIVAL_MINING_GLASS === '1'
const spongeBlock = process.env.MC_SURVIVAL_MINING_SPONGE ?? null
assert.ok(spongeBlock === null || ['sponge', 'wet_sponge'].includes(spongeBlock), 'choose a sponge variant')
const testShroomlight = process.env.MC_SURVIVAL_MINING_SHROOMLIGHT === '1'
const testClay = process.env.MC_SURVIVAL_MINING_CLAY === '1'
const testGlowstoneRecraft = process.env.MC_SURVIVAL_MINING_GLOWSTONE_RECRAFT === '1'
const testGlowstone = testGlowstoneRecraft || process.env.MC_SURVIVAL_MINING_GLOWSTONE === '1'
const testExactHarvest = testGlowstone || testClay || testShroomlight || spongeBlock !== null
const initialBlock = spongeBlock ?? (testGlowstone ? 'glowstone' : testShroomlight ? 'shroomlight' : testClay ? 'clay' : testGlass ? 'glass' : testLantern ? 'sea_lantern' : 'stone')
const servers = []
const clients = new Set()
// Stone requires 150 authoritative ticks (nominally 7.5 s). Give loopback fixtures margin.
const stoneWaitMs = 8_350
const profiles = versions.map((version, index) => ({ version, index, name: `MineTest${index}` }))
  .filter(profile => !process.env.MC_SURVIVAL_MINING_VERSION || profile.version === process.env.MC_SURVIVAL_MINING_VERSION)
assert.ok(profiles.length, 'No supported client versions selected')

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
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name }) => ({
    name, uuid: uuid(name), level: 3, bypassesPlayerLimit: false
  }))))
  // No key at all in the default fixture: this verifies the actual default.
  if (experimental || testLantern || testExactHarvest) {
    await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-survival-mining = true\n' +
      ((testLantern || testExactHarvest) ? 'experimental-ground-items = true\n' : '') +
      ((testLanternCost || testGlass) ? 'experimental-vitals = true\n' : '') +
      (experimental && testLantern ? 'experimental-sea-lantern-harvest = true\n' : '') +
      (experimental && testClay ? 'experimental-clay-harvest = true\n' : '') +
      (experimental && testShroomlight ? 'experimental-shroomlight-harvest = true\n' : '') +
      (experimental && testGlowstone ? 'experimental-glowstone-harvest = true\n' : '') +
      (experimental && testGlowstoneRecraft ? 'experimental-plain-inventory = true\nexperimental-plain-crafting = true\n' : '') +
      (experimental && spongeBlock ? 'experimental-sponge-harvest = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Mining fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', sequence: 0, changed: [], acks: [], drops: [], stacks: [] }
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
    state.positions = (state.positions ?? 0) + 1
    state.position = [p.x, p.y, p.z]
  })
  bot._client.on('acknowledge_player_digging', packet => {
    state.acks.push(packet)
    if (state.acks.length > 100) state.acks.shift()
  })
  bot._client.on('block_change', p => {
    state.changed.push(p)
    if (state.changed.length > 100) state.changed.shift()
  })
  if (testLanternCost || testGlass) {
    state.health = []
    state.messages = []
    bot._client.on('update_health', p => state.health.push([p.health, p.food, p.foodSaturation]))
    bot.on('messagestr', message => state.messages.push(message))
  }
  if (testLantern || testExactHarvest) {
    state.itemSpawns = []
    bot._client.on('spawn_entity', packet => {
      if (packet.type === bot.registry.entitiesByName.item.id) state.itemSpawns.push(packet)
    })
  }
  bot._client.on('entity_metadata', packet => {
    if (testLantern || testExactHarvest) state.stacks.push(packet)
  })
  bot.on('entitySpawn', entity => {
    if (entity.name === 'item') state.drops.push(entity.id)
  })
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

async function setup (server, profile) {
  const state = enter(server, profile)
  const bot = state.bot
  const label = `${profile.version}: prepare fixture`
  const fail = () => problem(server, state)
  await until(() => bot.entity && state.positions, label + ': expected initial join', fail)
  // Each test version gets an isolated chunk within the same private server fixture.
  const base = profile.index * 48
  const anchor = state.anchor = [base + 5.5, 4, testSlabFloor ? 1.5 : 2.5]
  state.first = new Vec3(base + 4, 4, 4)
  state.second = new Vec3(base + 5, 4, 4)
  state.creative = new Vec3(base + 6, 4, 4)
  state.unsupported = new Vec3(base + 7, 4, 4)
  const previous = state.positions
  bot.chat('/tp ' + anchor.join(' '))
  await until(() => state.positions > previous && anchor.every((n, i) => n === state.position[i]),
    label + ': dedicated location not reached', fail)
  await until(() => bot.blockAt(state.first.offset(0, -1, 0))?.name === 'grass_block',
    label + ': location not loaded', fail)
  positionPacket(state, anchor)
  const Item = prismarineItem(bot.registry)
  await bot.creative.setInventorySlot(36, new Item(bot.registry.itemsByName[initialBlock].id, 16))
  await bot.creative.setInventorySlot(37, new Item(bot.registry.itemsByName.apple.id, 1))
  await bot.creative.setInventorySlot(39, new Item(bot.registry.itemsByName.dirt.id, 1))
  const place = async (target, item) => {
    bot._client.write('block_place', {
      hand: 0, location: target.offset(0, -1, 0), direction: 1,
      cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
    })
    await until(() => bot.blockAt(target)?.name === item, label + ': did not place ' + item, fail)
  }
  bot.setQuickBarSlot(0)
  for (const pos of [state.first, state.second, state.creative]) await place(pos, initialBlock)
  bot.setQuickBarSlot(3)
  await place(state.unsupported, 'dirt')
  if (testSlabFloor) {
    await bot.creative.setInventorySlot(40, new Item(bot.registry.itemsByName.stone_slab.id, 1))
    bot.setQuickBarSlot(4)
    const slab = new Vec3(base + 5, 4, 2)
    await place(slab, 'stone_slab')
    assert.deepEqual(bot.blockAt(slab).getProperties(), { type: 'bottom', waterlogged: false })
    state.anchor = [base + 5.5, 4.5, 2.5]
  }
  bot.setQuickBarSlot(2)
  if (testShroomlight || spongeBlock || testGlowstoneRecraft) await bot.creative.setInventorySlot(36, null)
  await gameMode(server, state, 'survival')
  assert.equal(bot.heldItem, null, label + ': mining hand is not empty')
  return state
}

async function gameMode (server, state, mode) {
  state.bot.chat('/gamemode ' + mode)
  await until(() => state.bot.game.gameMode === mode, `${state.version}: expected ${mode}`, () => problem(server, state))
  positionPacket(state, state.anchor)
  await sleep(120)
}

function same (p, target) {
  return p && p.x === target.x && p.y === target.y && p.z === target.z
}

async function dig (server, state, target, status, expected) {
  const acks = state.acks
  acks.length = 0
  state.changed.length = 0
  const sequence = ++state.sequence
  const label = `${state.version}: action ${status} at ${target}`
  // North (face 2) is exposed and directly visible from the anchored feet+eyes to this wall.
  state.bot._client.write('block_dig', { status, location: target, face: 2, sequence })
  let ack
  await until(() => (ack = acks.find(p => state.legacy
    ? p.status === status && same(p.location, target)
    : p.sequenceId === sequence)), label + ': no breaking ack', () => problem(server, state))
  if (expected !== undefined) {
    if (state.legacy && expected === 'air') assert.equal(ack.successful, true, label + ': wrong legacy acknowledgement')
    if (expected === 'air') {
      await until(() => state.bot.blockAt(target)?.name === 'air', label + ': block not broken', () => problem(server, state))
    } else {
      await until(() => state.changed.some(p => same(p.location, target)),
        label + ': declined finish did not resync the block', () => problem(server, state))
      assert.equal(state.bot.blockAt(target)?.name, expected, label + ': unexpected block mutation')
    }
  }
}

async function checkDefault (server, state) {
  const { first } = state
  await dig(server, state, first, 0)
  await sleep(stoneWaitMs)
  await dig(server, state, first, 2, 'stone')
  console.log(`PASS ${state.version}: default remains read-only in survival even after legal time.`)
}

async function checkGlass (server, state, enabled) {
  const { bot, first } = state
  const fail = () => problem(server, state)
  const wait = (ready, message) => until(ready, state.version + ': ' + message, fail)
  const prime = async amount => {
    const start = state.messages.length
    bot.chat('/morecore test-vitals exhaust ' + amount)
    await wait(() => state.messages.slice(start).some(m => m.includes('No visible vitals change.')),
      'exhaustion fixture did not acknowledge a fresh subthreshold prime')
  }
  let healthMark
  if (enabled) {
    await wait(() => state.health.some(p => p[0] === 20 && p[1] === 20 && p[2] === 5), 'no initial vitals')
    healthMark = state.health.length
    await prime(3.997)
  }
  await dig(server, state, first, 0)
  await dig(server, state, first, 2, 'glass')
  if (enabled) assert.equal(state.health.length, healthMark, 'early STOP charged exhaustion')
  await dig(server, state, first, 0)
  await sleep(650)
  await dig(server, state, first, 2, enabled ? 'air' : 'glass')
  if (enabled) {
    await wait(() => state.health.at(-1)?.[2] === 4, 'committed glass break did not charge exact exhaustion')
    assert.deepEqual(state.health.slice(healthMark), [[20, 20, 4]])
    await prime(3.994)
  }
  await dig(server, state, first, 2)
  await sleep(160)
  assert.equal(state.drops.length, 0, 'ordinary hand glass break should never drop an item')
  if (enabled) assert.deepEqual(state.health.slice(healthMark), [[20, 20, 4]], 'duplicate STOP charged again')
  assert.equal(bot.blockAt(state.second)?.name, 'glass')
  console.log(`PASS ${state.version}: ordinary hand glass breaking ${enabled ? 'charges one harvest without loot' : 'remains opt-in'}.`)
}

async function checkSlabFloor (server, state, enabled) {
  const { first } = state
  const [x, y, z] = state.anchor
  positionPacket(state, [x, y - 0.125, z])
  await dig(server, state, first, 0)
  await dig(server, state, first, 2, 'stone')
  positionPacket(state, state.anchor)
  await dig(server, state, first, 0)
  await sleep(stoneWaitMs)
  await dig(server, state, first, 2, enabled ? 'air' : 'stone')
  await dig(server, state, first, 2)
  assert.equal(state.drops.length, 0, 'wrong-tool stone or its replay created loot')
  console.log(`PASS ${state.version}: exact dry lower slab support ${enabled ? 'permits one timed hand break' : 'keeps mining disabled'}.`)
}

async function checkOptIn (server, state) {
  const { bot, first, second, unsupported } = state
  await dig(server, state, unsupported, 0)
  await dig(server, state, unsupported, 2, 'dirt')
  await dig(server, state, first, 0)
  await dig(server, state, first, 2, 'stone')

  // Time passes: once legal, changing to a different target must not let an old Stop break it.
  await dig(server, state, first, 0)
  await sleep(stoneWaitMs)
  await dig(server, state, second, 0)
  await dig(server, state, first, 2, 'stone')

  // A non-empty hand must cancel even a completed timer. Returning to the empty slot cannot
  // resurrect that timer; being early on this attempt is not what makes it fail.
  await dig(server, state, first, 0)
  await sleep(stoneWaitMs)
  bot.setQuickBarSlot(1)
  await sleep(150)
  bot.setQuickBarSlot(2)
  await sleep(150)
  await dig(server, state, first, 2, 'stone')

  const droppedBefore = state.drops.length
  await dig(server, state, first, 0)
  await sleep(stoneWaitMs)
  assert.equal(bot.blockAt(first)?.name, 'stone', `${state.version}: broke before Stop`)
  await dig(server, state, first, 2, 'air')
  await dig(server, state, first, 2)
  await sleep(120)
  assert.equal(bot.blockAt(first)?.name, 'air')
  assert.equal(bot.blockAt(second)?.name, 'stone', `${state.version}: broke a different target`)
  assert.equal(state.drops.length, droppedBefore, `${state.version}: survival mining spawned a drop`)
  assert.equal(bot.heldItem, null, `${state.version}: empty hand gained a drop`)

  await gameMode(server, state, 'creative')
  await dig(server, state, state.creative, 0, 'air')
  console.log(`PASS ${state.version}: opt-in early/wrong-target/held-slot cancellation; one timed no-drop stone break; original creative behavior.`)
}

async function checkExactHarvest (server, state, enabled) {
  const { bot, first, second } = state
  const itemName = spongeBlock ?? (testGlowstone ? 'glowstone_dust' : testShroomlight ? 'shroomlight' : 'clay_ball')
  const allowed = testGlowstone ? [2, 3, 4] : [testShroomlight || spongeBlock ? 1 : 4]
  const label = state.version + ': '
  const wait = (ready, message) => until(ready, label + message, () => problem(server, state))
  const ids = () => state.itemSpawns.filter(p =>
    p.x === first.x + 0.5 && p.y === first.y + 0.125 && p.z === first.z + 0.5).map(p => p.entityId)
  const removed = []
  bot._client.on('entity_destroy', packet => removed.push(...packet.entityIds))
  const inventory = () => bot.inventory.items().filter(item => item.name === itemName)
    .reduce((n, item) => n + item.count, 0)
  assert.equal(inventory(), 0)
  await dig(server, state, first, 0)
  await dig(server, state, first, 2, initialBlock)
  assert.deepEqual(ids(), [], 'early finish spawned a drop')
  await dig(server, state, first, 0)
  await sleep(testShroomlight ? 1750 : 1150)
  await dig(server, state, first, 2, enabled ? 'air' : initialBlock)
  if (!enabled) {
    assert.deepEqual(ids(), [], 'disabled option produced a drop')
    console.log(`PASS ${state.version}: no ${initialBlock} harvest without its own opt-in.`)
    return
  }
  const mined = bot.registry.itemsByName[itemName].id
  const loot = () => state.stacks.filter(p => p.entityId === ids()[0]).flatMap(p => p.metadata).find(m =>
    m.key === (state.legacy ? 7 : 8) && m.value?.itemId === mined && allowed.includes(m.value.itemCount))
  await wait(() => ids().length === 1 && loot(), 'exact harvested item entity did not spawn')
  const expected = loot().value.itemCount
  const id = ids()[0]
  assert.equal(inventory(), 0, 'item entered inventory without pickup')
  await dig(server, state, first, 2)
  positionPacket(state, [first.x + 0.5, first.y, first.z + 0.5])
  await wait(() => inventory() === expected && removed.includes(id), 'exact picked-up block loot or removal missing')
  await sleep(250)
  assert.deepEqual(ids(), [id], 'replay spawned a second loot stack')
  assert.equal(removed.filter(gone => gone === id).length, 1)
  assert.equal(inventory(), expected)
  assert.equal(bot.blockAt(second)?.name, initialBlock, 'unrelated neighboring block was broken')
  if (testGlowstoneRecraft) {
    await recraftGlowstoneFromTwoHarvests(server, state, expected, removed)
  }

  console.log(`PASS ${state.version}: one timed hand harvest gives ${expected} ${itemName} only through pickup; early/duplicate STOP conserved inventory.`)
}

// Prove the square recipe spends dust picked up from two real block
// breaks, not separately issued ingredients or Creative inventory.
async function recraftGlowstoneFromTwoHarvests (server, state, firstCount, removed) {
  const { bot, second } = state
  const label = state.version + ': '
  const wait = (ready, message) => until(ready, label + message, () => problem(server, state))
  const empty = bot.inventory.slots.slice(36, 45).findIndex(item => !item)
  assert.ok(empty >= 0)
  bot.setQuickBarSlot(empty)
  // The first pickup left the player level with the second block; return
  // to the north-side anchor before claiming that same exposed face again.
  positionPacket(state, state.anchor)
  await sleep(150)
  assert.equal(bot.heldItem, null)
  const dustId = bot.registry.itemsByName.glowstone_dust.id
  const currentDust = () => bot.inventory.items().filter(item => item.name === 'glowstone_dust')
    .reduce((n, item) => n + item.count, 0)
  const spawn = () => state.itemSpawns.find(p =>
    p.x === second.x + 0.5 && p.y === second.y + 0.125 && p.z === second.z + 0.5)
  const metadata = () => state.stacks.filter(p => p.entityId === spawn()?.entityId).flatMap(p => p.metadata)
    .find(m => m.key === (state.legacy ? 7 : 8) && m.value?.itemId === dustId && [2, 3, 4].includes(m.value.itemCount))
  await dig(server, state, second, 0)
  await sleep(1000)
  await dig(server, state, second, 2, 'air')
  await wait(metadata, 'second genuine dust stack missing')
  const total = firstCount + metadata().value.itemCount
  positionPacket(state, [second.x + 0.5, second.y, second.z + 0.5])
  await wait(() => currentDust() === total && removed.includes(spawn().entityId), 'second dust stack not picked up')
  const itemName = item => item?.itemCount
    ? bot.registry.items[item.itemId]?.name + ':' + item.itemCount
    : null
  let snapshot
  let cursor
  let serial = 0
  const acks = new Map()
  bot._client.on('window_items', packet => {
    if (packet.windowId === 0) snapshot = packet
  })
  if (state.legacy) {
    bot._client.on('set_slot', packet => {
      if (packet.windowId === -1 && packet.slot === -1) cursor = packet.item
    })
    bot._client.on('transaction', packet => {
      if (packet.windowId === 0) acks.set(packet.action, packet.accepted)
    })
  }
  bot._client.write('close_window', { windowId: 0 })
  await wait(() => snapshot, 'initial canonical inventory snapshot missing')
  const source = snapshot.items.findIndex((stack, index) => index >= 9 && index < 45 && itemName(stack) === 'glowstone_dust:' + total)
  assert.ok(source >= 9, 'the two attested pickups did not merge into one source')
  assert.ok(!snapshot.items.some(stack => itemName(stack)?.startsWith('glowstone:')), 'Creative block leaked into recipe output')
  const click = async (slot, mouseButton, expected, carried) => {
    const before = snapshot
    const action = ++serial
    const base = { windowId: 0, slot, mouseButton, mode: 0 }
    if (state.legacy) bot._client.write('window_click', { ...base, action, item: { present: false } })
    else bot._client.write('window_click', {
      ...base, stateId: before.stateId, changedSlots: [],
      cursorItem: state.version === '1.21.4' ? { itemCount: 0 } : undefined
    })
    await wait(() => snapshot !== before, 'canonical click snapshot missing: ' + slot)
    if (state.legacy) {
      await wait(() => acks.has(action), 'legacy click was not acknowledged')
      assert.equal(acks.get(action), true, label + 'valid click rejected: ' + slot)
    }
    await wait(() => itemName(state.legacy ? cursor : snapshot.carriedItem) === carried, 'incorrect canonical cursor')
    for (const [at, item] of Object.entries(expected)) assert.equal(itemName(snapshot.items[at]), item)
  }
  const formatDust = count => count > 0 ? 'glowstone_dust:' + count : null
  await click(source, 0, { [source]: null }, formatDust(total))
  for (let cell = 1; cell <= 4; cell++) {
    await click(cell, 1, { 0: cell === 4 ? 'glowstone:1' : null, [cell]: 'glowstone_dust:1' }, formatDust(total - cell))
  }
  if (total > 4) await click(source, 0, { [source]: formatDust(total - 4) }, null)
  await click(0, 0, { 0: null, 1: null, 2: null, 3: null, 4: null }, 'glowstone:1')
  const destination = total === 4 ? source : snapshot.items.findIndex((stack, index) => index >= 36 && index < 45 && !itemName(stack))
  assert.ok(destination >= 9)
  await click(destination, 0, { [destination]: 'glowstone:1' }, null)
  assert.equal(snapshot.items.filter(stack => itemName(stack) === 'glowstone:1').length, 1)
  assert.equal(snapshot.items.filter(stack => itemName(stack)?.startsWith('glowstone_dust:'))
    .reduce((n, stack) => n + stack.itemCount, 0), total - 4)
  console.log(`PASS ${state.version}: four dust from two real harvests rebuilt one glowstone block, exact spare dust retained.`)
}

async function checkSeaLantern (server, state, enabled) {
  const { bot, first } = state
  const fail = () => problem(server, state)
  const wait = (ready, message) => until(ready, state.version + ': ' + message, fail)
  // Mineflayer can emit entitySpawn multiple times, and other fixtures can
  // be visible. Count actual distinct wire entities originating at this block.
  const sourceIds = () => new Set(state.itemSpawns
    .filter(p => Math.abs(p.x - (first.x + 0.5)) < 1 &&
      Math.abs(p.y - (first.y + 0.5)) < 1 && Math.abs(p.z - (first.z + 0.5)) < 1)
    .map(p => p.entityId))
  const prime = async amount => {
    const at = state.messages.length
    bot.chat('/morecore test-vitals exhaust ' + amount)
    await wait(() => state.messages.slice(at).some(m => m.includes('No visible vitals change.')),
      'exhaustion fixture did not acknowledge a fresh subthreshold prime')
  }
  let healthMark
  if (testLanternCost) {
    await wait(() => state.health.some(p => p[0] === 20 && p[1] === 20 && p[2] === 5), 'no initial vitals')
    healthMark = state.health.length
    await prime(3.991)
  }
  await dig(server, state, first, 0)
  await dig(server, state, first, 2, 'sea_lantern')
  assert.equal(sourceIds().size, 0, 'early finish spawned a local wire item')
  await dig(server, state, first, 0)
  await sleep(650)
  await dig(server, state, first, 2, enabled ? 'air' : 'sea_lantern')
  if (!enabled) {
    assert.equal(sourceIds().size, 0)
    if (testLanternCost) assert.equal(state.health.length, healthMark, 'disabled harvest spent exhaustion')
    console.log(`PASS ${state.version}: existing mining and ground items do not enable sea lantern harvest by default.`)
    return
  }
  const itemId = bot.registry.itemsByName.prismarine_crystals.id
  const stack = () => state.stacks.flatMap(packet => packet.metadata
    .filter(entry => sourceIds().has(packet.entityId) && entry.key === (state.legacy ? 7 : 8) &&
      entry.value?.itemId === itemId).map(entry => entry.value))
  await wait(() => stack().length > 0, 'exact crystal entity metadata not received')
  const count = stack()[0].itemCount
  assert.ok([2, 3].includes(count), 'unenchanted crystal count must be 2–3')
  assert.equal(sourceIds().size, 1, 'expected exactly one local wire item')
  await dig(server, state, first, 2)
  if (testLanternCost) {
    assert.equal(state.health.length, healthMark, 'one harvest, early attempt or replay crossed the threshold')
    await dig(server, state, state.second, 0)
    await sleep(650)
    await dig(server, state, state.second, 2, 'air')
    await wait(() => state.health.slice(healthMark).some(p => p[0] === 20 && p[1] === 20 && p[2] === 4),
      'second real unarmed harvest did not charge exact exhaustion')
    assert.deepEqual(state.health.slice(healthMark), [[20, 20, 4]])
    await prime(3.995)
    await dig(server, state, state.second, 2)
    await sleep(150)
    assert.deepEqual(state.health.slice(healthMark), [[20, 20, 4]], 'replaying the second harvest charged again')
    console.log(`PASS ${state.version}: two committed hand harvests cost exactly 0.005 exhaustion each; rejected and replayed actions cost none.`)
    return
  }
  positionPacket(state, [first.x + 0.5, first.y, first.z + 0.5])
  const inventory = () => bot.inventory.items().filter(item => item.name === 'prismarine_crystals')
    .reduce((n, item) => n + item.count, 0)
  await wait(() => inventory() === count, 'exact harvested crystal stack did not reach inventory')
  await sleep(300)
  assert.equal(inventory(), count, 'a repeated stop added crystals')
  assert.equal(sourceIds().size, 1, 'expected exactly one local wire item')
  assert.equal(bot.blockAt(state.second)?.name, 'sea_lantern', 'neighbor lantern was changed')
  assert.equal(bot.inventory.items().filter(item => item.name === 'sea_lantern')
    .reduce((n, item) => n + item.count, 0), 16, 'received an additional sea lantern instead of crystals')
  console.log(`PASS ${state.version}: timed empty-hand sea lantern removal, exact one ${count}-crystal drop and replay-safe pickup.`)
}

async function check (label, enabled) {
  const server = await launch(label, enabled)
  const states = await Promise.all(profiles.map(profile => setup(server, profile)))
  await Promise.all(states.map(state => testExactHarvest ? checkExactHarvest(server, state, enabled) : testGlass ? checkGlass(server, state, enabled) : testSlabFloor ? checkSlabFloor(server, state, enabled) : testLantern ? checkSeaLantern(server, state, enabled) : enabled ? checkOptIn(server, state) : checkDefault(server, state)))
  await stop(server, true)
}

try {
  // Overlap timer waits across clients, not across test cases for a player.
  const cases = ['default', 'opt-in'].filter(label => !process.env.MC_SURVIVAL_MINING_CASE ||
    label === process.env.MC_SURVIVAL_MINING_CASE)
  assert.ok(cases.length, 'Expected MC_SURVIVAL_MINING_CASE=default or opt-in')
  await Promise.all(cases.map(label => check(label, label === 'opt-in')))
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
