// Exercise trusted experimental pickaxes on private loopback fixtures, never a live server.
// Run: MC_PICKAXE_MINING_BINARY=/path/to/morecore node tools/bots/pickaxe-mining.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-pickaxe-mining-'))
const binary = process.env.MC_PICKAXE_MINING_BINARY
  ? resolve(process.env.MC_PICKAXE_MINING_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testCoalTorch = process.env.MC_PICKAXE_MINING_COAL_TORCH === '1'
const mineTarget = process.env.MC_PICKAXE_MINING_BLOCK ?? (testCoalTorch ? 'coal_ore' : 'stone')
assert.ok(!testCoalTorch || mineTarget === 'coal_ore', 'Torch progression requires an actual coal ore block')
const tierRocks = ['obsidian', 'crying_obsidian', 'ancient_debris', 'netherite_block']
const copperOre = ['copper_ore', 'deepslate_copper_ore'].includes(mineTarget)
const stoneTierStorage = copperOre || ['iron_block', 'lapis_block', 'lapis_ore', 'iron_ore', 'deepslate_iron_ore'].includes(mineTarget)
const ironTierTargets = ['gold_block', 'diamond_block', 'emerald_block', 'diamond_ore', 'emerald_ore', 'redstone_ore'].includes(mineTarget)
const highTierRock = tierRocks.includes(mineTarget)
const quartzRocks = ['quartz_block', 'quartz_bricks', 'quartz_pillar', 'chiseled_quartz_block', 'smooth_quartz']
const modernRocks = [
  'deepslate', 'cobbled_deepslate', 'polished_deepslate', 'deepslate_bricks', 'deepslate_tiles', 'deepslate_iron_ore', 'copper_ore', 'deepslate_copper_ore'
]
assert.ok([
  'stone', 'coal_ore', 'diamond_ore', 'iron_ore', 'emerald_ore', 'redstone_ore', 'lapis_ore', 'nether_quartz_ore', 'nether_gold_ore', 'smooth_stone', 'stone_bricks', 'polished_andesite', 'polished_granite', 'polished_diorite',
  'cracked_stone_bricks', 'mossy_stone_bricks', 'chiseled_stone_bricks',
  'prismarine', 'prismarine_bricks', 'dark_prismarine',
  'polished_blackstone', 'polished_blackstone_bricks',
  'cracked_polished_blackstone_bricks', 'chiseled_polished_blackstone',
  'basalt', 'polished_basalt', 'blackstone', 'terracotta', 'red_terracotta', 'end_stone', 'end_stone_bricks',
  'nether_bricks', 'red_nether_bricks', 'chiseled_nether_bricks', 'cracked_nether_bricks',
  'iron_block', 'lapis_block', 'gold_block', 'diamond_block', 'emerald_block', 'redstone_block',
  ...modernRocks, ...tierRocks, ...quartzRocks
].includes(mineTarget), 'unsupported fixture target')
const newerRock = modernRocks.includes(mineTarget)
const canonicalMinedDrop = new Map([
  ['stone', 'cobblestone'],
  ['coal_ore', 'coal'],
  ['diamond_ore', 'diamond'],
  ['iron_ore', 'raw_iron'],
  ['deepslate_iron_ore', 'raw_iron'],
  ['copper_ore', 'raw_copper'],
  ['deepslate_copper_ore', 'raw_copper'],
  ['emerald_ore', 'emerald'],
  ['redstone_ore', 'redstone'],
  ['lapis_ore', 'lapis_lazuli'],
  ['nether_quartz_ore', 'quartz'],
  ['nether_gold_ore', 'gold_nugget'],
  ['deepslate', 'cobbled_deepslate']
]).get(mineTarget) ?? mineTarget
const testMiningExhaustion = process.env.MC_PICKAXE_MINING_EXHAUSTION === '1'
const servers = []
const clients = new Set()
const allowedTools = highTierRock ? ['diamond_pickaxe', 'netherite_pickaxe']
  : ironTierTargets ? ['iron_pickaxe', 'diamond_pickaxe', 'netherite_pickaxe']
    : stoneTierStorage ? ['stone_pickaxe', 'iron_pickaxe', 'diamond_pickaxe', 'netherite_pickaxe']
      : (quartzRocks.includes(mineTarget) || ['nether_quartz_ore', 'nether_gold_ore', 'coal_ore'].includes(mineTarget)) ? ['wooden_pickaxe', 'stone_pickaxe']
        : ['golden_pickaxe', 'copper_pickaxe']
const requestedTool = process.env.MC_PICKAXE_MINING_TOOL ?? allowedTools[0]
assert.ok(allowedTools.includes(requestedTool), 'unsupported fixture tool')
const highTierTicks = Math.ceil(30 * (mineTarget === 'ancient_debris' ? 30 : 50) /
  (requestedTool === 'netherite_pickaxe' ? 9 : 8))
const toolWaitMs = highTierRock ? highTierTicks * 50 + 550 : ['diamond_ore', 'emerald_ore', 'redstone_ore'].includes(mineTarget) ? 1100 :
  stoneTierStorage || ironTierTargets || ['nether_quartz_ore', 'nether_gold_ore', 'coal_ore'].includes(mineTarget) ? 2500
    : quartzRocks.includes(mineTarget) ? 1850
      : newerRock || mineTarget.startsWith('end_stone') || mineTarget === 'redstone_block' ? 1500 : 700
const toolFor = state => requestedTool === 'copper_pickaxe' && state.version !== '1.21.11' ? 'golden_pickaxe' : requestedTool
const profiles = versions.map((version, index) => ({ version, index, name: `PickTest${index}` }))
  .filter(profile => !newerRock || profile.version !== '1.16.5')
  .filter(profile => !process.env.MC_PICKAXE_MINING_VERSION || profile.version === process.env.MC_PICKAXE_MINING_VERSION)
assert.ok(profiles.length, 'No supported client versions selected for this block')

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
  if (experimental) {
    await writeFile(join(cwd, 'morecore.toml'), [
      '[world]', 'experimental-survival-mining = true', 'experimental-ground-items = true',
      'experimental-pickaxe-mining = true', ...(testMiningExhaustion ? ['experimental-vitals = true'] : []),
      ...(testCoalTorch ? ['experimental-plain-inventory = true', 'experimental-plain-crafting = true'] : []), ''
    ].join('\n'))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Pickaxe fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', sequence: 0, changed: [], acks: [], drops: [], stacks: [], slots: [], removals: [], messages: [], vitals: [] }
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
  bot.on('messagestr', text => state.messages.push(text))
  bot._client.on('update_health', p => state.vitals.push([p.health, p.food, p.foodSaturation]))
  bot._client.on('spawn_entity', p => {
    if (p.type === bot.registry.entitiesByName.item.id) state.drops.push(p)
  })
  bot._client.on('entity_metadata', p => state.stacks.push(p))
  bot._client.on('set_slot', p => state.slots.push(p))
  bot._client.on('entity_destroy', p => state.removals.push(...p.entityIds))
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
  const anchor = state.anchor = [base + 5.5, 4, 2.5]
  state.first = new Vec3(base + 4, 4, 4)
  state.second = new Vec3(base + 5, 4, 4)
  const previous = state.positions
  bot.chat('/tp ' + anchor.join(' '))
  await until(() => state.positions > previous && anchor.every((n, i) => n === state.position[i]),
    label + ': dedicated location not reached', fail)
  await until(() => bot.blockAt(state.first.offset(0, -1, 0))?.name === 'grass_block',
    label + ': location not loaded', fail)
  positionPacket(state, anchor)
  const Item = prismarineItem(bot.registry)
  await bot.creative.setInventorySlot(36, new Item(bot.registry.itemsByName.stone.id, 16))
  await bot.creative.setInventorySlot(39, new Item(bot.registry.itemsByName[toolFor(state)].id, 1))
  const place = async (target, item) => {
    bot._client.write('block_place', {
      hand: 0, location: target.offset(0, -1, 0), direction: 1,
      cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
    })
    await until(() => bot.blockAt(target)?.name === item, label + ': did not place ' + item, fail)
  }
  bot.setQuickBarSlot(0)
  if (mineTarget !== 'stone') {
    await bot.creative.setInventorySlot(36, new Item(bot.registry.itemsByName[mineTarget].id, 1))
  }
  await place(state.first, mineTarget)
  if (mineTarget !== 'stone') {
    await bot.creative.setInventorySlot(36, new Item(bot.registry.itemsByName.stone.id, 16))
  }
  await place(state.second, 'stone')
  bot.setQuickBarSlot(2)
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

async function dig (server, state, target, status, expected, immediateStart = false) {
  const acks = state.acks
  acks.length = 0
  state.changed.length = 0
  // Submit an early Start+Stop in the same server inbox, without waiting a round trip.
  if (immediateStart) {
    state.bot._client.write('block_dig', { status: 0, location: target, face: 2, sequence: ++state.sequence })
  }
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

function damage (state, item) {
  if (state.legacy) return item?.nbtData?.value?.Damage?.value ?? 0
  return item?.components?.find(component => component.type === 'damage')?.data ?? 0
}

function toolSlotUpdates (state, slot) {
  const itemId = state.bot.registry.itemsByName[toolFor(state)].id
  return state.slots.filter(p => p.slot === slot && p.item?.itemId === itemId)
}

function inventoryCount (state, material) {
  return state.bot.inventory.items().filter(item => item.name === material)
    .reduce((sum, item) => sum + item.count, 0)
}

function itemsAtTarget (state, target) {
  const [x, y, z] = [target.x + 0.5, target.y + 0.125, target.z + 0.5]
  return state.drops.filter(p => p.x === x && p.y === y && p.z === z)
}

async function switchSlot (state, slot) {
  state.bot.setQuickBarSlot(slot)
  await sleep(120)
}

async function checkUntrusted (server, state) {
  const { bot, first } = state
  await switchSlot(state, 3)
  assert.equal(bot.heldItem?.name, toolFor(state), state.version + ': creative fixture did not inject tool')
  const before = state.slots.length
  await dig(server, state, first, 0)
  await sleep(highTierRock ? 200 : toolWaitMs)
  await dig(server, state, first, 2, mineTarget)
  assert.equal(itemsAtTarget(state, first).length, 0, 'Untrusted creative tool created a drop')
  assert.ok(state.slots.slice(before).every(p => damage(state, p.item) === 0),
    'Untrusted creative tool gained wear')
  await switchSlot(state, 2)
  assert.equal(bot.heldItem, null)
}

async function checkDefault (server, state) {
  state.bot.chat('/morecore test-pickaxe ' + toolFor(state))
  await until(() => state.messages.some(text => /pickaxe mining is disabled/i.test(text)),
    state.version + ': default should refuse fixture issuance', () => problem(server, state))
  assert.equal(toolSlotUpdates(state, 38).length, 0)
  assert.equal(state.bot.heldItem, null)
  await checkUntrusted(server, state)
  console.log(`PASS ${state.version}: default denies pickaxe fixture and normal client-supplied tool mining.`)
}

// End-to-end provenance: the output must debit the actual ore's collected
// coal, not a command-issued substitute or a client-claimed recipe result.
async function craftTorchFromMinedCoal (server, state) {
  const { bot } = state
  const label = state.version + ': '
  const wait = (ready, message) => until(ready, label + message, () => problem(server, state))
  let snapshot
  let serial = 0
  bot._client.on('window_items', packet => {
    if (packet.windowId === 0) snapshot = packet
  })
  let cursor
  if (state.legacy) bot._client.on('set_slot', packet => {
    if (packet.windowId === -1 && packet.slot === -1) cursor = packet.item
  })
  const acks = new Map()
  if (state.legacy) bot._client.on('transaction', packet => {
    if (packet.windowId === 0) acks.set(packet.action, packet.accepted)
  })
  const itemName = item => item?.itemCount
    ? bot.registry.items[item.itemId]?.name + ':' + item.itemCount
    : null
  assert.equal(inventoryCount(state, 'coal'), 1)
  assert.equal(inventoryCount(state, 'stick'), 0)
  assert.equal(inventoryCount(state, 'torch'), 0)
  bot.chat('/give @s minecraft:stick 2')
  await wait(() => inventoryCount(state, 'stick') === 2, 'issued sticks missing')
  bot._client.write('close_window', { windowId: 0 })
  await wait(() => snapshot, 'initial canonical inventory snapshot missing')
  const coalSlot = snapshot.items.findIndex((stack, index) => index >= 9 && index < 45 && itemName(stack) === 'coal:1')
  const stickSlot = snapshot.items.findIndex((stack, index) => index >= 9 && index < 45 && itemName(stack) === 'stick:2')
  assert.ok(coalSlot >= 9 && stickSlot >= 9, label + 'verified recipe sources missing')
  const click = async (slot, slots, carried) => {
    const before = snapshot
    const action = ++serial
    const base = { windowId: 0, slot, mouseButton: 0, mode: 0 }
    if (state.legacy) bot._client.write('window_click', { ...base, action, item: { present: false } })
    else bot._client.write('window_click', {
      ...base, stateId: before.stateId, changedSlots: [],
      cursorItem: state.version === '1.21.4' ? { itemCount: 0 } : undefined
    })
    await wait(() => snapshot !== before, 'missing canonical click snapshot for slot ' + slot)
    if (state.legacy) {
      await wait(() => acks.has(action), 'missing legacy click acknowledgement')
      assert.equal(acks.get(action), true, label + 'rejected canonical click at ' + slot)
    }
    await wait(() => itemName(state.legacy ? cursor : snapshot.carriedItem) === carried,
      'wrong canonical cursor after slot ' + slot)
    for (const [at, expected] of Object.entries(slots)) {
      assert.equal(itemName(snapshot.items[at]), expected, label + 'canonical slot ' + at)
    }
  }
  await click(coalSlot, { [coalSlot]: null }, 'coal:1')
  await click(1, { 0: null, 1: 'coal:1' }, null)
  await click(stickSlot, { [stickSlot]: null }, 'stick:2')
  await click(3, { 0: 'torch:4', 1: 'coal:1', 3: 'stick:2' }, null)
  await click(0, { 0: null, 1: null, 3: 'stick:1' }, 'torch:4')
  await click(coalSlot, { [coalSlot]: 'torch:4' }, null)
  await click(3, { 3: null }, 'stick:1')
  await click(stickSlot, { [stickSlot]: 'stick:1' }, null)
  assert.equal(inventoryCount(state, 'coal'), 0)
  assert.equal(inventoryCount(state, 'stick'), 1)
  assert.equal(inventoryCount(state, 'torch'), 4)
  console.log(`PASS ${state.version}: mined and collected coal was consumed exactly once to craft four torches, with one spare stick retained.`)
}

async function checkOptIn (server, state) {
  const { bot, first, second } = state
  const minedDrop = state.legacy && mineTarget === 'iron_ore' ? 'iron_ore' : canonicalMinedDrop
  const fail = () => problem(server, state)
  const toolSlot = 38 // Hotbar index 2, empty and selected by setup.
  const label = state.version + ': '
  await checkUntrusted(server, state)
  if (highTierRock || stoneTierStorage || ironTierTargets) {
    const wrongTool = ironTierTargets ? 'stone_pickaxe' : 'golden_pickaxe'
    await switchSlot(state, 4)
    bot.chat('/morecore test-pickaxe ' + wrongTool)
    await until(() => bot.heldItem?.name === wrongTool, label + 'wrong-tier fixture not received', fail)
    const wrongToolWrites = state.slots.length
    await dig(server, state, first, 0)
    if (stoneTierStorage || ironTierTargets) await sleep(toolWaitMs)
    await dig(server, state, first, 2, mineTarget)
    assert.equal(itemsAtTarget(state, first).length, 0, label + 'wrong tier dropped a block')
    assert.ok(state.slots.slice(wrongToolWrites).every(p => damage(state, p.item) === 0),
      label + 'wrong tier gained wear')
    await switchSlot(state, 2)
  }
  if (requestedTool !== toolFor(state)) {
    const before = state.slots.length
    state.bot.chat('/morecore test-pickaxe ' + requestedTool)
    await until(() => state.messages.some(text => /pickaxe supported by your client version/i.test(text)),
      label + 'incompatible tool was not explicitly rejected', fail)
    assert.equal(bot.heldItem, null)
    assert.equal(state.slots.slice(before).filter(packet => packet.slot === toolSlot).length, 0)
    console.log(`PASS ${state.version}: copper pickaxe denied without touching selected slot.`)
  }
  state.bot.chat('/morecore test-pickaxe ' + toolFor(state))
  await until(() => toolSlotUpdates(state, toolSlot).length && bot.heldItem?.name === toolFor(state),
    label + 'trusted test tool not received', fail)
  assert.equal(damage(state, toolSlotUpdates(state, toolSlot).at(-1).item), 0)

  const reachExhaustion = async (value, reply) => {
    const mark = state.messages.length
    bot.chat('/morecore test-vitals exhaust ' + value)
    await until(() => state.messages.slice(mark).some(msg => msg.includes(reply)),
      label + 'fixture could not arm exhaustion threshold', fail)
  }
  const healthMark = state.vitals.length
  if (testMiningExhaustion) {
    assert.deepEqual(state.vitals.at(-1), [20, 20, 5])
    await reachExhaustion(3.997, 'No visible vitals change.')
  }
  const beforeEarly = toolSlotUpdates(state, toolSlot).length
  await dig(server, state, first, 2, mineTarget, true)
  assert.equal(toolSlotUpdates(state, toolSlot).length, beforeEarly, label + 'early stop caused wear')
  assert.equal(itemsAtTarget(state, first).length, 0, label + 'early stop created a drop')

  if (testMiningExhaustion) assert.equal(state.vitals.length, healthMark, label + 'early finish charged food')

  await dig(server, state, first, 0)
  await sleep(toolWaitMs)
  assert.equal(bot.blockAt(first)?.name, mineTarget, label + 'target broke before Stop')
  await dig(server, state, first, 2, 'air')
  await until(() => itemsAtTarget(state, first).length > 0 &&
    toolSlotUpdates(state, toolSlot).some(p => damage(state, p.item) === 1),
  label + 'expected item spawn and authoritative tool damage packet', fail)
  const [spawn] = itemsAtTarget(state, first)
  const itemId = spawn.entityId
  const atTarget = () => state.stacks.filter(p => p.entityId === itemId).flatMap(p => p.metadata)
    .find(entry => entry.key === (state.legacy ? 7 : 8) &&
      entry.value?.itemId === bot.registry.itemsByName[minedDrop].id &&
      (copperOre ? [2, 3, 4, 5] : mineTarget === 'nether_gold_ore' ? [2, 3, 4, 5, 6] : mineTarget === 'lapis_ore' ? [4, 5, 6, 7, 8, 9] : mineTarget === 'redstone_ore' ? [4, 5] : [1]).includes(entry.value.itemCount))
  await until(atTarget, label + 'expected real matching item stack metadata', fail)
  const expectedLoot = atTarget().value.itemCount
  assert.equal(inventoryCount(state, minedDrop), 0, label + 'drop reached inventory before pickup')
  assert.equal(state.removals.filter(id => id === itemId).length, 0, label + 'item despawned before pickup')

  if (testMiningExhaustion) {
    await until(() => state.vitals.length > healthMark, label + 'committed harvest did not charge food', fail)
    assert.deepEqual(state.vitals.slice(healthMark), [[20, 20, 4]])
  }

  // Replaying the same target's stop must not recreate loot or charge a second durability point.
  await dig(server, state, first, 2)
  positionPacket(state, [first.x + 0.5, first.y, first.z + 0.5])
  await until(() => inventoryCount(state, minedDrop) === expectedLoot && state.removals.includes(itemId),
    label + 'picked-up block drop did not update inventory and disappear', fail)
  await sleep(130)
  assert.equal(bot.blockAt(second)?.name, 'stone', label + 'mining disturbed neighboring target')
  assert.equal(itemsAtTarget(state, first).length, 1, label + 'duplicate loot spawned')
  assert.equal(state.removals.filter(id => id === itemId).length, 1, label + 'duplicate removal')
  assert.equal(inventoryCount(state, minedDrop), expectedLoot, label + 'loot duplicated in inventory')
  if (testMiningExhaustion) {
    await reachExhaustion(3.994, 'No visible vitals change.')
    assert.deepEqual(state.vitals.slice(healthMark), [[20, 20, 4]], 'rejected replay charged food')
    await reachExhaustion(0.005, 'Vitals changed.')
    await until(() => state.vitals.length === healthMark + 2, label + 'second threshold not published', fail)
    assert.deepEqual(state.vitals.at(-1), [20, 20, 3])
    console.log(`PASS ${state.version}: only the committed pickaxe harvest charges the verified exhaustion increment.`)
  }
  const damages = toolSlotUpdates(state, toolSlot).map(p => damage(state, p.item))
  assert.deepEqual(damages, [0, 1], label + 'tool should wear exactly once')
  if (testCoalTorch) await craftTorchFromMinedCoal(server, state)
  console.log(`PASS ${state.version}: opt-in trusted pickaxe only, early stop neutral, ${mineTarget} → ${expectedLoot} ${minedDrop}; durability incremented once, pickup removes entity, replay is harmless.`)
}

async function check (label, enabled) {
  const server = await launch(label, enabled)
  const states = await Promise.all(profiles.map(profile => setup(server, profile)))
  await Promise.all(states.map(state => enabled ? checkOptIn(server, state) : checkDefault(server, state)))
  await stop(server, true)
}

try {
  const cases = ['default', 'opt-in'].filter(label => !process.env.MC_PICKAXE_MINING_CASE ||
    label === process.env.MC_PICKAXE_MINING_CASE)
  assert.ok(cases.length, 'Expected MC_PICKAXE_MINING_CASE=default or opt-in')
  await Promise.all(cases.map(label => check(label, label === 'opt-in')))
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
