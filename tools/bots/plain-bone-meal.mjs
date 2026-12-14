// Exercise opt-in bone meal growth on supported crops with real loopback clients.
// Run: MC_PLAIN_BONE_MEAL_BINARY=/path/to/morecore node tools/bots/plain-bone-meal.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-bone-meal-'))
const binary = process.env.MC_PLAIN_BONE_MEAL_BINARY
  ? resolve(process.env.MC_PLAIN_BONE_MEAL_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const grassFernMeal = process.env.MC_PLAIN_GRASS_FERN_BONE_MEAL === '1'
const bambooSupportLoss = process.env.MC_PLAIN_BAMBOO_STALK_SUPPORT_LOSS === '1'
const bambooMeal = process.env.MC_PLAIN_BAMBOO_SAPLING_BONE_MEAL === '1'
const rootedMeal = process.env.MC_PLAIN_ROOTED_DIRT_BONE_MEAL === '1'
const berryMeal = process.env.MC_PLAIN_BERRY_BONE_MEAL === '1'
const stemHarvest = process.env.MC_PLAIN_STEM_HARVEST === '1'
assert.ok([grassFernMeal, bambooMeal, bambooSupportLoss, rootedMeal, berryMeal, stemHarvest].filter(Boolean).length <= 1, 'choose one specialized bone meal fixture')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `MealActor${index}`, level: 3 },
  { version, index, name: `MealViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-crop-soil = true\nexperimental-ground-items = true\n' +
    ((experimental || bambooSupportLoss) ? 'experimental-crop-fertilization = true\n' : '') +
    (experimental && bambooSupportLoss ? 'experimental-bamboo-sapling-support = true\n' : '') +
    (experimental && stemHarvest ? 'experimental-stem-harvest = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Bone meal fixture unexpectedly stopped') : undefined)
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
    const marker = `mcmeal_${state.name}_${++state.fence}`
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
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 5, 4, 9.5])])
  const corner = new Vec3(Math.floor(x), 4, 7)
  const plots = [
    { soilAt: corner, soil: 'farmland', item: 'wheat_seeds', crop: 'wheat' },
    { soilAt: corner.offset(1, 0, 0), soil: 'farmland', item: 'carrot', crop: 'carrots' },
    { soilAt: corner.offset(2, 0, 0), soil: 'farmland', item: 'potato', crop: 'potatoes' },
    { soilAt: corner.offset(3, 0, 0), soil: 'soul_sand', item: 'nether_wart', crop: 'nether_wart' },
    { soilAt: corner.offset(-1, 0, 0), soil: 'farmland', item: 'beetroot_seeds', crop: 'beetroots' },
    { soilAt: corner.offset(-2, 0, 0), soil: 'farmland', item: 'beetroot_seeds', crop: 'beetroots' },
    { soilAt: corner.offset(-3, 0, 0), soil: 'farmland', item: 'melon_seeds', crop: 'melon_stem' },
    { soilAt: corner.offset(-2, 0, 1), soil: 'farmland', item: 'pumpkin_seeds', crop: 'pumpkin_stem' }
  ].map(plot => ({ ...plot, pos: plot.soilAt.offset(0, 1, 0) }))
  const Item = prismarineItem(actor.bot.registry)
  const clients = [actor, viewer]
  const has = (pos, name) => clients.every(state => state.bot.blockAt(pos)?.name === name)
  const age = (state, pos) => Number(state.bot.blockAt(pos)?.getProperties()?.age)
  const ageIs = (pos, expected) => clients.every(state => age(state, pos) === expected)
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const provision = (itemName, slot, count = 1) => {
    const item = itemName ? new Item(actor.bot.registry.itemsByName[itemName].id, count) : null
    actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    // Like a modern Creative client, predict these raw slot writes (no echo).
    // Only the real pickup below tests the authoritative Survival item count.
    if ((berryMeal || rootedMeal) && !actor.legacy) actor.bot._setSlot(36 + slot, item)
    select(slot)
  }
  const use = (support, cursorY = 1, sequence = ++actor.sequence, direction = 1) => actor.bot._client.write('block_place', {
    hand: 0, location: support, direction, cursorX: direction === 5 ? 1 : 0.5, cursorY, cursorZ: 0.5,
    insideBlock: false, worldBorderHit: false, sequence
  })
  if (grassFernMeal) {
    const grass = actor.legacy ? 'grass' : 'short_grass'
    const varieties = [[grass, 'tall_grass', corner], ['fern', 'large_fern', corner.offset(-1, 0, 1)]]
    const occupied = corner.offset(2, 0, 0)
    const cap = occupied.offset(0, 1, 0)
    for (const [plant, , pos] of [...varieties, ['fern', 'large_fern', occupied]]) {
      provision(plant, 0)
      use(pos.offset(0, -1, 0))
      await wait(() => has(pos, plant), `actual ${plant} did not place on grass`)
    }
    actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} stone`)
    await wait(() => has(cap, 'stone'), 'cannot prepare occupied upper cell')
    provision('bone_meal', 2, 2)
    use(occupied)
    await sendFence()
    assert.ok(has(occupied, 'fern') && has(cap, 'stone'), 'fertilizer overwrote an occupied upper cell')
    const half = (pos, name, selected) => has(pos, name) &&
      clients.every(state => state.bot.blockAt(pos)?.getProperties()?.half === selected)
    for (const [plant, tall, pos] of varieties) {
      const above = pos.offset(0, 1, 0)
      use(pos)
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual bone meal used on visible ${plant} with an empty upper cell.`)
      const result = () => enabled ? half(pos, tall, 'lower') && half(above, tall, 'upper') :
        has(pos, plant) && has(above, 'air')
      await wait(result, `fertilizer did not produce both halves for ${plant}`)
      use(pos)
      await sendFence()
      assert.ok(result() && has(pos.offset(0, 2, 0), 'air'), 'repeat fertilizer changed a matching pair')
    }
    console.log(`PASS ${actor.version}: grass and fern use exact two-cell fertilizer transitions (flag ${enabled}).`)
    return
  }
  if (bambooSupportLoss) {
    const base = corner
    const tip = base.offset(0, 1, 0)
    const floor = base.offset(0, -1, 0)
    const control = base.offset(2, 0, 0)
    const controlTip = control.offset(0, 1, 0)
    const dig = async location => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location, face: 1, sequence: ++actor.sequence })
      await wait(() => has(location, 'air'), 'actual floor removal not observed')
    }
    const stalk = (pos, leaves) => has(pos, 'bamboo') && clients.every(state => {
      const props = state.bot.blockAt(pos)?.getProperties()
      return String(props?.age) === '0' && props?.leaves === leaves && String(props?.stage) === '0'
    })
    for (const pos of [base, control]) {
      provision('bamboo', 0)
      use(pos.offset(0, -1, 0))
      await wait(() => has(pos, 'bamboo_sapling'), 'actual bamboo sapling did not place on grass')
      provision('bone_meal', 2)
      use(pos)
      await wait(() => stalk(pos, 'none') && stalk(pos.offset(0, 1, 0), 'small'),
        'actual fertilizer did not produce both exact initial stalks')
    }
    const remoteFloor = base.offset(-1, -1, 0)
    await dig(remoteFloor)
    await sendFence()
    assert.ok(stalk(base, 'none') && stalk(tip, 'small'), 'side soil edit removed bamboo')
    console.log(`CONTROL ${actor.version}: actual first bamboo stalk over directly mined grass (flag ${enabled}).`)
    await dig(floor)
    await sendFence()
    await wait(() => enabled ? has(base, 'air') && has(tip, 'air') : stalk(base, 'none') && stalk(tip, 'small'),
      'direct soil removal did not retire both exact bamboo segments')
    assert.ok(stalk(control, 'none') && stalk(controlTip, 'small'), 'direct soil removal affected separate bamboo')
    console.log(`PASS ${actor.version}: direct floor loss only affects the exact first bamboo pair (flag ${enabled}).`)
    return
  }
  if (bambooMeal) {
    const open = corner
    const blocked = open.offset(2, 0, 0)
    const cap = blocked.offset(0, 1, 0)
    const top = open.offset(0, 1, 0)
    for (const pos of [open, blocked]) {
      provision('bamboo', 0)
      use(pos.offset(0, -1, 0))
      await wait(() => has(pos, 'bamboo_sapling'), 'actual bamboo sapling did not place on grass')
    }
    actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} stone`)
    await wait(() => has(cap, 'stone'), 'cannot prepare occupied upper cell')
    provision('bone_meal', 2, 2)
    use(blocked)
    await sendFence()
    assert.ok(has(blocked, 'bamboo_sapling') && has(cap, 'stone'), 'fertilizer overwrote occupied sky')
    use(open)
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual bone meal used on a bamboo sapling above grass and below confirmed air.`)
    const stalk = (pos, leaves) => has(pos, 'bamboo') && clients.every(state => {
      const props = state.bot.blockAt(pos)?.getProperties()
      return String(props?.age) === '0' && props?.leaves === leaves && String(props?.stage) === '0'
    })
    await wait(() => enabled ? stalk(open, 'none') && stalk(top, 'small') :
      has(open, 'bamboo_sapling') && has(top, 'air'), 'first bamboo fertilizer did not match the opt-in rule')
    use(open)
    await sendFence()
    assert.ok(has(top.offset(0, 1, 0), 'air') && (enabled ? stalk(open, 'none') && stalk(top, 'small') :
      has(open, 'bamboo_sapling') && has(top, 'air')), 'fertilizer changed beyond the first two stalk states')
    console.log(`PASS ${actor.version}: first bamboo stalk transition and occupied upper control (flag ${enabled}).`)
    return
  }
  if (rootedMeal) {
    const soil = corner
    if (!actor.bot.registry.itemsByName.rooted_dirt) {
      provision('farmland', 0)
      use(soil.offset(0, -1, 0))
      await wait(() => has(soil, 'farmland'), 'legacy control farmland did not place')
      const wheat = soil.offset(0, 1, 0)
      provision('wheat_seeds', 1)
      use(soil)
      await wait(() => has(wheat, 'wheat') && ageIs(wheat, 0), 'legacy control wheat did not plant')
      provision('bone_meal', 2)
      use(wheat)
      if (enabled) {
        await wait(() => clients.every(state => (age(state, wheat) >= 2 && age(state, wheat) <= 5)),
          'legacy ordinary wheat fertilizer no longer works')
      } else {
        await sendFence()
        assert.ok(ageIs(wheat, 0), 'legacy control changed disabled wheat')
      }
      console.log(`PASS ${actor.version}: pre-rooted-dirt client retains ordinary wheat fertilization setting ${enabled}.`)
      return
    }
    const below = soil.offset(0, -1, 0)
    const cap = soil.offset(0, 1, 0)
    const dig = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => has(pos, 'air'), 'native dirt fixture edit did not commit')
    }
    provision('rooted_dirt', 0)
    use(below)
    await wait(() => has(soil, 'rooted_dirt'), 'native rooted dirt did not place')
    provision('bone_meal', 2, 2)
    use(soil)
    await sendFence()
    assert.ok(has(below, 'grass_block'), 'fertilizer overwrote occupied ground below the rooted dirt')
    await dig(below)
    provision('stone', 1)
    use(soil)
    await wait(() => has(cap, 'stone'), 'native upper obstruction did not place')
    select(2)
    use(soil)
    await sendFence()
    assert.ok(has(below, 'air'), 'fertilizer reached the rooted dirt through an opaque cap')
    await dig(cap)
    select(2)
    use(soil)
    console.log(`CONTROL ${actor.version}: real Creative bone meal used on visible rooted dirt with the lower cell confirmed air.`)
    await wait(() => has(below, enabled ? 'hanging_roots' : 'air'), 'rooted dirt fertilizer did not add one hanging roots state below')
    use(soil)
    await sendFence()
    assert.ok(has(soil, 'rooted_dirt') && has(below.offset(0, -1, 0), 'dirt') &&
      has(below, enabled ? 'hanging_roots' : 'air') && actor.bot.inventory.slots[38]?.count === 2,
      'repeat fertilizer changed rooted dirt, lower terrain, or Creative inventory')
    console.log(`PASS ${actor.version}: ${enabled ? 'rooted dirt grows exactly one hanging roots into air' : 'rooted dirt fertilizer remains disabled'}.`)
    return
  }
  if (berryMeal) {
    const open = corner.offset(0, 1, 0)
    const covered = open.offset(2, 0, 0)
    const roof = covered.offset(0, 1, 0)
    actor.bot.chat(`/setblock ${roof.x} ${roof.y} ${roof.z} stone`)
    await wait(() => has(roof, 'stone'), 'berry cover was not built')
    for (const [pos, soil] of [[open, 'grass_block'], [covered, 'farmland']]) {
      const soilAt = pos.offset(0, -1, 0)
      provision(soil, 0)
      use(soilAt.offset(0, -1, 0))
      await wait(() => has(soilAt, soil), 'berry substrate did not replicate')
      provision('sweet_berries', 1)
      use(soilAt)
      await wait(() => has(pos, 'sweet_berry_bush') && ageIs(pos, 0), 'berry fixture planting failed')
    }
    const meal = () => actor.bot.inventory.slots[36]
    provision('bone_meal', 0, 1)
    if (!enabled) {
      use(open, 0.5)
      use(covered, 0.5)
      await sendFence()
      assert.ok(ageIs(open, 0) && ageIs(covered, 0) && meal()?.count === 1)
      console.log(`PASS ${actor.version}: crop-soil flag alone does not enable bone meal for berries.`)
      return
    }
    for (let age = 1; age <= 3; age++) {
      use(open, 0.5)
      await wait(() => ageIs(open, age), 'Creative berry bone meal did not add exactly one stage')
      assert.equal(meal()?.count, 1, 'Creative berry bone meal was spent')
    }
    use(open, 0.5)
    await sendFence()
    assert.ok(ageIs(open, 3) && meal()?.count === 1)
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not test untrusted bone meal')
    use(covered, 0.5)
    await sendFence()
    assert.ok(ageIs(covered, 0) && meal()?.count === 1, 'Creative-origin Survival bone meal changed a berry')
    actor.bot.chat('/gamemode creative')
    await wait(() => actor.bot.game.gameMode === 'creative', 'could not clear the untrusted hotbar')
    provision(null, 0)
    provision(null, 1)
    select(0)
    await sendFence()
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not test trusted Survival bone meal')
    actor.bot.chat('/morecore test-item bone_meal 5')
    await sendFence()
    positionPacket(actor, [x + 2, 4, 5.5], true)
    await wait(() => meal()?.name === 'bone_meal' && meal().count === 5, 'did not collect trusted bone meal')
    positionPacket(actor, anchor, true)
    await sendFence()
    for (let age = 1; age <= 3; age++) {
      const sequence = ++actor.sequence
      use(covered, 0.5, sequence)
      await wait(() => ageIs(covered, age) && meal()?.count === 5 - age, 'truthful Survival use did not spend one for one stage')
      if (!actor.legacy && age === 1) {
        use(covered, 0.5, sequence)
        await sendFence()
        assert.ok(ageIs(covered, 1) && meal()?.count === 4, 'replayed berry bone meal spent or advanced again')
      }
    }
    use(open, 0.5)
    use(covered, 0.5)
    await sendFence()
    assert.ok(ageIs(open, 3) && ageIs(covered, 3) && meal()?.count === 2, 'mature berries consumed another bone meal')
    assert.ok(has(roof, 'stone'), 'fertilization altered the roof')
    console.log(`PASS ${actor.version}: bone meal grows even covered berries +1 each use; no spend in Creative, one trusted item per Survival stage, none for replay or mature bushes.`)
    return
  }
  for (const { soilAt, soil, item, crop, pos } of plots) {
    provision(soil, 0)
    use(soilAt.offset(0, -1, 0))
    await wait(() => has(soilAt, soil), `did not place ${soil}`)
    provision(item, 1)
    use(soilAt)
    await wait(() => has(pos, crop) && ageIs(pos, 0), `expected newly planted ${crop} to start at age zero`)
  }

  const log = corner.offset(1, 0, 2)
  const cocoa = log.offset(1, 0, 0)
  provision('jungle_log', 0)
  use(log.offset(0, -1, 0))
  await wait(() => has(log, 'jungle_log'), 'cocoa support log unavailable')
  provision('cocoa_beans', 1)
  use(log, 0.5, ++actor.sequence, 5)
  await wait(() => has(cocoa, 'cocoa') && ageIs(cocoa, 0), 'cocoa seed did not attach')
  assert.ok(clients.every(client => client.bot.blockAt(cocoa)?.getProperties()?.facing === 'west'))

  const stemDrops = new Map()
  if (stemHarvest) {
    for (const state of clients) {
      const dropped = []
      const metadata = []
      stemDrops.set(state, { dropped, metadata })
      state.bot._client.on('spawn_entity', p => {
        if (p.type === state.bot.registry.entitiesByName.item.id) dropped.push(p)
      })
      state.bot._client.on('entity_metadata', p => metadata.push(p))
    }
  }
  const dropsAt = (state, pos) => {
    const { dropped, metadata } = stemDrops.get(state)
    const observed = dropped.filter(p => Math.abs(p.x - pos.x - 0.375) <= 0.125 &&
      Math.abs(p.z - pos.z - 0.5) <= 0.125 && Math.abs(p.y - pos.y) <= 0.75)
    return [...new Set(observed.map(packet => packet.entityId))].map(id => {
      const key = state.legacy ? 7 : 8
      const stack = metadata.find(packet => packet.entityId === id &&
        packet.metadata.some(entry => entry.key === key && entry.value?.itemCount))
        ?.metadata.find(entry => entry.key === key)?.value
      return stack && [state.bot.registry.items[stack.itemId]?.name, stack.itemCount]
    })
  }
  const aimAtStem = async pos => {
    positionPacket(actor, [pos.x + 0.5, 4, pos.z + 2.5], true)
    await sendFence()
  }
  const digStem = location => actor.bot._client.write('block_dig', {
    status: 0, location, face: 3, sequence: ++actor.sequence
  })
  // Reuse the same single Creative bone meal for every attempt. If used up
  // accidentally, the later positive uses cannot pass.
  provision('bone_meal', 2)
  if (!enabled) {
    for (const { pos } of plots) use(pos, 0.5)
    use(cocoa, 0.5)
    await sendFence()
    assert.ok(plots.every(({ pos }) => ageIs(pos, 0)) && ageIs(cocoa, 0), 'default-off bone meal grew a crop')
    actor.bot.chat('/morecore test-item bone_meal 1')
    await wait(() => actor.messages.some(text => text.includes('Fixture item unavailable')),
      'operator bone-meal fixture was available with fertilization off')
    if (stemHarvest) {
      const { crop, pos } = plots[6]
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival for default-off stem')
      select(8)
      await aimAtStem(pos)
      digStem(pos)
      await sendFence()
      assert.ok(has(pos, crop) && ageIs(pos, 0), 'stem harvesting was enabled by default')
      assert.ok(clients.every(state => dropsAt(state, pos).length === 0))
    }
    console.log(`PASS ${actor.version}: soil opt-in alone does not enable bone meal.`)
    return
  }

  const grow = async (pos, before) => {
    use(pos, 0.5)
    await wait(() => {
      const current = age(actor, pos)
      return current > before && current === age(viewer, pos)
    }, 'valid bone meal click did not grow on both clients')
    const after = age(actor, pos)
    assert.ok(after >= Math.min(7, before + 2) && after <= Math.min(7, before + 5),
      `bonemeal age out of bounds: ${before}→${after}`)
    return after
  }
  for (const { pos } of plots.slice(0, 3)) await grow(pos, 0)
  const stemPlots = plots.slice(6)
  const melon = stemPlots[0].pos
  const pumpkin = stemPlots[1].pos
  await grow(melon, 0)
  const wheat = plots[0]
  for (let attempts = 0; attempts < 3 && !ageIs(wheat.pos, 7); attempts++) {
    await grow(wheat.pos, age(actor, wheat.pos))
  }
  assert.ok(ageIs(wheat.pos, 7), 'repeat bone meal did not reach mature wheat within four uses')
  use(wheat.pos, 0.5)
  use(plots[3].pos, 0.5)
  await sendFence()
  assert.ok(ageIs(wheat.pos, 7), 'beyond-max bone meal changed mature wheat')
  assert.ok(ageIs(plots[3].pos, 0), 'bone meal changed nether wart age')
  for (const next of [1, 2]) {
    use(cocoa, 0.5)
    await wait(() => ageIs(cocoa, next), 'cocoa did not gain exactly one stage')
  }
  use(cocoa, 0.5)
  await sendFence()
  assert.ok(ageIs(cocoa, 2) && clients.every(client =>
    client.bot.blockAt(cocoa)?.getProperties()?.facing === 'west'), 'mature cocoa changed')
  console.log(`PASS ${actor.version}: cocoa bone meal increments once and preserves facing.`)
  const creativeBeet = plots[4].pos
  const survivalBeet = plots[5].pos
  for (let attempts = 0; attempts < 24 && !ageIs(creativeBeet, 3); attempts++) {
    const before = age(actor, creativeBeet)
    use(creativeBeet, 0.5)
    await sendFence()
    const after = age(actor, creativeBeet)
    assert.ok(after === before || after === before + 1, 'beetroot bonemeal jumped more than one age')
    assert.ok(ageIs(creativeBeet, after), 'Creative beetroot differs from observer')
  }
  assert.ok(ageIs(creativeBeet, 3), 'Creative beetroot did not reach age three')
  // The held stack was introduced by a Creative packet. Do not gain
  // authoritative Survival provenance just by changing game mode.
  const carrots = plots[1].pos
  const retainedAge = age(actor, carrots)
  assert.ok(retainedAge < 7)
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival for refusal control')
  await sendFence()
  use(carrots, 0.5)
  use(survivalBeet, 0.5)
  use(pumpkin, 0.5)
  await sendFence()
  assert.ok(ageIs(pumpkin, 0), 'untrusted bone meal grew the pumpkin stem')
  assert.ok(ageIs(carrots, retainedAge), 'untrusted Creative-origin bone meal grew a crop in Survival')
  assert.ok(ageIs(survivalBeet, 0), 'untrusted Creative-origin bone meal grew the Survival beetroot')

  actor.bot.chat('/gamemode creative')
  await wait(() => actor.bot.game.gameMode === 'creative', 'could not clear the client-provided hotbar')
  for (const slot of [0, 1, 2]) provision(null, slot)
  select(0)
  await sendFence()
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival for trusted bone meal')
  await sendFence()
  actor.bot.chat('/morecore test-item bone_meal 32')
  await sendFence()
  positionPacket(actor, [x + 2, 4, 5.5], true)
  const meal = () => actor.bot.inventory.slots[36]
  await wait(() => meal()?.name === 'bone_meal' && meal().count === 32,
    'did not collect the authoritative Bone Meal fixture')
  positionPacket(actor, anchor, true)
  await sendFence()

  // An unsupported, already mature, or empty location must spend nothing.
  use(plots[3].pos, 0.5)
  use(creativeBeet, 0.5)
  use(creativeBeet.offset(0, 1, 0), 0.5)
  await sendFence()
  assert.equal(meal().count, 32)
  assert.ok(ageIs(creativeBeet, 3) && ageIs(survivalBeet, 0))

  let noGrowth = 0
  let accepted = 0
  for (let attempts = 0; attempts < 24 && !ageIs(survivalBeet, 3); attempts++) {
    const before = age(actor, survivalBeet)
    const sequence = ++actor.sequence
    const count = meal().count
    use(survivalBeet, 0.5, sequence)
    await wait(() => meal()?.count === count - 1, 'valid Survival beetroot use did not spend exactly one bone meal')
    await sendFence()
    accepted++
    const after = age(actor, survivalBeet)
    assert.ok(after === before || after === before + 1, 'Survival beetroot jumped more than one age')
    assert.ok(ageIs(survivalBeet, after), 'Survival beetroot differs from observer')
    if (after === before) noGrowth++
    if (!actor.legacy && attempts === 0) {
      use(survivalBeet, 0.5, sequence)
      await sendFence()
      assert.equal(meal().count, count - 1, 'replayed bone-meal packet spent another item')
      assert.ok(ageIs(survivalBeet, after), 'replayed bone-meal packet grew the beetroot')
    }
  }
  assert.ok(ageIs(survivalBeet, 3), 'Survival beetroot did not reach age three')
  use(survivalBeet, 0.5)
  await sendFence()
  assert.equal(meal().count, 32 - accepted, 'mature beetroot spent another bone meal')
  let stemUses = 0
  for (const { crop, pos } of stemPlots) {
    for (let attempts = 0; attempts < 4 && !ageIs(pos, 7); attempts++) {
      const before = meal().count
      await grow(pos, age(actor, pos))
      await wait(() => meal()?.count === before - 1, 'trusted stem fertilization used the wrong count')
      stemUses++
    }
    assert.ok(has(pos, crop) && ageIs(pos, 7), 'stem failed to mature without changing identity')
    use(pos, 0.5)
    await sendFence()
    assert.equal(meal().count, 32 - accepted - stemUses, 'mature stem consumed bone meal')
  }
  console.log(`PASS ${actor.version}: melon and pumpkin stems mature without fruit; trusted bone meal consumed once per use.`)
  if (stemHarvest) {
    for (const { crop, item, pos, soilAt } of stemPlots) {
      await aimAtStem(pos)
      select(0) // still holds authoritative bone meal; not an empty main hand
      await sendFence()
      digStem(pos)
      await sendFence()
      assert.ok(has(pos, crop) && ageIs(pos, 7), 'held item entered the bare-hand stem path')
      select(8)
      await sendFence()
      digStem(pos)
      await wait(() => has(pos, 'air'), 'accepted stem break did not remove the stem on both clients')
      await sendFence()
      assert.ok(has(soilAt, 'farmland'), 'breaking a stem changed its support')
      const expected = dropsAt(actor, pos)
      assert.ok(expected.length <= 1 && expected.every(stack => stack && stack[0] === item &&
        stack[1] >= 1 && stack[1] <= 3), 'stem drop not in the vanilla 0–3 seed range')
      assert.deepEqual(dropsAt(viewer, pos), expected, 'observer saw different stem loot')
      console.log(`PASS ${actor.version}: ${crop} left ${expected[0]?.[1] ?? 0} matching seeds after a bare-hand break.`)
    }
  }
  console.log(`PASS ${actor.version}: Creative controls and trusted Survival beetroot age 3; ${accepted} exact uses, ${noGrowth} accepted without growth, no spend on rejection or replay.`)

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
