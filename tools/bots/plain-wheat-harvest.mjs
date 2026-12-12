// Exercise opt-in crop harvest, pickup and trusted crop replants with real loopback clients.
// Run: MC_PLAIN_WHEAT_HARVEST_BINARY=/path/to/morecore node tools/bots/plain-wheat-harvest.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-wheat-harvest-'))
const binary = process.env.MC_PLAIN_WHEAT_HARVEST_BINARY
  ? resolve(process.env.MC_PLAIN_WHEAT_HARVEST_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testHarvestExhaustion = process.env.MC_PLAIN_WHEAT_HARVEST_EXHAUSTION === '1'
const testOffhandPlant = process.env.MC_PLAIN_WHEAT_OFFHAND_PLANTING === '1'
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `HarvestActor${index}`, level: 3 },
  { version, index, name: `HarvestViewer${index}`, level: 3 }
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

async function launch (label, wheatEnabled, carrotEnabled, carrotPlanting, beetEnabled, beetPlanting, potatoEnabled, potatoPlanting, wartEnabled, wartPlanting, cocoaEnabled) {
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nflat-layers = "bedrock,soul_sand,nether_wart[age=3],farmland,beetroots[age=3],grass_block"\nexperimental-crop-soil = true\nexperimental-crop-fertilization = true\n' +
    'experimental-ground-items = true\n' +
    (testHarvestExhaustion ? 'experimental-vitals = true\n' : '') +
    (wheatEnabled ? 'experimental-wheat-harvest = true\nexperimental-survival-wheat-planting = true\n' : '') +
    (carrotEnabled ? 'experimental-carrot-harvest = true\n' : '') +
    (carrotPlanting ? 'experimental-survival-carrot-planting = true\n' : '') +
    (beetEnabled ? 'experimental-beetroot-harvest = true\n' : '') +
    (beetPlanting ? 'experimental-survival-beetroot-planting = true\n' : '') +
    (potatoEnabled ? 'experimental-potato-harvest = true\n' : '') +
    (potatoPlanting ? 'experimental-survival-potato-planting = true\n' : '') +
    (wartEnabled ? 'experimental-nether-wart-harvest = true\n' : '') +
    (wartPlanting ? 'experimental-survival-nether-wart-planting = true\n' : '') +
    (cocoaEnabled ? 'experimental-cocoa-harvest = true\nexperimental-survival-cocoa-planting = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Wheat harvest fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], vitals: [], fence: 0, sequence: 0 }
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
  bot._client.on('update_health', packet => state.vitals.push([packet.health, packet.food, packet.foodSaturation]))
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

async function check (server, actor, viewer, wheatEnabled, carrotEnabled, carrotPlanting, beetEnabled, beetPlanting, potatoEnabled, potatoPlanting, wartEnabled, wartPlanting, cocoaEnabled) {
  const x = 15.5 + Number(actor.name.at(-1)) * 160
  const anchor = [x, 6, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mcharvest_${state.name}_${++state.fence}`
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
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 5, 6, 9.5])])
  const corner = new Vec3(Math.floor(x), 6, 7)
  const plots = [
    { soilAt: corner, item: 'wheat_seeds', crop: 'wheat' },
    { soilAt: corner.offset(1, 0, 0), item: 'wheat_seeds', crop: 'wheat' },
    { soilAt: corner.offset(2, 0, 0), item: 'carrot', crop: 'carrots' },
    { soilAt: corner.offset(3, 0, 0), item: 'wheat_seeds', crop: 'wheat' },
    { soilAt: corner.offset(-1, 0, 0), item: 'carrot', crop: 'carrots' },
    { soilAt: corner.offset(-2, 0, 0), item: 'carrot', crop: 'carrots' },
    { soilAt: corner.offset(-3, 0, 0), item: 'potato', crop: 'potatoes' },
    { soilAt: corner.offset(2, 0, -1), item: 'carrot', crop: 'carrots' },
    { soilAt: corner.offset(-1, 0, -3), item: 'beetroot_seeds', crop: 'beetroots' },
    { soilAt: corner.offset(-2, 0, -3), item: 'beetroot_seeds', crop: 'beetroots' },
    { soilAt: corner.offset(1, 0, -3), item: 'potato', crop: 'potatoes' },
    { soilAt: corner.offset(3, 0, -3), item: 'potato', crop: 'potatoes' },
    { soilAt: corner.offset(0, 0, -4), item: 'nether_wart', crop: 'nether_wart', soil: 'soul_sand' },
    { soilAt: corner.offset(0, 0, 1), item: 'nether_wart', crop: 'nether_wart', soil: 'soul_sand' }
  ].map(plot => ({ ...plot, pos: plot.soilAt.offset(0, 1, 0) }))
  const [mature, immature, occupied, creative, matureCarrot, immatureCarrot, potato, creativeCarrot,
    immatureBeet, creativeBeet, maturePotato, creativePotato, immatureWart, creativeWart] = plots
  // A buried pre-grown crop supplied by flat terrain avoids adding a
  // beetroot bonemeal or admin block-setting path to the server.
  const matureBeet = { pos: new Vec3(Math.floor(x), 4, 5), soilAt: new Vec3(Math.floor(x), 3, 5) }
  const wartX = Math.floor(x) + 1
  const matureWart = { pos: new Vec3(wartX, 2, 5), soilAt: new Vec3(wartX, 1, 5), soil: 'soul_sand' }
  const wartAnchor = [wartX + 0.5, 5, 5.5]
  const soulSoil = corner.offset(1, 0, 1)
  const Item = prismarineItem(actor.bot.registry)
  const participants = [actor, viewer]
  const has = (pos, name) => participants.every(state => state.bot.blockAt(pos)?.name === name)
  const age = (state, pos) => Number(state.bot.blockAt(pos)?.getProperties()?.age)
  const ageIs = (pos, expected) => participants.every(state => age(state, pos) === expected)
  const seen = new Map()
  for (const state of participants) {
    const data = { dropped: [], metadata: [], removed: [] }
    seen.set(state, data)
    state.bot._client.on('spawn_entity', p => {
      if (p.type === state.bot.registry.entitiesByName.item.id) data.dropped.push(p)
    })
    state.bot._client.on('entity_metadata', p => data.metadata.push(p))
    state.bot._client.on('entity_destroy', p => data.removed.push(...p.entityIds))
  }
  const at = (state, pos) => seen.get(state).dropped.filter(p =>
    Math.abs(p.x - pos.x - 0.5) <= 0.125 && Math.abs(p.z - pos.z - 0.5) <= 0.125 &&
    Math.abs(p.y - pos.y) <= 0.75)
  const items = (state, pos) => at(state, pos).map(({ entityId }) => {
    const meta = seen.get(state).metadata.find(packet => packet.entityId === entityId &&
      packet.metadata.some(entry => entry.key === (state.legacy ? 7 : 8) && entry.value?.itemCount))
    const stack = meta?.metadata.find(entry => entry.key === (state.legacy ? 7 : 8))?.value
    return stack ? [state.bot.registry.items[stack.itemId]?.name, stack.itemCount] : undefined
  })
  const inventory = material => actor.bot.inventory.items().filter(item => item.name === material)
    .reduce((sum, item) => sum + item.count, 0)
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  let clearedAuxSlot = false
  const selectEmpty = () => {
    for (const slot of [7, 6, 5, 4, 3, 2, 1, 0]) {
      if (!actor.bot.inventory.slots[36 + slot]) {
        select(slot)
        return
      }
    }
    assert.ok(clearedAuxSlot, 'fixture ran out of empty hotbar slots')
    select(8) // cleared by a Creative packet; some versions do not echo it
  }
  const provision = (itemName, slot) => {
    const item = itemName ? new Item(actor.bot.registry.itemsByName[itemName].id, 1) : null
    actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    select(slot)
  }
  const use = (support, cursorY = 1, direction = 1, hand = 0) => actor.bot._client.write('block_place', {
    hand, location: support, direction, cursorX: 0.5, cursorY, cursorZ: 0.5,
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const dig = (location, status = 0, sequence = ++actor.sequence, face = 2) => actor.bot._client.write('block_dig', {
    status, location, face, sequence
  })
  for (const { soilAt, item, crop, pos, soil = 'farmland' } of plots) {
    provision(soil, 0)
    use(soilAt.offset(0, -1, 0))
    await wait(() => has(soilAt, soil), `fixture ${soil} did not replicate`)
    provision(item, 1)
    use(soilAt)
    await wait(() => has(pos, crop) && ageIs(pos, 0), `did not plant fresh ${crop}`)
  }
  provision('soul_soil', 0)
  use(soulSoil.offset(0, -1, 0))
  await wait(() => has(soulSoil, 'soul_soil'), 'fixture soul soil did not replicate')
  provision('bone_meal', 2)
  for (const plot of [mature, creative, matureCarrot, creativeCarrot, maturePotato]) {
    const maxAge = 7
    for (let count = 0; count < 4 && !ageIs(plot.pos, maxAge); count++) {
      const previous = age(actor, plot.pos)
      use(plot.pos, 0.5)
      await wait(() => age(actor, plot.pos) > previous && age(actor, plot.pos) === age(viewer, plot.pos),
        'bone meal did not finish setup')
    }
    assert.ok(ageIs(plot.pos, maxAge), 'fixture crop never matured')
  }
  const cocoaPlots = []
  if (cocoaEnabled !== undefined) {
    for (const z of [5, 6]) {
      const soilAt = new Vec3(Math.floor(x) - 2, 6, z)
      const pos = soilAt.offset(1, 0, 0)
      provision('jungle_log', 0)
      use(soilAt.offset(0, -1, 0))
      await wait(() => has(soilAt, 'jungle_log'), 'cocoa support did not replicate')
      provision('cocoa_beans', 1)
      use(soilAt, 0.5, 5)
      await wait(() => has(pos, 'cocoa') && ageIs(pos, 0), 'fresh cocoa did not replicate')
      cocoaPlots.push({ pos, soilAt, soil: 'jungle_log', age: 0 })
    }
    provision('bone_meal', 2)
    for (const stage of [1, 2]) {
      use(cocoaPlots[1].pos, 0.5, 5)
      await wait(() => ageIs(cocoaPlots[1].pos, stage), 'mature cocoa fixture did not advance')
    }
    cocoaPlots[1].age = 2
    provision('stick', 6)
  }
  for (const slot of [0, 1, 2]) provision(null, slot)
  select(7)
  const cover = matureBeet.pos.offset(0, 1, 0)
  assert.ok(has(matureBeet.soilAt, 'farmland') && has(matureBeet.pos, 'beetroots') && ageIs(matureBeet.pos, 3))
  dig(cover)
  await wait(() => has(cover, 'air'), 'could not expose fixture mature beetroot')
  assert.ok(has(matureWart.soilAt, 'soul_sand') && has(matureWart.pos, 'nether_wart') && ageIs(matureWart.pos, 3))
  for (const y of [3, 2, 1]) {
    const aboveWart = matureWart.pos.offset(0, y, 0)
    dig(aboveWart, 0, ++actor.sequence, 1)
    await wait(() => has(aboveWart, 'air'), 'could not expose fixture mature Nether wart')
  }
  for (const plot of [creative, creativeCarrot, creativeBeet, creativePotato, creativeWart]) {
    dig(plot.pos)
    await wait(() => has(plot.pos, 'air'), 'ordinary Creative breaking stopped working')
    await sendFence()
    assert.ok(participants.every(state => at(state, plot.pos).length === 0),
      'Creative crop break spawned Survival loot')
  }

  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival')
  await sendFence()
  assert.equal(inventory('wheat'), 0)
  assert.equal(inventory('wheat_seeds'), 0)
  if (!potatoEnabled) {
    for (const plot of [potato, maturePotato]) dig(plot.pos)
    await sendFence()
    assert.ok(has(potato.pos, 'potatoes') && ageIs(potato.pos, 0))
    assert.ok(has(maturePotato.pos, 'potatoes') && ageIs(maturePotato.pos, 7))
    assert.ok(participants.every(state =>
      at(state, potato.pos).length === 0 && at(state, maturePotato.pos).length === 0))
  }

  const prepareUntrusted = async (item) => {
    clearedAuxSlot = item === null
    actor.bot.chat('/gamemode creative')
    await wait(() => actor.bot.game.gameMode === 'creative', 'could not enter Creative again')
    provision(item, 8)
    await sendFence()
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not return to Survival')
    await sendFence()
  }

  const checkHarvest = async (plot, harvest, expectedHarvest, minSeeds, maxSeeds, face = 2) => {
    const seed = harvest + '_seeds'
    const expectedTypes = expectedHarvest + 1
    const produceBefore = inventory(harvest)
    const seedsBefore = inventory(seed)
    // Restore the empty selected hand after inventory pickup.
    selectEmpty()
    dig(plot.pos, 0, ++actor.sequence, face)
    await wait(() => has(plot.pos, 'air') && participants.every(state => {
      const stacks = items(state, plot.pos)
      return stacks.length === expectedTypes && stacks.every(Boolean)
    }), 'harvest did not replicate terrain removal and exact item entities')
    assert.ok(has(plot.soilAt, 'farmland'), 'harvest affected its support block')
    const mine = items(actor, plot.pos)
    assert.deepEqual(items(viewer, plot.pos), mine, 'observer received different harvest stacks')
    assert.ok(mine.every(([name]) => name === harvest || name === seed), 'unexpected harvest item')
    const count = name => mine.reduce((sum, [type, value]) => type === name ? sum + value : sum, 0)
    const produce = count(harvest)
    const seeds = count(seed)
    assert.equal(produce, expectedHarvest)
    assert.ok(seeds >= minSeeds && seeds <= maxSeeds, `seed count out of range: ${seeds}`)

    const ids = at(actor, plot.pos).map(p => p.entityId)
    assert.deepEqual(at(viewer, plot.pos).map(p => p.entityId), ids, 'observer used different item identities')
    dig(plot.pos, 0, ++actor.sequence, face)
    dig(plot.pos, 2, ++actor.sequence, face)
    await sendFence()
    assert.ok(participants.every(state => at(state, plot.pos).length === ids.length),
      'replayed breaking created duplicate harvest items')
    assert.equal(inventory(harvest), produceBefore, 'produce appeared in inventory before pickup')
    assert.equal(inventory(seed), seedsBefore, 'seeds appeared in inventory before pickup')
    positionPacket(actor, [plot.pos.x + 0.5, plot.pos.y, plot.pos.z + 0.5], true)
    await wait(() => inventory(harvest) === produceBefore + produce && inventory(seed) === seedsBefore + seeds &&
      participants.every(state => ids.every(id => seen.get(state).removed.includes(id))),
    'pickup did not issue exact stacks and remove both clients’ ground entities')
    positionPacket(actor, anchor, true)
    await sendFence()
    return seeds
  }
  if (beetEnabled) {
    const matureSeeds = await checkHarvest(matureBeet, 'beetroot', 1, 1, 4, 1)
    const beet = actor.bot.inventory.items().find(item => item.name === 'beetroot')
    assert.ok(beet && beet.slot >= 36 && beet.slot < 45)
    select(beet.slot - 36)
    dig(immatureBeet.pos, 0, ++actor.sequence, 3)
    await sendFence()
    assert.ok(has(immatureBeet.pos, 'beetroots') && ageIs(immatureBeet.pos, 0) &&
      participants.every(state => at(state, immatureBeet.pos).length === 0))
    await checkHarvest(immatureBeet, 'beetroot', 0, 1, 1, 3)
    assert.equal(inventory('beetroot'), 1)
    assert.equal(inventory('beetroot_seeds'), matureSeeds + 1)
    if (beetPlanting) {
      const seed = actor.bot.inventory.items().find(item => item.name === 'beetroot_seeds')
      assert.ok(seed && seed.slot >= 36 && seed.slot < 45)
      select(seed.slot - 36)
      const before = inventory('beetroot_seeds')
      use(immatureBeet.soilAt, 0.5, 3) // wrong face
      use(corner.offset(0, -1, -1)) // grass, no farmland
      use(occupied.soilAt) // occupied with a carrot
      await sendFence()
      assert.equal(inventory('beetroot_seeds'), before)
      assert.ok(has(immatureBeet.pos, 'air') && has(occupied.pos, 'carrots'))
      use(immatureBeet.soilAt)
      await wait(() => has(immatureBeet.pos, 'beetroots') && ageIs(immatureBeet.pos, 0) &&
        inventory('beetroot_seeds') === before - 1, 'trusted beetroot seed did not plant age zero and consume one')
      use(immatureBeet.soilAt)
      await sendFence()
      assert.equal(inventory('beetroot_seeds'), before - 1, 'repeated planting consumed a second beetroot seed')
      assert.ok(has(immatureBeet.soilAt, 'farmland'))
    }
    console.log(`PASS ${actor.version}: mature beetroot + ${matureSeeds} seeds; immature one seed; exact staged entities and pickup, held-item rejection.`)
  } else {
    dig(matureBeet.pos, 0, ++actor.sequence, 1)
    dig(immatureBeet.pos, 0, ++actor.sequence, 3)
    await sendFence()
    assert.ok(has(matureBeet.pos, 'beetroots') && ageIs(matureBeet.pos, 3) &&
      has(immatureBeet.pos, 'beetroots') && ageIs(immatureBeet.pos, 0), 'beetroot harvest was not opt-in')
    assert.ok(participants.every(state =>
      at(state, matureBeet.pos).length === 0 && at(state, immatureBeet.pos).length === 0))
  }

  await prepareUntrusted('beetroot_seeds')
  use(creativeBeet.soilAt)
  await sendFence()
  if (beetPlanting) {
    await wait(() => actor.bot.inventory.slots[44]?.name === 'beetroot_seeds' &&
      actor.bot.inventory.slots[44].count === 1, 'rejected beetroot seed was consumed or not resynchronized')
    assert.ok(has(creativeBeet.pos, 'air'), 'client-provided beetroot seed entered trusted planting')
    console.log(`PASS ${actor.version}: strict beetroot planting rejects untrusted stacks${beetEnabled
      ? ' and spends one trusted seed from real harvest pickup' : ' even with beetroot harvest off'}.`)
  } else {
    await wait(() => has(creativeBeet.pos, 'beetroots') && ageIs(creativeBeet.pos, 0),
      'default generic Survival beetroot placement unexpectedly changed')
  }
  select(7)
  await sendFence()

  const takeRootCrop = async (plot, name, min, max, face = 2, allowPoison = false) => {
    const before = inventory(name)
    const beforePoison = inventory('poisonous_potato')
    selectEmpty()
    const sequence = ++actor.sequence
    dig(plot.pos, 0, sequence, face)
    await wait(() => has(plot.pos, 'air') && participants.every(state => {
      const stacks = items(state, plot.pos)
      return stacks.some(stack => stack?.[0] === name) && stacks.every(Boolean)
    }), `${name} harvest did not publish removal and item metadata to both clients`)
    assert.ok(has(plot.soilAt, plot.soil ?? 'farmland'))
    // A mature potato may randomly emit a separate poisonous stack. The
    // exhaustive rule test covers both outcomes without altering live RNG.
    await sendFence()
    const compareLoot = (a, b) => a[0].localeCompare(b[0]) || a[1] - b[1]
    const loot = items(actor, plot.pos).sort(compareLoot)
    const primary = loot.filter(stack => stack[0] === name)
    const bonuses = loot.filter(stack => stack[0] !== name)
    assert.equal(primary.length, 1)
    const count = primary[0][1]
    assert.ok(count >= min && count <= max, `${name} count out of range: ${count}`)
    assert.ok(bonuses.length <= (allowPoison ? 1 : 0))
    const [bonus] = bonuses
    if (bonus) assert.deepEqual(bonus, ['poisonous_potato', 1])
    assert.deepEqual(items(viewer, plot.pos).sort(compareLoot), loot)
    const sortedIds = state => at(state, plot.pos).map(p => p.entityId).sort((a, b) => a - b)
    const ids = sortedIds(actor)
    assert.deepEqual(sortedIds(viewer), ids)
    dig(plot.pos, 0, sequence, face)
    dig(plot.pos, 2, ++actor.sequence, face)
    await sendFence()
    assert.equal(inventory(name), before, `${name} credited before pickup`)
    assert.equal(inventory('poisonous_potato'), beforePoison)
    assert.ok(participants.every(state => at(state, plot.pos).length === ids.length), `duplicate ${name} drop`)
    positionPacket(actor, [plot.pos.x + 0.5, plot.pos.y, plot.pos.z + 0.5], true)
    await wait(() => inventory(name) === before + count && inventory('poisonous_potato') === beforePoison + Number(!!bonus) &&
      participants.every(state => ids.every(id => seen.get(state).removed.includes(id))), `incorrect ${name} pickup`)
    positionPacket(actor, anchor, true)
    await sendFence()
    return { sequence, count, poisoned: !!bonus }
  }

  if (cocoaEnabled !== undefined) {
    for (const plot of cocoaPlots) {
      positionPacket(actor, [plot.pos.x + 2.5, plot.pos.y, plot.pos.z + 0.5], true)
      select(6)
      await sendFence()
      dig(plot.pos, 0, ++actor.sequence, 5)
      await sendFence()
      assert.ok(has(plot.pos, 'cocoa') && ageIs(plot.pos, plot.age), 'held item entered empty-hand harvest')
      assert.ok(participants.every(state => at(state, plot.pos).length === 0))
      if (cocoaEnabled) {
        const exact = plot.age === 2 ? 3 : 1
        await takeRootCrop(plot, 'cocoa_beans', exact, exact, 5)
      } else {
        selectEmpty()
        dig(plot.pos, 0, ++actor.sequence, 5)
        await sendFence()
        assert.ok(has(plot.pos, 'cocoa') && ageIs(plot.pos, plot.age), 'cocoa harvest was not opt-in')
        assert.ok(participants.every(state => at(state, plot.pos).length === 0))
      }
    }
    if (cocoaEnabled) {
      const [first, second] = cocoaPlots
      const slot = actor.bot.inventory.items().find(item => item.name === 'cocoa_beans')?.slot
      assert.ok(slot >= 36 && slot < 44, 'trusted cocoa did not land in a selectable non-fixture slot')
      assert.equal(inventory('cocoa_beans'), 4)
      positionPacket(actor, [first.pos.x + 2.5, first.pos.y, first.pos.z + 0.5], true)
      select(slot - 36)
      await sendFence()
      use(first.soilAt, 1, 1)
      await sendFence()
      assert.equal(inventory('cocoa_beans'), 4)
      assert.ok(has(first.soilAt.offset(0, 1, 0), 'air'))
      use(first.soilAt, 0.5, 5)
      await wait(() => has(first.pos, 'cocoa') && ageIs(first.pos, 0)
        && participants.every(state => state.bot.blockAt(first.pos)?.getProperties()?.facing === 'west')
        && inventory('cocoa_beans') === 3, 'exact trusted planting did not replicate')
      use(first.soilAt, 0.5, 5)
      await sendFence()
      assert.equal(inventory('cocoa_beans'), 3, 'occupied side consumed a second bean')
      await prepareUntrusted('cocoa_beans')
      positionPacket(actor, [second.pos.x + 2.5, second.pos.y, second.pos.z + 0.5], true)
      select(8)
      await sendFence()
      use(second.soilAt, 0.5, 5)
      await sendFence()
      assert.ok(has(second.pos, 'air'), 'client-provided seed bypassed trusted planting')
      assert.equal(inventory('cocoa_beans'), 4, 'rejected planting removed client-visible seed')
      console.log(`PASS ${actor.version}: strict cocoa planting consumes one trusted bean, correct orientation, rejects vertical, occupied and untrusted placements.`)
    }
    console.log(`PASS ${actor.version}: cocoa harvest ${cocoaEnabled ? 'one immature / three mature beans in one stack, exact pickup and no replay' : 'disabled without terrain or drops'}.`)
    return
  }

  positionPacket(actor, wartAnchor, true)
  await sendFence()
  if (wartEnabled) {
    const { sequence, count } = await takeRootCrop(matureWart, 'nether_wart', 2, 4, 1)
    if (!actor.legacy) {
      selectEmpty()
      dig(immatureWart.pos, 0, sequence, 3)
      await sendFence()
      assert.ok(has(immatureWart.pos, 'nether_wart') && ageIs(immatureWart.pos, 0))
    }
    const wart = actor.bot.inventory.items().find(item => item.name === 'nether_wart')
    assert.ok(wart && wart.slot >= 36 && wart.slot < 45)
    select(wart.slot - 36)
    dig(immatureWart.pos, 0, ++actor.sequence, 3)
    await sendFence()
    assert.ok(has(immatureWart.pos, 'nether_wart') && ageIs(immatureWart.pos, 0) &&
      participants.every(state => at(state, immatureWart.pos).length === 0))
    await takeRootCrop(immatureWart, 'nether_wart', 1, 1, 3)
    assert.equal(inventory('nether_wart'), count + 1)
    if (wartPlanting) {
      select(wart.slot - 36)
      const before = inventory('nether_wart')
      use(immatureWart.soilAt, 0.5, 3) // wrong face
      use(creativeCarrot.soilAt) // farmland must not support wart
      use(soulSoil) // distinct from soul sand
      await sendFence()
      assert.equal(inventory('nether_wart'), before)
      assert.ok(has(immatureWart.pos, 'air') && has(creativeCarrot.pos, 'air') && has(soulSoil.offset(0, 1, 0), 'air'))
      use(immatureWart.soilAt)
      await wait(() => has(immatureWart.pos, 'nether_wart') && ageIs(immatureWart.pos, 0) &&
        inventory('nether_wart') === before - 1, 'trusted wart did not plant age zero and consume one')
      use(immatureWart.soilAt)
      await sendFence()
      assert.equal(inventory('nether_wart'), before - 1, 'repeated planting consumed a second wart')
      assert.ok(has(immatureWart.soilAt, 'soul_sand'))
    }
    console.log(`PASS ${actor.version}: mature Nether wart ${count}, immature 1; soul sand preserved, single exact trusted pickup.`)
  } else {
    dig(matureWart.pos, 0, ++actor.sequence, 1)
    await sendFence()
    positionPacket(actor, anchor, true)
    dig(immatureWart.pos, 0, ++actor.sequence, 3)
    await sendFence()
    assert.ok(has(matureWart.pos, 'nether_wart') && ageIs(matureWart.pos, 3) &&
      has(immatureWart.pos, 'nether_wart') && ageIs(immatureWart.pos, 0), 'Nether wart harvest was not opt-in')
    assert.ok(participants.every(state =>
      at(state, matureWart.pos).length === 0 && at(state, immatureWart.pos).length === 0))
  }

  await prepareUntrusted('nether_wart')
  use(creativeWart.soilAt)
  await sendFence()
  if (wartPlanting) {
    await wait(() => actor.bot.inventory.slots[44]?.name === 'nether_wart' &&
      actor.bot.inventory.slots[44].count === 1, 'rejected wart was consumed or not resynchronized')
    assert.ok(has(creativeWart.pos, 'air'), 'client-provided wart entered trusted planting')
    console.log(`PASS ${actor.version}: strict wart planting rejects untrusted stacks${wartEnabled
      ? ' and spends one trusted wart on soul sand only' : ' even with wart harvest off'}.`)
  } else {
    await wait(() => has(creativeWart.pos, 'nether_wart') && ageIs(creativeWart.pos, 0),
      'default generic Survival wart placement unexpectedly changed')
  }
  select(7)
  await sendFence()

  if (potatoEnabled) {
    const { sequence, count, poisoned } = await takeRootCrop(maturePotato, 'potato', 2, 5, 3, true)
    if (!actor.legacy) {
      selectEmpty()
      dig(potato.pos, 0, sequence)
      await sendFence()
      assert.ok(has(potato.pos, 'potatoes') && ageIs(potato.pos, 0))
    }
    const hand = actor.bot.inventory.items().find(item => item.name === 'potato')
    assert.ok(hand && hand.slot >= 36 && hand.slot < 45)
    select(hand.slot - 36)
    dig(potato.pos)
    await sendFence()
    assert.ok(has(potato.pos, 'potatoes') && ageIs(potato.pos, 0) &&
      participants.every(state => at(state, potato.pos).length === 0))
    await takeRootCrop(potato, 'potato', 1, 1)
    assert.equal(inventory('potato'), count + 1)
    assert.equal(inventory('poisonous_potato'), Number(poisoned))
    if (potatoPlanting) {
      select(hand.slot - 36)
      const before = inventory('potato')
      use(potato.soilAt, 0.5, 2) // wrong face
      use(corner.offset(0, -1, -1)) // grass, no farmland
      use(occupied.soilAt) // occupied with a carrot
      await sendFence()
      assert.equal(inventory('potato'), before)
      assert.ok(has(potato.pos, 'air') && has(occupied.pos, 'carrots'))
      use(potato.soilAt)
      await wait(() => has(potato.pos, 'potatoes') && ageIs(potato.pos, 0) &&
        inventory('potato') === before - 1, 'trusted potato did not plant age zero and consume one')
      use(potato.soilAt)
      await sendFence()
      assert.equal(inventory('potato'), before - 1, 'repeated planting consumed a second potato')
      assert.ok(has(potato.soilAt, 'farmland'))
    }
    console.log(`PASS ${actor.version}: mature potato stack ${count}${poisoned ? ' + poisonous potato' : ''}, immature 1; exact pickup and stale/held-item rejection.`)
  }

  await prepareUntrusted('poisonous_potato')
  use(creativePotato.soilAt)
  await sendFence()
  assert.ok(has(creativePotato.pos, 'air'), 'poisonous potato became a crop')

  await prepareUntrusted('potato')
  use(creativePotato.soilAt)
  await sendFence()
  if (potatoPlanting) {
    await wait(() => actor.bot.inventory.slots[44]?.name === 'potato' &&
      actor.bot.inventory.slots[44].count === 1, 'rejected potato was consumed or not resynchronized')
    assert.ok(has(creativePotato.pos, 'air'), 'client-provided potato entered trusted planting')
    console.log(`PASS ${actor.version}: strict potato planting rejects untrusted stacks${potatoEnabled
      ? ' and spends one trusted potato from real harvest pickup' : ' even with potato harvest off'}.`)
  } else {
    await wait(() => has(creativePotato.pos, 'potatoes') && ageIs(creativePotato.pos, 0),
      'default generic Survival potato placement unexpectedly changed')
  }
  select(7)
  await sendFence()

  if (carrotEnabled) {
    const { sequence, count } = await takeRootCrop(matureCarrot, 'carrot', 2, 5)
    if (!actor.legacy) {
      // The first break sequence must not harvest a second, still intact crop.
      selectEmpty()
      dig(immatureCarrot.pos, 0, sequence)
      await sendFence()
      assert.ok(has(immatureCarrot.pos, 'carrots') && ageIs(immatureCarrot.pos, 0))
    }
    const hand = actor.bot.inventory.items().find(item => item.name === 'carrot')
    assert.ok(hand && hand.slot >= 36 && hand.slot < 45)
    select(hand.slot - 36)
    dig(immatureCarrot.pos)
    await sendFence()
    assert.ok(has(immatureCarrot.pos, 'carrots') && ageIs(immatureCarrot.pos, 0) &&
      participants.every(state => at(state, immatureCarrot.pos).length === 0))
    await takeRootCrop(immatureCarrot, 'carrot', 1, 1)
    assert.equal(inventory('carrot'), count + 1)
    if (carrotPlanting) {
      select(hand.slot - 36)
      const before = inventory('carrot')
      use(matureCarrot.soilAt, 0.5, 2)
      use(corner.offset(0, -1, -1)) // grass, not farmland
      use(occupied.soilAt) // another carrot already occupies it
      await sendFence()
      assert.equal(inventory('carrot'), before)
      assert.ok(has(matureCarrot.pos, 'air') && has(occupied.pos, 'carrots'))
      use(matureCarrot.soilAt)
      await wait(() => has(matureCarrot.pos, 'carrots') && ageIs(matureCarrot.pos, 0) &&
        inventory('carrot') === before - 1, 'trusted carrot did not plant age zero and consume exactly one')
      use(matureCarrot.soilAt)
      await sendFence()
      assert.equal(inventory('carrot'), before - 1, 'repeated planting consumed a second carrot')
      assert.ok(has(matureCarrot.soilAt, 'farmland'))
    }
    console.log(`PASS ${actor.version}: mature carrot stack ${count}, immature 1; exact single pickup, stale/held-item/unsupported/Creative controls.`)
  } else {
    for (const plot of [matureCarrot, immatureCarrot]) dig(plot.pos)
    await sendFence()
    assert.ok(has(matureCarrot.pos, 'carrots') && ageIs(matureCarrot.pos, 7) &&
      has(immatureCarrot.pos, 'carrots') && ageIs(immatureCarrot.pos, 0), 'carrot harvest was not opt-in')
    assert.ok(participants.every(state =>
      at(state, matureCarrot.pos).length === 0 && at(state, immatureCarrot.pos).length === 0))
  }
  // The freshly cleared Creative plot works for the generic-path control
  // even when Survival harvesting is switched off.
  await prepareUntrusted('carrot')
  use(creativeCarrot.soilAt)
  await sendFence()
  if (carrotPlanting) {
    await wait(() => actor.bot.inventory.slots[44]?.name === 'carrot' &&
      actor.bot.inventory.slots[44].count === 1, 'rejected carrot was consumed or not resynchronized')
    assert.ok(has(creativeCarrot.pos, 'air'), 'client-provided carrot entered the trusted path')
    console.log(`PASS ${actor.version}: strict carrot planting rejects untrusted stacks${carrotEnabled
      ? ' and spends one trusted carrot from real harvest pickup' : ' even with carrot harvest off'}.`)
  } else {
    await wait(() => has(creativeCarrot.pos, 'carrots') && ageIs(creativeCarrot.pos, 0),
      'default generic Survival carrot placement unexpectedly changed')
  }
  select(7)
  await sendFence()
  const reachExhaustion = async (value, reply) => {
    const mark = actor.messages.length
    actor.bot.chat('/morecore test-vitals exhaust ' + value)
    await wait(() => actor.messages.slice(mark).some(msg => msg.includes(reply)), 'could not seed exact exhaustion')
  }
  const healthMark = actor.vitals.length
  if (testHarvestExhaustion) {
    await wait(() => actor.vitals.length > 0, 'missing initial survival vitals')
    assert.deepEqual(actor.vitals.at(-1), [20, 20, 5])
    await reachExhaustion(3.997, 'No visible vitals change.')
  }
  if (!wheatEnabled) {
    for (const plot of [mature, immature]) dig(plot.pos)
    await sendFence()
    assert.ok(has(mature.pos, 'wheat') && ageIs(mature.pos, 7) && has(immature.pos, 'wheat') &&
      ageIs(immature.pos, 0), 'unflagged Survival wheat unexpectedly broke')
    assert.ok(participants.every(state => at(state, mature.pos).length === 0 && at(state, immature.pos).length === 0))
    if (testHarvestExhaustion) assert.equal(actor.vitals.length, healthMark, 'disabled crop harvest charged food')
    await prepareUntrusted('wheat_seeds')
    use(creative.soilAt)
    await wait(() => has(creative.pos, 'wheat') && ageIs(creative.pos, 0),
      'default generic Survival seed placement unexpectedly changed')
    console.log(`PASS ${actor.version}: wheat flag off: existing seed placement works, Survival wheat harvest stays off.`)
    return
  }

  // With every crop enabled, an optional poisonous potato can occupy the
  // eighth trusted stack slot. Keep an empty main hand for repeat digs.
  if (wartEnabled && potatoEnabled) await prepareUntrusted(null)
  const matureSeeds = await checkHarvest(mature, 'wheat', 1, 1, 4)
  if (testHarvestExhaustion) {
    await wait(() => actor.vitals.length > healthMark, 'committed wheat harvest did not charge food')
    assert.deepEqual(actor.vitals.slice(healthMark), [[20, 20, 4]])
    await reachExhaustion(3.994, 'No visible vitals change.')
  }
  const wheatHand = actor.bot.inventory.items().find(item => item.name === 'wheat')
  assert.ok(wheatHand && wheatHand.slot >= 36 && wheatHand.slot < 45,
    'picked-up wheat was not selectable in the hotbar')
  select(wheatHand.slot - 36)
  dig(immature.pos)
  await sendFence()
  assert.ok(has(immature.pos, 'wheat') && ageIs(immature.pos, 0) &&
    participants.every(state => at(state, immature.pos).length === 0),
  'the empty-main-hand harvest path accepted a held item')
  if (testHarvestExhaustion) assert.deepEqual(actor.vitals.slice(healthMark), [[20, 20, 4]],
    'held-item refusals, replay or an extra mature loot stack charged food')
  const immatureSeeds = await checkHarvest(immature, 'wheat', 0, 1, 1)
  if (testHarvestExhaustion) {
    await wait(() => actor.vitals.length === healthMark + 2, 'seed-only harvest did not charge food')
    assert.deepEqual(actor.vitals.slice(healthMark), [[20, 20, 4], [20, 20, 3]])
    console.log(`PASS ${actor.version}: mature two-stack and immature seed-only harvest each charge 0.005 exhaustion once.`)
  }
  assert.equal(inventory('wheat'), 1)
  assert.equal(inventory('wheat_seeds'), matureSeeds + immatureSeeds)
  assert.ok(has(occupied.pos, occupied.crop))
  const seedHand = actor.bot.inventory.items().find(item => item.name === 'wheat_seeds')
  assert.ok(seedHand && seedHand.slot >= 36 && seedHand.slot < 45)
  select(seedHand.slot - 36)
  const totalSeeds = matureSeeds + immatureSeeds
  if (testOffhandPlant) {
    actor.bot._client.write('block_dig', {
      status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: ++actor.sequence
    })
    await wait(() => actor.bot.inventory.slots[45]?.name === 'wheat_seeds' &&
      actor.bot.inventory.slots[45]?.count === totalSeeds && !actor.bot.inventory.slots[seedHand.slot],
    'trusted seed was not equipped in offhand')
    select(wheatHand.slot - 36)
    use(mature.soilAt, 1, 1, 1)
    await sendFence()
    assert.ok(has(mature.pos, 'air'), 'competing main hand did not refuse offhand planting')
    select(seedHand.slot - 36)
    use(mature.soilAt, 1, 1, 0)
    await sendFence()
    assert.ok(has(mature.pos, 'air'), 'empty main-hand packet consumed offhand seed')
  }
  const plantHand = testOffhandPlant ? 1 : 0
  const remainingSeeds = () => testOffhandPlant ? actor.bot.inventory.slots[45]?.count ?? 0 : inventory('wheat_seeds')
  use(mature.soilAt, 0.5, 2, plantHand) // wrong face
  use(corner.offset(0, -1, -1), 1, 1, plantHand) // grass, not farmland
  use(occupied.soilAt, 1, 1, plantHand) // occupied with a carrot
  await sendFence()
  assert.equal(remainingSeeds(), totalSeeds)
  assert.ok(has(mature.pos, 'air') && has(occupied.pos, occupied.crop))
  use(mature.soilAt, 1, 1, plantHand)
  await wait(() => has(mature.pos, 'wheat') && ageIs(mature.pos, 0) &&
    remainingSeeds() === totalSeeds - 1, 'trusted picked-up seed did not plant exactly one crop')
  use(mature.soilAt, 1, 1, plantHand) // occupied/replayed click
  await sendFence()
  assert.equal(remainingSeeds(), totalSeeds - 1)
  assert.ok(has(mature.soilAt, 'farmland'))
  if (testOffhandPlant) {
    assert.equal(actor.bot.inventory.slots[45]?.count, totalSeeds - 1)
    assert.ok(!actor.bot.inventory.slots[seedHand.slot])
    console.log(`PASS ${actor.version}: only the attested offhand seed was spent once on valid empty farmland.`)
  }

  // A client-populated Creative stack is visible but is not server-attested.
  await prepareUntrusted('wheat_seeds')
  use(immature.soilAt)
  await sendFence()
  assert.ok(has(immature.pos, 'air'), 'untrusted seed was planted through generic placement')
  await wait(() => {
    const rejected = actor.bot.inventory.slots[44]
    return rejected?.name === 'wheat_seeds' && rejected.count === 1
  }, 'rejected seed was consumed or not synchronized')
  console.log(`PASS ${actor.version}: mature wheat + ${matureSeeds} seeds, immature ${immatureSeeds} seed; exact real entity/pickup once, held-item/unsupported/Creative controls unchanged, observer agrees. Trusted replant consumed exactly one seed; invalid targets and untrusted stacks rejected.`)
}

try {
  const vanillaCases = [
    ['default-off', false, false, false, false, false, false, false, false, false],
    ['wheat-only', true, false, false, false, false, false, false, false, false],
    ['carrot-harvest-only', false, true, false, false, false, false, false, false, false],
    ['carrot-planting-only', false, false, true, false, false, false, false, false, false],
    ['beetroot-harvest-only', false, false, false, true, false, false, false, false, false],
    ['beetroot-planting-only', false, false, false, false, true, false, false, false, false],
    ['potato-harvest-only', false, false, false, false, false, true, false, false, false],
    ['potato-planting-only', false, false, false, false, false, false, true, false, false],
    ['nether-wart-harvest-only', false, false, false, false, false, false, false, true, false],
    ['nether-wart-planting-only', false, false, false, false, false, false, false, false, true],
    ['all-enabled', true, true, true, true, true, true, true, true, true]
  ]
  const cases = (testHarvestExhaustion || testOffhandPlant) ? vanillaCases.slice(0, 2) : process.env.MC_PLAIN_COCOA_HARVEST === '1' ? [
    ['cocoa-off', ...Array(9).fill(false), false],
    ['cocoa-on', ...Array(9).fill(false), true]
  ] : vanillaCases
  for (const [label, wheat, carrot, carrotPlanting, beet, beetPlanting, potato, potatoPlanting, wart, wartPlanting, cocoa] of cases) {
    const server = await launch(label, wheat, carrot, carrotPlanting, beet, beetPlanting, potato, potatoPlanting, wart,
      wartPlanting, cocoa)
    await Promise.all(versions.map((_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), wheat, carrot, carrotPlanting, beet,
      beetPlanting, potato, potatoPlanting, wart, wartPlanting, cocoa)))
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
