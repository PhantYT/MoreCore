// Exercise opt-in crop soil placement and creative support edits with real loopback clients.
// Run: MC_PLAIN_CROP_SOIL_BINARY=/path/to/morecore node tools/bots/plain-crop-soil.mjs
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

const commonFlowers = process.env.MC_PLAIN_CROP_SOIL_FLOWER_FAMILIES === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-crop-soil-'))
const binary = process.env.MC_PLAIN_CROP_SOIL_BINARY
  ? resolve(process.env.MC_PLAIN_CROP_SOIL_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const caneColumnExhaustion = process.env.MC_PLAIN_CANE_COLUMN_EXHAUSTION === '1'
const caneColumn = caneColumnExhaustion || process.env.MC_PLAIN_SUGAR_CANE_COLUMN_HARVEST === '1'
const caneHarvest = caneColumn || process.env.MC_PLAIN_SUGAR_CANE_HARVEST === '1'
const caneGrowth = process.env.MC_PLAIN_SUGAR_CANE_GROWTH === '1'
const caneSupport = process.env.MC_PLAIN_CANE_SUPPORT_LOSS === '1'
const canePlanting = process.env.MC_PLAIN_SURVIVAL_CANE_PLANTING === '1'
const caneSpongeLoss = process.env.MC_PLAIN_CANE_LAST_SPONGE_DRAIN === '1'
const caneSlabDrainLoss = process.env.MC_PLAIN_CANE_LAST_SLAB_DRAIN === '1'
const caneFrostedLoss = process.env.MC_PLAIN_CANE_LAST_FROSTED_ICE === '1'
const caneLateral = process.env.MC_PLAIN_CANE_LAST_SOURCE === '1'
const cane = caneSpongeLoss || caneSlabDrainLoss || caneFrostedLoss || canePlanting || caneLateral || caneSupport || caneGrowth || caneHarvest || process.env.MC_PLAIN_CROP_SOIL_CANE === '1'
const floweringCactusLateralLoss = process.env.MC_PLAIN_FLOWERING_CACTUS_LATERAL_LOSS === '1'
const floweringCactusFloorLoss = process.env.MC_PLAIN_FLOWERING_CACTUS_FLOOR_LOSS === '1'
const cactusFlowerLoss = floweringCactusLateralLoss || floweringCactusFloorLoss || process.env.MC_PLAIN_CACTUS_FLOWER_SUPPORT_LOSS === '1'
const cactusPlanting = process.env.MC_PLAIN_SURVIVAL_CACTUS_PLANTING === '1'
const cactusGrowth = process.env.MC_PLAIN_CACTUS_GROWTH === '1'
const growth = caneGrowth || cactusGrowth
const cactusLateralSlab = process.env.MC_PLAIN_CACTUS_LATERAL_SLAB === '1'
const cactusLateral = cactusLateralSlab || process.env.MC_PLAIN_CACTUS_LATERAL_STONE === '1'
const cactus = cactusFlowerLoss || cactusPlanting || cactusGrowth || cactusLateral || process.env.MC_PLAIN_CROP_SOIL_CACTUS === '1'
assert.ok(!(cane && cactus) && !(caneGrowth && caneHarvest), 'choose only one special soil fixture')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `SoilActor${index}`, level: 3 },
  { version, index, name: `SoilViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\n' +
    (cane ? `flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:${caneSlabDrainLoss ? 'stone_slab[waterlogged=true]' : caneFrostedLoss ? 'frosted_ice[age=2]' : 'water'}"\n` : '') +
    (caneSlabDrainLoss ? 'experimental-empty-bucket-slab = true\n' : '') +
    (caneSpongeLoss ? 'experimental-sponge-source-pockets = true\n' : '') +
    (growth ? 'natural-crop-growth-chance-denominator = 1\n' : '') +
    (experimental ? (growth ? 'experimental-natural-crop-growth = true\n' : 'experimental-crop-soil = true\n') : '') +
    ((caneHarvest || canePlanting || cactusPlanting) ? 'experimental-ground-items = true\n' : '') +
    (canePlanting || cactusPlanting ? 'experimental-plain-inventory = true\nexperimental-plain-crafting = true\n' : '') +
    (canePlanting && experimental ? 'experimental-survival-cane-planting = true\n' : '') +
    (cactusPlanting && experimental ? 'experimental-survival-cactus-planting = true\n' : '') +
    ((caneHarvest && experimental) || caneColumn ? 'experimental-sugar-cane-harvest = true\n' : '') +
    (caneColumnExhaustion ? 'experimental-vitals = true\n' : '') +
    (caneColumn && experimental ? 'experimental-sugar-cane-column-harvest = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Crop soil fixture unexpectedly stopped') : undefined)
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
  const x = 15.5 + Number(actor.name.at(-1)) * 160
  const anchor = [x, 4, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mcsoil_${state.name}_${++state.fence}`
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
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === (caneSlabDrainLoss ? 'stone_slab' : caneFrostedLoss ? 'frosted_ice' : cane ? 'water' : 'grass_block'),
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 5, 4, 9.5])])
  const corner = new Vec3(Math.floor(x), 4, 7)
  const plots = [
    { good: corner, bad: corner.offset(1, 0, 0), soil: 'farmland', wrong: 'stone', item: 'wheat_seeds', crop: 'wheat' },
    { good: corner.offset(2, 0, 0), bad: corner.offset(3, 0, 0), soil: 'soul_sand', wrong: 'soul_soil', item: 'nether_wart', crop: 'nether_wart' },
    { good: corner.offset(0, 0, 1), bad: corner.offset(1, 0, 1), soil: 'dirt', wrong: 'stone', item: 'poppy', crop: 'poppy' },
    { good: corner.offset(2, 0, 1), bad: corner.offset(3, 0, 1), soil: 'coarse_dirt', wrong: 'stone', item: 'oak_sapling', crop: 'oak_sapling' },
    { good: corner.offset(0, 0, 2), bad: corner.offset(1, 0, 2), soil: 'soul_soil', wrong: 'stone', item: 'wither_rose', crop: 'wither_rose' },
    { good: corner.offset(-2, 0, 0), bad: corner.offset(-1, 0, 0), soil: 'farmland', wrong: 'stone', item: 'melon_seeds', crop: 'melon_stem' },
    { good: corner.offset(-2, 0, -1), bad: corner.offset(-1, 0, -1), soil: 'farmland', wrong: 'dirt', item: 'pumpkin_seeds', crop: 'pumpkin_stem' },
    { good: corner.offset(-2, 0, 1), bad: corner.offset(-1, 0, 1), soil: 'warped_nylium', wrong: 'soul_sand', item: 'crimson_roots', crop: 'crimson_roots' },
    { good: corner.offset(-2, 0, 2), bad: corner.offset(-1, 0, 2), soil: 'soul_soil', wrong: 'netherrack', item: 'warped_roots', crop: 'warped_roots' }
  ]
  const Item = prismarineItem(actor.bot.registry)
  const has = (pos, name) => [actor, viewer].every(state => state.bot.blockAt(pos)?.name === name)
  const place = (itemName, slot, support, direction = 1) => {
    const item = new Item(actor.bot.registry.itemsByName[itemName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    actor.bot._client.write('held_item_slot', { slotId: slot })
    actor.bot._client.write('block_place', {
      hand: 0, location: support, direction, cursorX: direction === 5 ? 1 : 0.5, cursorY: direction === 1 ? 1 : 0.5, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
  }
  const up = pos => pos.offset(0, 1, 0)
  async function prepareSoil (pos, name) {
    place(name, 0, pos.offset(0, -1, 0))
    await wait(() => has(pos, name), 'soil placement did not replicate: ' + name)
  }

  if (commonFlowers) {
    const names = ['blue_orchid', 'orange_tulip', 'lily_of_the_valley']
    const digs = async (location, message) => {
      actor.bot._client.write('held_item_slot', { slotId: 7 })
      actor.bot._client.write('block_dig', { status: 0, location, face: 1, sequence: ++actor.sequence })
      await wait(() => has(location, 'air'), message)
    }
    const good = corner
    const bad = corner.offset(1, 0, 0)
    const control = corner.offset(-1, 0, 0)
    await prepareSoil(control, 'stone')
    place('poppy', 1, control)
    await sendFence()
    await wait(() => has(up(control), enabled ? 'air' : 'poppy'), 'existing poppy soil control did not match opt-in')
    await prepareSoil(bad, 'stone')
    for (const name of names) {
      await prepareSoil(good, 'dirt')
      place(name, 1, good)
      await wait(() => has(up(good), name), `actual ${name} did not place on dirt`)
      place(name, 1, bad)
      await sendFence()
      if (name === names[0]) console.log(`CONTROL ${actor.version}: actual ${name} on dirt, same item used on stone; poppy control matched flag.`)
      await wait(() => has(up(bad), enabled ? 'air' : name) && has(bad, 'stone'),
        `wrong stone support accepted for ${name}`)
      await digs(good, 'actual Creative support break did not replicate')
      await sendFence()
      await wait(() => has(up(good), enabled ? 'air' : name), `dirt loss did not affect only ${name}`)
      assert.ok(has(up(control), enabled ? 'air' : 'poppy'), 'independent poppy control changed')
      if (!enabled) {
        await digs(up(good), 'could not retire floating flower from fixture')
        await digs(up(bad), 'could not retire permissive flower from fixture')
      }
    }
    console.log(`PASS ${actor.version}: exact short-flower placement and direct support loss (soil flag ${enabled}).`)
    return
  }

  if (!cactus && !cane) {
    // At x=15/16 this also exercises a loaded chunk seam.
    const backing = corner.offset(0, 0, -4)
    const pod = backing.offset(1, 0, 0)
    const unrelated = pod.offset(0, 0, 1)
    await prepareSoil(backing, 'jungle_log')
    await prepareSoil(unrelated, 'jungle_log')
    place('cocoa_beans', 1, backing, 5)
    await wait(() => has(pod, 'cocoa'), 'facing cocoa did not replicate')
    assert.ok([actor, viewer].every(state => state.bot.blockAt(pod)?.getProperties()?.facing === 'west'))
    const breakSupport = async location => {
      actor.bot._client.write('block_dig', { status: 0, location, face: 1, sequence: ++actor.sequence })
      await wait(() => has(location, 'air'), 'cocoa support did not break')
    }
    await breakSupport(unrelated)
    await sendFence()
    assert.ok(has(pod, 'cocoa'), 'unrelated log detached the cocoa')
    await breakSupport(backing)
    if (enabled) {
      await wait(() => has(pod, 'air'), 'cocoa remained after backing log was removed')
    } else {
      await sendFence()
      assert.ok(has(pod, 'cocoa'), 'disabled soil rule detached cocoa')
    }
    console.log(`PASS ${actor.version}: cocoa depends on its facing log across a loaded seam (soil flag ${enabled}).`)
  }

  if (cactusPlanting) {
    const good = corner
    const blocked = corner.offset(2, 0, 0)
    const stoneBase = blocked.offset(1, 0, 0)
    await prepareSoil(good, 'sand')
    await prepareSoil(blocked, 'red_sand')
    await prepareSoil(stoneBase, 'stone')
    place('stone', 0, stoneBase)
    await wait(() => has(up(stoneBase), 'stone'), 'actual lateral obstruction missing')
    const spawned = []
    const removed = []
    actor.bot._client.on('spawn_entity', packet => {
      if (packet.type === actor.bot.registry.entitiesByName.item.id) spawned.push(packet)
    })
    actor.bot._client.on('entity_destroy', packet => removed.push(...packet.entityIds))
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'Survival planting fixture mode missing')
    actor.bot.chat('/morecore test-item cactus 2')
    const exact = () => spawned.find(p => p.x === x + 2 && p.y === 4.125 && p.z === 5.5)
    await wait(exact, 'trusted cactus fixture missing')
    positionPacket(actor, [x + 2, 4, 5.5], true)
    const slot = () => actor.bot.inventory.slots.findIndex((item, index) =>
      index >= 36 && index < 45 && item?.name === 'cactus' && item.count === 2)
    await wait(() => slot() >= 0 && removed.includes(exact().entityId), 'did not physically pick up two cacti')
    const held = slot()
    actor.bot.setQuickBarSlot(held - 36)
    positionPacket(actor, anchor, true)
    await sendFence()
    const use = (location, sequence = ++actor.sequence) => actor.bot._client.write('block_place', {
      direction: 1, hand: 0, location, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence
    })
    use(blocked)
    await sendFence()
    if (!enabled) {
      assert.ok(has(up(blocked), 'cactus'), 'disabled option altered the permissive legacy placement')
      console.log(`PASS ${actor.version}: guarded cactus planting remains opt-in.`)
      return
    }
    assert.ok(has(up(blocked), 'air'), 'Survival cactus accepted a blocked lateral face')
    assert.equal(actor.bot.inventory.slots[held]?.count, 2, 'blocked placement spent cactus')
    positionPacket(viewer, [good.x + 0.5, good.y + 1, good.z + 0.5], true)
    await sendFence(viewer)
    use(good)
    await sendFence()
    assert.ok(has(up(good), 'air'), 'cactus was placed inside the observing player')
    assert.equal(actor.bot.inventory.slots[held]?.count, 2, 'overlap spent cactus')
    positionPacket(viewer, [x + 5, 4, 9.5], true)
    await sendFence(viewer)
    use(good)
    await wait(() => has(up(good), 'cactus') && actor.bot.inventory.slots[held]?.count === 1,
      'exact sand planting did not debit one cactus')
    use(good, actor.sequence)
    await sendFence()
    assert.equal(actor.bot.inventory.slots[held]?.count, 1, 'replay spent a second cactus')
    assert.ok(has(up(up(good)), 'air'), 'replay placed an unrequested cactus')
    console.log(`PASS ${actor.version}: real planting uses exactly one cactus, refuses a lateral block/occupant and replay.`)
    return
  }

  if (cactusFlowerLoss) {
    const floor = corner.offset(-2, 0, 0)
    const controlFloor = floor.offset(0, 0, 2)
    const stem = up(floor)
    const bloom = up(stem)
    const control = up(up(controlFloor))
    const neighbor = floor.offset(1, 0, 0)
    for (const soil of [floor, controlFloor]) {
      await prepareSoil(soil, 'sand')
      place('cactus', 1, soil)
      await wait(() => has(up(soil), 'cactus'), 'actual cactus did not place on sand')
    }
    const dig = async location => {
      actor.bot._client.write('held_item_slot', { slotId: 7 })
      actor.bot._client.write('block_dig', { status: 0, location, face: 1, sequence: ++actor.sequence })
      await wait(() => has(location, 'air'), 'actual support dig was not replicated')
    }
    if (!actor.bot.registry.itemsByName.cactus_flower) {
      await dig(stem)
      assert.ok(has(bloom, 'air') && has(up(controlFloor), 'cactus'))
      console.log(`PASS ${actor.version}: ordinary cactus breaks normally; later cactus flower unavailable.`)
      return
    }
    for (const mount of [stem, up(controlFloor)]) {
      place('cactus_flower', 2, mount)
      await wait(() => has(up(mount), 'cactus_flower'), 'actual flower did not place above cactus')
    }
    await prepareSoil(neighbor, 'stone')
    await dig(neighbor)
    await sendFence()
    assert.ok(has(bloom, 'cactus_flower') && has(control, 'cactus_flower'),
      'side terrain edit disturbed the native cactus flower')
    if (floweringCactusLateralLoss) {
      await prepareSoil(neighbor, 'stone')
      const blocker = up(neighbor)
      place('stone', 3, neighbor)
      await wait(() => has(blocker, 'stone'), 'actual lateral stone did not arrive beside flowering cactus')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual stone beside the stem of a short flowering cactus (flag ${enabled}).`)
      await wait(() => enabled ? has(stem, 'air') && has(bloom, 'air') :
        has(stem, 'cactus') && has(bloom, 'cactus_flower'), 'stone did not remove the whole same-level flowering cactus pair')
      assert.ok(has(floor, 'sand') && has(blocker, 'stone') && has(control, 'cactus_flower'))
      console.log(`PASS ${actor.version}: direct lateral obstruction affects only its exact flowering cactus pair (flag ${enabled}).`)
      return
    }
    if (floweringCactusFloorLoss) {
      console.log(`CONTROL ${actor.version}: an actual flowering single cactus rooted in the known sand being mined (flag ${enabled}).`)
      await dig(floor)
      await sendFence()
      await wait(() => enabled ? has(stem, 'air') && has(bloom, 'air') :
        has(stem, 'cactus') && has(bloom, 'cactus_flower'),
      'direct sand break did not remove the whole exact flowering cactus pair')
      assert.ok(has(controlFloor, 'sand') && has(up(controlFloor), 'cactus') && has(control, 'cactus_flower'))
      console.log(`PASS ${actor.version}: direct sand break only affects its exact rooted cactus pair (flag ${enabled}).`)
      return
    }
    console.log(`CONTROL ${actor.version}: actual cactus flower above known directly breakable cactus (flag ${enabled}).`)
    await dig(stem)
    await sendFence()
    await wait(() => has(bloom, enabled ? 'air' : 'cactus_flower'),
      'direct cactus break did not remove only its known cactus flower')
    assert.ok(has(floor, 'sand') && has(control, 'cactus_flower'))
    console.log(`PASS ${actor.version}: direct cactus support loss affects only its exact flower (flag ${enabled}).`)
    return
  }
  if (cactusLateral) {
    const base = corner.offset(-2, 0, 0)
    const independent = base.offset(0, 0, 2)
    const stoneBase = base.offset(1, 0, 0)
    const blocker = up(stoneBase)
    for (const [soil, name] of [[base, 'sand'], [independent, 'red_sand']]) {
      await prepareSoil(soil, name)
      place('cactus', 1, soil)
      await wait(() => has(up(soil), 'cactus'), 'exact single cactus did not place')
    }
    await prepareSoil(stoneBase, 'stone')
    await sendFence()
    assert.ok(has(up(base), 'cactus') && has(up(independent), 'cactus'),
      'a lower diagonal stone affected a cactus')
    if (cactusLateralSlab) {
      place('stone_button', 0, stoneBase)
      await wait(() => has(blocker, 'stone_button'), 'native thin stone button did not attach')
      await sendFence()
      assert.ok(has(up(base), 'cactus'), 'known non-solid lateral button changed the cactus')
      actor.bot._client.write('held_item_slot', { slotId: 7 })
      actor.bot._client.write('block_dig', { status: 0, location: blocker, face: 1, sequence: ++actor.sequence })
      await wait(() => has(blocker, 'air'), 'native lateral stone button did not break')
      place('stone_slab', 0, stoneBase)
      await wait(() => has(blocker, 'stone_slab') && [actor, viewer].every(state =>
        state.bot.blockAt(blocker)?.getProperties()?.type === 'bottom'), 'real lateral lower slab did not appear')
      console.log(`CONTROL ${actor.version}: actual lower stone slab placed next to cactus after thin stone-button control.`)
    } else {
      place('stone', 0, stoneBase)
      await wait(() => has(blocker, 'stone'), 'actual lateral stone placement did not replicate')
      console.log(`CONTROL ${actor.version}: actual same-height stone placed beside a known isolated cactus.`)
    }
    await sendFence()
    await wait(() => has(up(base), enabled ? 'air' : 'cactus'), 'exact lateral stone shape did not remove the isolated cactus')
    assert.ok(has(base, 'sand') && has(up(independent), 'cactus') && has(independent, 'red_sand'),
      'lateral placement changed the floor or independent cactus')
    console.log(`PASS ${actor.version}: lateral stone shape changes only the exposed cactus (soil opt-in ${enabled}).`)
    return
  }
  if (cactusGrowth) {
    const good = corner
    const rootPos = up(good)
    const second = up(rootPos)
    const third = up(second)
    const capSide = second.offset(1, 0, 0)
    const wrong = good.offset(-2, 0, 0)
    const covered = good.offset(0, 0, 2)
    const capTop = up(up(covered))
    const both = [actor, viewer]
    const age = (state, pos) => Number(state.bot.blockAt(pos)?.getProperties()?.age)
    const atAge = (pos, value) => both.every(state => age(state, pos) === value)
    const write = async (pos, name) => {
      actor.bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} ${name}`)
      await wait(() => has(pos, name), `cactus fixture did not set ${name} at ${pos}`)
    }
    await write(capSide, 'stone')
    await write(capTop, 'stone')
    const histories = both.map(state => {
      const changes = [[], []]
      state.bot.on('blockUpdate', (old, next) => {
        if (old?.name !== 'cactus' || next?.name !== 'cactus') return
        const index = [rootPos, second].findIndex(pos => pos.equals(next.position))
        const before = Number(old.getProperties()?.age)
        const after = Number(next.getProperties()?.age)
        if (index >= 0 && before !== after) changes[index].push([before, after])
      })
      return changes
    })
    for (const [soil, name] of [[good, 'red_sand'], [wrong, 'dirt'], [covered, 'sand']]) {
      await prepareSoil(soil, name)
      place('cactus', 1, soil)
      await wait(() => has(up(soil), 'cactus'), 'cactus fixture could not be placed')
    }
    if (enabled) {
      await wait(() => atAge(rootPos, 15), 'root did not age while the future segment was blocked')
      assert.ok(has(second, 'air') && has(capSide, 'stone'))
      positionPacket(viewer, [x, second.y, second.z + 0.5], false)
      await sendFence(viewer)
      await write(capSide, 'air')
      await sleep(600)
      assert.ok(has(second, 'air') && atAge(rootPos, 15), 'mature cactus grew inside a live player')
      positionPacket(viewer, [x + 5, 4, 9.5], true)
      await sendFence(viewer)
      await wait(() => has(third, 'cactus') && atAge(second, 0), 'cactus did not grow when blocking player walked away', 15_000)
      const stages = [...Array.from({ length: 15 }, (_, i) => [i, i + 1]), [15, 0]]
      for (const history of histories) assert.deepEqual(history, [stages, stages])
    } else {
      await write(capSide, 'air')
      await sleep(1800)
      assert.ok(has(second, 'air') && has(third, 'air'))
      for (const history of histories) assert.deepEqual(history, [[], []])
    }
    await sleep(850)
    assert.ok(atAge(rootPos, 0) && has(up(third), 'air'))
    assert.ok(atAge(up(wrong), 0) && atAge(up(covered), 0))
    if (enabled) assert.ok(atAge(third, 0), 'three-high cactus should not age')
    console.log(`PASS ${actor.version}: natural cactus growth ${enabled ? 'ages, respects obstruction and a live player and tops out at three' : 'defaults off'}; wrong soil and overhead block remain unchanged.`)
    return
  }

  if (cactus) {
    const good = corner
    const blocked = corner.offset(2, 0, 0)
    const wrong = corner.offset(1, 0, 1)
    const side = blocked.offset(1, 0, 0)
    await prepareSoil(good, 'sand')
    await prepareSoil(blocked, 'red_sand')
    await prepareSoil(wrong, 'dirt')
    await prepareSoil(side, 'stone')
    place('stone', 0, side)
    await wait(() => has(up(side), 'stone'), 'cactus obstruction missing')
    place('cactus', 1, good)
    await wait(() => has(up(good), 'cactus'), 'clear cactus could not be placed')
    place('cactus', 1, up(good))
    await wait(() => has(up(up(good)), 'cactus'), 'clear cactus could not stack')
    for (const soil of [blocked, wrong]) {
      place('cactus', 1, soil)
      if (enabled) {
        await sendFence()
        assert.ok(has(up(soil), 'air'), 'cactus accepted wrong soil or solid side')
      } else {
        await wait(() => has(up(soil), 'cactus'), 'disabled soil rule altered permissive cactus')
      }
    }
    const spare = corner.offset(-2, 0, 0)
    await prepareSoil(spare, 'red_sand')
    place('cactus', 1, spare)
    await wait(() => has(up(spare), 'cactus'), 'independent cactus missing')
    const dig = async location => {
      actor.bot._client.write('block_dig', { status: 0, location, face: 1, sequence: ++actor.sequence })
      await wait(() => has(location, 'air'), 'direct support break did not replicate')
    }
    await dig(up(good))
    if (enabled) {
      await wait(() => has(up(up(good)), 'air'), 'upper cactus remained after lower cactus was broken')
      place('cactus', 1, good)
      await wait(() => has(up(good), 'cactus'), 'cactus could not be replanted')
      await dig(good)
      await wait(() => has(up(good), 'air'), 'cactus remained after sand was broken')
    } else {
      await sendFence()
      assert.ok(has(up(up(good)), 'cactus'), 'disabled soil rule detached cactus')
    }
    assert.ok(has(up(spare), 'cactus'), 'unrelated cactus detached')
    console.log(`PASS ${actor.version}: cactus placement, stacking and direct support loss (soil flag ${enabled}).`)
    return
  }

  if (caneSpongeLoss) {
    const soil = corner.offset(-1, -1, 0)
    const west = soil.offset(-1, 0, 0)
    const north = soil.offset(0, 0, -1)
    const sponge = west.offset(0, 0, -1)
    const root = up(soil)
    const tip = up(root)
    const walls = [
      soil.offset(1, 0, 0), soil.offset(0, 0, 1),
      west.offset(-1, 0, 0), west.offset(0, 0, 1),
      north.offset(1, 0, 0), north.offset(0, 0, -1),
      sponge.offset(-1, 0, 0), sponge.offset(0, 0, -1)
    ]
    await prepareSoil(soil, 'sand')
    for (const wall of walls) await prepareSoil(wall, 'stone')
    assert.ok([west, north, sponge].every(pos => has(pos, 'water')))
    place('sugar_cane', 1, soil)
    await wait(() => has(root, 'sugar_cane'), 'actual cane did not root beside the sealed sponge pocket')
    place('sugar_cane', 1, root)
    await wait(() => has(tip, 'sugar_cane'), 'actual cane tip did not stack')
    place('sponge', 2, sponge.offset(0, -1, 0))
    await wait(() => has(sponge, 'wet_sponge') && has(west, 'air') && has(north, 'air'),
      'actual placed sponge did not absorb both free sources of the sealed pocket')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual sponge removed both adjoining cane sources together (soil flag ${enabled}).`)
    await wait(() => [root, tip].every(pos => has(pos, enabled ? 'air' : 'sugar_cane')),
      'last adjacent soaked free sources did not retire the known dry column')
    assert.ok(has(soil, 'sand') && walls.every(pos => has(pos, 'stone')))
    console.log(`PASS ${actor.version}: admitted sponge removes both sources and exact cane according to soil flag (${enabled}).`)
    return
  }
  if (caneSlabDrainLoss) {
    const soil = corner.offset(-1, -1, 0)
    const west = soil.offset(-1, 0, 0)
    const east = soil.offset(1, 0, 0)
    const shores = [soil.offset(0, 0, -1), soil.offset(0, 0, 1)]
    const root = up(soil)
    const tip = up(root)
    const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
    const wet = (pos, expected) => has(pos, 'stone_slab') && [actor, viewer].every(state => {
      const props = state.bot.blockAt(pos)?.getProperties()
      return props?.type === 'bottom' && String(props?.waterlogged) === String(expected)
    })
    for (const pos of [soil, ...shores]) {
      select(7)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => has(pos, 'water'), 'actual wet slab break did not leave its source')
      await prepareSoil(pos, pos === soil ? 'sand' : 'stone')
    }
    assert.ok(wet(west, true) && wet(east, true))
    place('sugar_cane', 1, soil)
    await wait(() => has(root, 'sugar_cane'), 'actual cane did not root beside wet slabs')
    place('sugar_cane', 1, root)
    await wait(() => has(tip, 'sugar_cane'), 'actual cane tip did not stack')
    const bucket = new Item(actor.bot.registry.itemsByName.bucket.id, 1)
    actor.bot.inventory.updateSlot(38, bucket)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(bucket) })
    select(2)
    const drain = async pos => {
      const eyeColumn = [pos.x + 0.5, 6, pos.z + 0.5]
      const previous = actor.positions
      actor.bot.chat('/tp ' + eyeColumn.join(' '))
      await wait(() => actor.positions > previous && equal(actor.position, eyeColumn), 'bucket column teleport did not arrive')
      positionPacket(actor, eyeColumn, false)
      await sendFence()
      const flags = actor.legacy ? { onGround: false } :
        { flags: { onGround: false, hasHorizontalCollision: false } }
      actor.bot._client.write('look', { yaw: 0, pitch: 90, ...flags })
      actor.bot._client.write('use_item', { hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 } })
      await wait(() => wet(pos, false), 'real empty bucket did not drain exact adjacent bottom slab')
    }
    await drain(west)
    await sendFence()
    assert.ok(has(root, 'sugar_cane') && has(tip, 'sugar_cane') && wet(east, true),
      'the first slab drainage improperly changed the cane')
    await drain(east)
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual empty bucket drained the last adjacent wet stone slab (soil flag ${enabled}).`)
    await wait(() => [root, tip].every(pos => has(pos, enabled ? 'air' : 'sugar_cane')),
      'last adjacent drained stone slab did not retire the known dry column')
    assert.ok(has(soil, 'sand') && shores.every(pos => has(pos, 'stone')) && wet(west, false) && wet(east, false))
    console.log(`PASS ${actor.version}: last admissible bucket drain only affects the exact cane column (soil flag ${enabled}).`)
    return
  }
  if (caneFrostedLoss) {
    const soil = corner.offset(-1, -1, 0)
    const neighbors = [soil.offset(-1, 0, 0), soil.offset(1, 0, 0), soil.offset(0, 0, -1), soil.offset(0, 0, 1)]
    const [west, east, north, south] = neighbors
    const root = up(soil)
    const tip = up(root)
    const dig = async location => {
      actor.bot._client.write('held_item_slot', { slotId: 7 })
      actor.bot._client.write('block_dig', { status: 0, location, face: 1, sequence: ++actor.sequence })
      await wait(() => has(location, 'air'), 'actual frosted ice was not broken to air')
    }
    for (const pos of [soil, north, south]) await dig(pos)
    await prepareSoil(soil, 'sand')
    assert.ok(has(west, 'frosted_ice') && has(east, 'frosted_ice'))
    place('sugar_cane', 1, soil)
    await wait(() => has(root, 'sugar_cane'), 'actual cane did not root beside frosted ice')
    place('sugar_cane', 1, root)
    await wait(() => has(tip, 'sugar_cane'), 'actual cane tip did not stack')
    await dig(west)
    await sendFence()
    assert.ok(has(root, 'sugar_cane') && has(tip, 'sugar_cane') && has(east, 'frosted_ice'),
      'the first ice break improperly changed the cane')
    await dig(east)
    await sendFence()
    console.log(`CONTROL ${actor.version}: direct Creative break of last actual adjacent frosted ice (flag ${enabled}).`)
    await wait(() => [root, tip].every(pos => has(pos, enabled ? 'air' : 'sugar_cane')),
      'last adjacent frosted ice did not retire the exact known dry column')
    assert.ok(has(soil, 'sand') && neighbors.every(pos => has(pos, 'air')), 'known soil or shore was rewritten')
    console.log(`PASS ${actor.version}: first ice loss is ignored and last loss clears the exact cane column (flag ${enabled}).`)
    return
  }
  if (caneLateral) {
    const soil = corner.offset(-1, -1, 0)
    const west = soil.offset(-1, 0, 0)
    const east = soil.offset(1, 0, 0)
    const drySides = [soil.offset(0, 0, -1), soil.offset(0, 0, 1)]
    const root = up(soil)
    const tip = up(root)
    const farSource = soil.offset(-2, 0, -1)
    await prepareSoil(soil, 'sand')
    for (const side of drySides) await prepareSoil(side, 'stone')
    assert.ok([west, east, farSource].every(pos => has(pos, 'water')), 'fixture lacked original sources')
    place('sugar_cane', 1, soil)
    await wait(() => has(root, 'sugar_cane'), 'native cane placement on wet sand did not replicate')
    place('sugar_cane', 1, root)
    await wait(() => has(tip, 'sugar_cane'), 'native short cane column did not stack')
    await prepareSoil(farSource, 'stone')
    await sendFence()
    assert.ok(has(root, 'sugar_cane') && has(tip, 'sugar_cane'), 'nonadjacent stone disturbed the cane')
    await prepareSoil(west, 'stone')
    await sendFence()
    assert.ok(has(east, 'water') && has(root, 'sugar_cane') && has(tip, 'sugar_cane'),
      'replacing only the first source disturbed the cane')
    await prepareSoil(east, 'stone')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual last adjacent source replaced with stone under a loaded two-high cane column.`)
    await wait(() => [root, tip].every(pos => has(pos, enabled ? 'air' : 'sugar_cane')),
      'last lateral water replacement left unsupported cane')
    assert.ok(has(soil, 'sand') && [west, east, ...drySides].every(pos => has(pos, 'stone')),
      'cane rule incorrectly edited the known remaining soil or shore')
    console.log(`PASS ${actor.version}: last direct cane source loss after real Creative stone placement (flag ${enabled}).`)
    return
  }

  if (cane) {
    const wet = new Vec3(Math.floor(x), 3, 7)
    const dry = wet.offset(2, 0, 1)
    const wrong = wet.offset(0, 0, -1)
    const sides = [[-1, 0], [1, 0], [0, -1], [0, 1]]
    for (const [dx, dz] of sides) await prepareSoil(dry.offset(dx, 0, dz), 'stone')
    await prepareSoil(wet, 'sand')
    await prepareSoil(dry, 'red_sand')
    await prepareSoil(wrong, 'stone')
    assert.ok(has(wet.offset(1, 0, 0), 'water'), 'seam neighbor was not wet')
    if (canePlanting) {
      const spawned = []
      const removed = []
      actor.bot._client.on('spawn_entity', packet => {
        if (packet.type === actor.bot.registry.entitiesByName.item.id) spawned.push(packet)
      })
      actor.bot._client.on('entity_destroy', packet => removed.push(...packet.entityIds))
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'Survival planting fixture mode missing')
      positionPacket(actor, [wet.x - 1.5, 4, wet.z + 0.5], true)
      await sendFence()
      actor.bot.chat('/morecore test-item sugar_cane 2')
      const exact = () => spawned.find(p => p.x === wet.x + 0.5 && p.y === 4.125 && p.z === wet.z + 0.5)
      await wait(exact, 'trusted sugar cane fixture missing')
      positionPacket(actor, [wet.x + 0.5, 4, wet.z + 0.5], true)
      const slot = () => actor.bot.inventory.slots.findIndex((item, index) =>
        index >= 36 && index < 45 && item?.name === 'sugar_cane' && item.count === 2)
      await wait(() => slot() >= 0 && removed.includes(exact().entityId), 'did not pick up two genuine canes')
      const held = slot()
      actor.bot.setQuickBarSlot(held - 36)
      positionPacket(actor, anchor, true)
      await sendFence()
      const use = (location, sequence = ++actor.sequence) => actor.bot._client.write('block_place', {
        direction: 1, hand: 0, location, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence
      })
      use(dry)
      await sendFence()
      if (!enabled) {
        assert.ok(has(up(dry), 'sugar_cane'), 'default no longer permits its previous dry case')
        console.log(`PASS ${actor.version}: Survival cane planting validation remains opt-in.`)
        return
      }
      assert.ok(has(up(dry), 'air'), 'Survival cane accepted dry substrate')
      assert.equal(actor.bot.inventory.slots[held]?.count, 2, 'rejecting dry ground spent cane')
      use(wet)
      await wait(() => has(up(wet), 'sugar_cane') && actor.bot.inventory.slots[held]?.count === 1,
        'real wet seam planting did not debit exactly one cane')
      use(wet, actor.sequence)
      await sendFence()
      assert.equal(actor.bot.inventory.slots[held]?.count, 1, 'repeating an occupied planting spent a second cane')
      assert.ok(has(up(up(wet)), 'air'), 'replay placed an unrequested upper cane')
      console.log(`PASS ${actor.version}: actual wet seam planting consumes one cane, rejects dry support, and rejects replay.`)
      return
    }
    if (caneGrowth) {
      const covered = wet.offset(-2, 0, 0)
      await prepareSoil(covered, 'sand')
      const cap = up(up(covered))
      actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} stone`)
      await wait(() => has(cap, 'stone'), 'roof immediately above cane is missing')
      const rootPos = up(wet)
      const second = up(rootPos)
      const third = up(second)
      const both = [actor, viewer]
      const age = (state, pos) => Number(state.bot.blockAt(pos)?.getProperties()?.age)
      const atAge = (pos, value) => both.every(state => age(state, pos) === value)
      const histories = both.map(state => {
        const changes = [[], []]
        state.bot.on('blockUpdate', (old, next) => {
          if (old?.name !== 'sugar_cane' || next?.name !== 'sugar_cane') return
          const index = [rootPos, second].findIndex(pos => pos.equals(next.position))
          const before = Number(old.getProperties()?.age)
          const after = Number(next.getProperties()?.age)
          if (index >= 0 && before !== after) changes[index].push([before, after])
        })
        return changes
      })
      for (const soil of [wet, dry, wrong, covered]) {
        place('sugar_cane', 1, soil)
        await wait(() => has(up(soil), 'sugar_cane'), 'cane fixture could not be placed')
      }
      if (enabled) {
        await wait(() => has(third, 'sugar_cane') && atAge(second, 0), 'cane did not naturally reach three', 15_000)
        const stages = [...Array.from({ length: 15 }, (_, i) => [i, i + 1]), [15, 0]]
        for (const history of histories) assert.deepEqual(history, [stages, stages])
      } else {
        await sleep(1800)
        assert.ok(has(second, 'air') && has(third, 'air'))
        for (const history of histories) assert.deepEqual(history, [[], []])
      }
      await sleep(900)
      assert.ok(atAge(rootPos, 0) && has(up(third), 'air'))
      for (const soil of [dry, wrong, covered]) {
        assert.ok(atAge(up(soil), 0), `blocked cane aged at ${soil}`)
      }
      if (enabled) assert.ok(atAge(third, 0), 'the three-high tip should not age')
      console.log(`PASS ${actor.version}: natural cane growth ${enabled ? 'ages, resets and tops out at three' : 'defaults off'}; dry, invalid and blocked roots remain unchanged.`)
      return
    }
    place('sugar_cane', 1, wet)
    await wait(() => has(up(wet), 'sugar_cane'), 'cane could not use wet sand across chunk seam')
    place('sugar_cane', 1, up(wet))
    await wait(() => has(up(up(wet)), 'sugar_cane'), 'cane could not stack')
    for (const soil of [dry, wrong]) {
      place('sugar_cane', 1, soil)
      if (enabled) {
        await sendFence()
        assert.ok(has(up(soil), 'air'), 'cane accepted dry or wrong soil')
      } else {
        await wait(() => has(up(soil), 'sugar_cane'), 'disabled soil rule altered permissive cane')
      }
    }
    if (caneSupport) {
      const third = wet.offset(0, 3, 0)
      place('sugar_cane', 1, wet.offset(0, 2, 0))
      await wait(() => has(third, 'sugar_cane'), 'third cane segment did not load')
      actor.bot._client.write('block_dig', { status: 0, location: wet, face: 1, sequence: ++actor.sequence })
      await wait(() => has(wet, 'air'), 'cane substrate break did not replicate')
      const expected = enabled ? 'air' : 'sugar_cane'
      await wait(() => [1, 2, 3].every(dy => has(wet.offset(0, dy, 0), expected)), 'cane column did not follow support gate')
      assert.ok(has(wet.offset(1, 0, 0), 'water'), 'cane collapse changed neighboring water')
      console.log(`PASS ${actor.version}: direct sand loss handles all three exposed cane segments (soil flag ${enabled}).`)
      return
    }
    if (caneColumn) {
      // Three legitimate placed segments plus a second three-segment column and a
      // four-segment control. The control confirms bounded admission, not a crop cap.
      const second = wet.offset(-3, 0, 0)
      const tall = wet.offset(-6, 0, 0)
      for (const [soil, existing, wanted] of [[wet, 2, 3], [second, 0, 3], [tall, 0, 4]]) {
        positionPacket(actor, [soil.x + 0.5, 4, soil.z - 1.5], true)
        await sendFence()
        if (!existing) await prepareSoil(soil, 'sand')
        for (let height = existing; height < wanted; height++) {
          const support = soil.offset(0, height, 0)
          place('sugar_cane', 1, support)
          await wait(() => has(up(support), 'sugar_cane'), 'column segment did not load')
        }
      }
      const recordings = [actor, viewer].map(state => {
        const ids = new Map()
        const stacks = new Map()
        state.bot._client.on('spawn_entity', packet => {
          if (packet.type === state.bot.registry.entitiesByName.item.id) {
            ids.set(packet.entityId, [Math.floor(packet.x), Math.floor(packet.z)])
          }
        })
        state.bot._client.on('entity_metadata', packet => {
          const key = state.legacy ? 7 : 8
          const stack = packet.metadata.find(entry => entry.key === key && entry.value?.itemCount)?.value
          if (stack) stacks.set(packet.entityId, [state.bot.registry.items[stack.itemId]?.name, stack.itemCount])
        })
        return { ids, stacks }
      })
      const lootIds = ({ ids }, soil) => [...ids].filter(([, [x, z]]) =>
        x === soil.x && z === soil.z).map(([id]) => id)
      const dig = (location, sequence = ++actor.sequence) => actor.bot._client.write('block_dig', {
        status: 0, location, face: 2, sequence
      })
      const count = () => actor.bot.inventory.items().filter(item => item.name === 'sugar_cane')
        .reduce((sum, item) => sum + item.count, 0)
      const stage = async soil => {
        positionPacket(actor, [soil.x + 0.5, 4, soil.z - 1.5], true)
        await sendFence()
      }
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'could not test column harvest in Survival')
      actor.bot._client.write('held_item_slot', { slotId: 8 })
      const trackedVitals = []
      const arm = async amount => {
        const before = actor.messages.length
        actor.bot.chat('/morecore test-vitals exhaust ' + amount)
        await wait(() => actor.messages.slice(before).some(text => text.includes('No visible vitals change.')),
          'could not seed exact pending harvest exhaustion')
      }
      if (caneColumnExhaustion) {
        actor.bot._client.on('update_health', packet => trackedVitals.push([packet.health, packet.food, packet.foodSaturation]))
        await arm(3.991)
      }
      await stage(tall)
      dig(up(tall))
      await sendFence()
      assert.ok([1, 2, 3, 4].every(n => has(tall.offset(0, n, 0), 'sugar_cane')) &&
        recordings.every(observer => lootIds(observer, tall).length === 0),
      'unsupported tall harvest changed blocks or released items')
      if (caneColumnExhaustion) assert.deepEqual(trackedVitals, [], 'refused tall harvest cost saturation')
      for (const [soil, first, amount] of [[wet, 2, 2], [second, 1, 3]]) {
        await stage(soil)
        const start = soil.offset(0, first, 0)
        const before = count()
        const sequence = ++actor.sequence
        dig(start, sequence)
        if (!enabled) {
          await sendFence()
          assert.ok([1, 2, 3].every(n => has(soil.offset(0, n, 0), 'sugar_cane')) &&
            recordings.every(observer => lootIds(observer, soil).length === 0),
          'tip-only mode unexpectedly removed a supporting column')
          continue
        }
        await wait(() => Array.from({ length: amount }, (_, n) => start.offset(0, n, 0)).every(cell => has(cell, 'air')) &&
          recordings.every(record => lootIds(record, soil).length === amount &&
            lootIds(record, soil).every(id => record.stacks.has(id))),
        'known exposed column did not collapse with one real stack per removed segment')
        for (const record of recordings) {
          for (const id of lootIds(record, soil)) assert.deepEqual(record.stacks.get(id), ['sugar_cane', 1])
        }
        assert.deepEqual(new Set(lootIds(recordings[0], soil)), new Set(lootIds(recordings[1], soil)))
        assert.ok(has(soil, 'sand') && (first === 1 || has(up(soil), 'sugar_cane')), 'harvest changed support below the click')
        dig(start, sequence)
        await sendFence()
        assert.ok(recordings.every(record => lootIds(record, soil).length === amount), 'repeat dig produced extra ground items')
        positionPacket(actor, [soil.x + 0.375, start.y + 0.125, soil.z + 0.5], true)
        await wait(() => count() === before + amount, 'column items were not collected exactly once')
        if (caneColumnExhaustion) {
          if (first === 2) {
            assert.deepEqual(trackedVitals, [], 'two released segments charged more than one direct harvest')
          } else {
            await wait(() => trackedVitals.length > 0, 'two direct harvests did not charge saturation')
            assert.deepEqual(trackedVitals, [[20, 20, 4]], 'repeat or cascade spent extra saturation')
          }
        }
      }
      if (caneColumnExhaustion) {
        if (enabled) {
          await arm(3.995)
          assert.deepEqual(trackedVitals, [[20, 20, 4]], 'cascade left excess hidden exhaustion')
          actor.bot.chat('/morecore test-vitals exhaust 0.005')
          await wait(() => trackedVitals.length === 2, 'expected residual exhaustion did not cross the marker')
          assert.deepEqual(trackedVitals, [[20, 20, 4], [20, 20, 3]])
        } else {
          assert.deepEqual(trackedVitals, [], 'disabled column path cost saturation')
        }
        console.log(`PASS ${actor.version}: direct cane harvest exhaustion is ${enabled ? 'charged once, not for cascading drops or replay' : 'inert with column mode disabled'}.`)
      }
      console.log(`PASS ${actor.version}: bounded cane column harvest ${enabled ? 'breaks middle/base, preserves supported cane and yields one collectible item per segment' : 'stays tip-only'}.`)
      return
    }
    if (caneHarvest) {
      const lower = up(wet)
      const tip = up(lower)
      const recordings = new Map()
      for (const state of [actor, viewer]) {
        const ids = new Set()
        const stacks = new Map()
        recordings.set(state, { ids, stacks })
        state.bot._client.on('spawn_entity', packet => {
          if (packet.type === state.bot.registry.entitiesByName.item.id &&
              Math.abs(packet.x - tip.x - 0.375) <= 0.125 &&
              Math.abs(packet.z - tip.z - 0.5) <= 0.125 && Math.abs(packet.y - tip.y) <= 0.75) {
            ids.add(packet.entityId)
          }
        })
        state.bot._client.on('entity_metadata', packet => {
          const key = state.legacy ? 7 : 8
          const stack = packet.metadata.find(entry => entry.key === key && entry.value?.itemCount)?.value
          if (stack) stacks.set(packet.entityId, [state.bot.registry.items[stack.itemId]?.name, stack.itemCount])
        })
      }
      const dig = location => actor.bot._client.write('block_dig', {
        status: 0, location, face: 2, sequence: ++actor.sequence
      })
      const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
      const count = () => actor.bot.inventory.items().filter(item => item.name === 'sugar_cane')
        .reduce((sum, item) => sum + item.count, 0)
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival for harvesting')
      select(1) // the Creative-provided cane cannot act as a bare hand
      await sendFence()
      dig(tip)
      await sendFence()
      assert.ok(has(tip, 'sugar_cane'), 'held item entered the bare-hand cane path')
      select(8)
      await sendFence()
      dig(lower)
      await sendFence()
      assert.ok(has(lower, 'sugar_cane') && has(tip, 'sugar_cane'), 'lower cane was not preserved')
      assert.ok([...recordings.values()].every(({ ids }) => ids.size === 0))
      const before = count()
      dig(tip)
      if (enabled) {
        await wait(() => has(tip, 'air') && [...recordings.values()].every(({ ids, stacks }) =>
          ids.size === 1 && stacks.has([...ids][0])),
        'tip was not removed with exactly one observed ground entity')
        for (const { ids, stacks } of recordings.values()) {
          assert.deepEqual(stacks.get([...ids][0]), ['sugar_cane', 1])
        }
        assert.ok(has(lower, 'sugar_cane') && has(wet, 'sand'), 'harvest disturbed lower cane or sand')
        assert.equal(count(), before, 'drop was picked up outside the pickup range')
        positionPacket(actor, [tip.x + 0.375, tip.y, tip.z + 0.5], true)
        await wait(() => count() === before + 1, 'picked-up cane was not added exactly once')
        await sendFence()
        assert.equal(count(), before + 1)
      } else {
        await sendFence()
        assert.ok(has(tip, 'sugar_cane'), 'cane harvest unexpectedly enabled by default')
        assert.ok([...recordings.values()].every(({ ids }) => ids.size === 0))
        assert.equal(count(), before)
      }
      console.log(`PASS ${actor.version}: bounded cane harvest and exact pickup (harvest flag ${enabled}).`)
    }
    console.log(`PASS ${actor.version}: wet cane base, stacking, dry/wrong soil behavior (soil flag ${enabled}).`)
    return
  }

  for (const { good, bad, soil, wrong } of plots) {
    await prepareSoil(good, soil)
    await prepareSoil(bad, wrong)
  }
  for (const { good, bad, soil, wrong, item, crop } of plots) {
    place(item, 1, good)
    await wait(() => has(up(good), crop), `${item} did not place ${crop} on ${soil}`)
    if (crop === 'melon_stem' || crop === 'pumpkin_stem') {
      assert.ok([actor, viewer].every(state => Number(state.bot.blockAt(up(good))?.getProperties()?.age) === 0),
        'fresh stem must start at age zero')
    }
    place(item, 1, bad)
    if (enabled) {
      // The unrelated command proves the raw click has already been processed.
      await sendFence()
      assert.ok(has(up(bad), 'air') && has(bad, wrong),
        `${crop} should not place on ${wrong}`)
    } else {
      await wait(() => has(up(bad), crop), 'disabled experiment changed legacy permissive placement')
    }
  }
  actor.bot._client.write('held_item_slot', { slotId: 7 })
  for (const [index, { good, crop }] of plots.entries()) {
    actor.bot._client.write('block_dig', { status: 0, location: good, face: 1, sequence: ++actor.sequence })
    await wait(() => has(good, 'air'), 'creative support removal was not replicated')
    if (enabled) {
      await wait(() => has(up(good), 'air'), `removing support did not remove ${crop}`)
      assert.ok(plots.slice(index + 1).every(other => has(up(other.good), other.crop)),
        'editing one support tripped an unrelated nearby plant')
    } else {
      await sendFence()
      assert.ok(has(up(good), crop), 'disabled experiment changed legacy unsupported plant behavior')
    }
  }
  if (enabled) {
    console.log(`PASS ${actor.version}: wheat/farmland, wart/soul sand, poppy/dirt, oak sapling/coarse dirt, wither rose/soul soil melon/pumpkin stems/farmland, and Nether roots/nylium or soul soil accept; wrong substrates reject; local support removal clears only its plant on both clients.`)
  } else {
    console.log(`PASS ${actor.version}: legacy permissive placement and floating plants unchanged without crop-soil flag.`)
  }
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
