// Exercise opt-in natural growth of loaded crops with real loopback clients.
// Run: MC_PLAIN_NATURAL_CROPS_BINARY=/path/to/morecore node tools/bots/plain-natural-crops.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-natural-crops-'))
const binary = process.env.MC_PLAIN_NATURAL_CROPS_BINARY
  ? resolve(process.env.MC_PLAIN_NATURAL_CROPS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const berryFood = process.env.MC_PLAIN_BERRY_FOOD === '1'
const berryPlanting = process.env.MC_PLAIN_BERRY_PLANTING === '1'
const berryHarvest = berryPlanting || berryFood || process.env.MC_PLAIN_BERRY_HARVEST === '1'
const berryGrowth = berryHarvest || process.env.MC_PLAIN_BERRY_GROWTH === '1'
const attachedHarvest = process.env.MC_PLAIN_ATTACHED_STEM_HARVEST === '1'
const fruitHarvest = process.env.MC_PLAIN_RIPE_FRUIT_HARVEST === '1'
const stemFruit = fruitHarvest || attachedHarvest || process.env.MC_PLAIN_STEM_FRUIT === '1'
assert.ok(!(berryGrowth && stemFruit) && !(attachedHarvest && fruitHarvest) && !(berryFood && berryPlanting), 'choose one specialized growth fixture')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `CropGrowActor${index}`, level: 3 },
  { version, index, name: `CropGrowViewer${index}`, level: 3 }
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

async function launch (label, experimental, dimension, night) {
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
  await writeFile(join(cwd, 'morecore.toml'), `[world]\ndimension = "${dimension}"\nnatural-crop-growth-chance-denominator = 1\n` +
    (experimental ? 'experimental-natural-crop-growth = true\n' : '') +
    (label === 'stem-fruit-on' || attachedHarvest || fruitHarvest ? 'experimental-stem-fruit = true\n' : '') +
    (berryGrowth ? 'experimental-crop-soil = true\n' : '') +
    (berryHarvest ? 'experimental-ground-items = true\n' : '') +
    (label === 'berry-harvest-on' || label === 'berry-food-on' || berryPlanting ? 'experimental-sweet-berry-harvest = true\n' : '') +
    (berryFood ? 'experimental-vitals = true\n' : '') +
    (berryPlanting ? 'experimental-survival-berry-planting = true\n' : '') +
    (label === 'berry-food-on' ? 'experimental-food = true\n' : '') +
    (attachedHarvest || fruitHarvest ? 'experimental-ground-items = true\n' : '') +
    (fruitHarvest ? 'experimental-survival-mining = true\n' : '') +
    (label === 'fruit-harvest-on' ? 'experimental-ripe-fruit-harvest = true\n' : '') +
    (label === 'attached-harvest-on' ? 'experimental-stem-harvest = true\n' : ''))
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined, fruitEnabled: label === 'stem-fruit-on' || attachedHarvest || fruitHarvest, harvestEnabled: label === 'attached-harvest-on' || label === 'berry-harvest-on' || label === 'berry-food-on' || berryPlanting, foodEnabled: label === 'berry-food-on', fruitHarvestEnabled: label === 'fruit-harvest-on' }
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
  if (night) {
    proc.stdin.write('time set night\n')
    await until(() => server.lines.some(line => line.includes('commands.time.set')),
      'night fixture time not confirmed', () => problem(server))
  }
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
  return state?.error ?? server.error ?? (server.done ? new Error('Natural crops fixture unexpectedly stopped') : undefined)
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

async function check (server, actor, viewer, enabled, dimension, night) {
  const x = 15.5 + Number(actor.name.at(-1)) * 160
  const surface = dimension === 'nether' ? 64 : 4
  const anchor = [x, surface, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mcgrow_${state.name}_${++state.fence}`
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
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === (dimension === 'nether' ? 'netherrack' : 'grass_block'),
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 5, surface, 9.5])])
  const corner = new Vec3(Math.floor(x), surface, 7)
  const plots = [
    { soilAt: corner, soil: 'farmland', item: 'wheat_seeds', crop: 'wheat', kind: 'open' },
    { soilAt: corner.offset(1, 0, 0), soil: 'farmland', item: 'carrot', crop: 'carrots', kind: 'open' },
    { soilAt: corner.offset(2, 0, 0), soil: 'farmland', item: 'wheat_seeds', crop: 'wheat', kind: 'covered' },
    { soilAt: corner.offset(3, 0, 0), soil: 'stone', item: 'wheat_seeds', crop: 'wheat', kind: 'wrong' },
    { soilAt: corner.offset(-1, 0, 0), soil: 'farmland', item: 'beetroot_seeds', crop: 'beetroots', kind: 'open' },
    { soilAt: corner.offset(-2, 0, 0), soil: 'farmland', item: 'beetroot_seeds', crop: 'beetroots', kind: 'covered' },
    { soilAt: corner.offset(-3, 0, 0), soil: 'stone', item: 'beetroot_seeds', crop: 'beetroots', kind: 'wrong' },
    { soilAt: corner.offset(0, 0, -3), soil: 'soul_sand', item: 'nether_wart', crop: 'nether_wart', kind: 'covered' },
    { soilAt: corner.offset(1, 0, -3), soil: 'soul_soil', item: 'nether_wart', crop: 'nether_wart', kind: 'wrong' }
  ].map(plot => ({ ...plot, pos: plot.soilAt.offset(0, 1, 0) }))
  const cocoaLog = corner.offset(1, 0, 2)
  const cocoa = cocoaLog.offset(1, 0, 0)
  plots.push({ soilAt: cocoaLog, soil: 'jungle_log', item: 'cocoa_beans', crop: 'cocoa', pos: cocoa, direction: 5 })
  const stems = [
    { soilAt: corner.offset(-2, 0, 1), soil: 'farmland', item: 'melon_seeds', crop: 'melon_stem' },
    { soilAt: corner.offset(-1, 0, 1), soil: 'farmland', item: 'pumpkin_seeds', crop: 'pumpkin_stem' },
    { soilAt: corner.offset(0, 0, 1), soil: 'stone', item: 'melon_seeds', crop: 'melon_stem' }
  ].map(plot => ({ ...plot, pos: plot.soilAt.offset(0, 1, 0) }))
  const firstStem = plots.length
  plots.push(...stems)
  const Item = prismarineItem(actor.bot.registry)
  const clients = [actor, viewer]
  const has = (pos, name) => clients.every(state => state.bot.blockAt(pos)?.name === name)
  const age = (state, pos) => Number(state.bot.blockAt(pos)?.getProperties()?.age)
  const ageIs = (pos, expected) => clients.every(state => age(state, pos) === expected)
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const provision = (itemName, slot) => {
    const item = new Item(actor.bot.registry.itemsByName[itemName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    // Match modern Creative client prediction; this raw write has no slot echo.
    if (berryPlanting && !actor.legacy) actor.bot._setSlot(36 + slot, item)
    select(slot)
  }
  const use = (support, direction = 1) => actor.bot._client.write('block_place', {
    hand: 0, location: support, direction, cursorX: 0.5,
    cursorY: direction === 1 ? 1 : 0.5, cursorZ: direction === 3 ? 1 : 0.5,
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const place = async (item, support, target, direction = 1) => {
    provision(item, 0)
    use(support, direction)
    await wait(() => has(target, item), `did not place ${item} at ${target}`)
  }
  if (berryGrowth) {
    const open = corner.offset(0, 1, 0)
    const covered = open.offset(2, 0, 0)
    const wrong = open.offset(-2, 0, 0)
    const newBush = open.offset(-1, 0, 1)
    const otherPlot = open.offset(-1, 0, 2)
    const roof = covered.offset(0, 1, 0)
    const soilAt = pos => pos.offset(0, -1, 0)
    const write = async (pos, name) => {
      actor.bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} ${name}`)
      await wait(() => has(pos, name), `berry fixture did not set ${name} at ${pos}`)
    }
    const cut = async pos => {
      select(7)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => has(pos, 'air'), `could not break ${pos}`)
    }
    await write(roof, 'stone')
    await write(soilAt(wrong), 'stone')
    await place('grass_block', soilAt(open).offset(0, -1, 0), soilAt(open))
    await place('farmland', soilAt(covered).offset(0, -1, 0), soilAt(covered))
    if (berryPlanting) {
      await place('grass_block', soilAt(newBush).offset(0, -1, 0), soilAt(newBush))
      await place('farmland', soilAt(otherPlot).offset(0, -1, 0), soilAt(otherPlot))
      // Keep newly planted controls at age zero independent of random crop ticks.
      for (const plot of [newBush, otherPlot]) await write(plot.offset(0, 3, 0), 'stone')
    }
    const berries = 'sweet_berry_bush'
    const progress = clients.map(state => {
      const ages = [[], []]
      state.bot.on('blockUpdate', (old, next) => {
        if (old?.name !== berries || next?.name !== berries) return
        const index = [open, covered].findIndex(pos => pos.equals(next.position))
        const before = Number(old.getProperties()?.age)
        const after = Number(next.getProperties()?.age)
        if (index >= 0 && before !== after) ages[index].push([before, after])
      })
      return ages
    })
    provision('sweet_berries', 1)
    use(soilAt(wrong))
    await sendFence()
    assert.ok(has(wrong, 'air'), 'berry bush planted on stone')
    for (const pos of [open, covered]) {
      use(soilAt(pos))
      await wait(() => has(pos, berries), 'sweet berries could not be planted')
    }
    if (!enabled || night) {
      await sleep(1800)
      assert.ok(ageIs(open, 0) && ageIs(covered, 0) && progress.every(ages => ages.every(edges => !edges.length)))
      console.log(`PASS ${actor.version}: berry bushes stay age 0 ${night ? 'at night' : 'without the growth flag'}.`)
      return
    }
    await wait(() => ageIs(open, 3), 'open berry bush did not mature', 15_000)
    assert.ok(ageIs(covered, 0), 'covered bush matured in no trusted light')
    if (berryHarvest) {
      // Shade only this plot; the other versions in the same world still need daylight.
      await write(open.offset(0, 2, 0), 'stone')
      await sendFence()
      const loot = clients.map(state => {
        const ids = new Set()
        const entries = new Map()
        state.bot._client.on('spawn_entity', packet => {
          if (packet.type === state.bot.registry.entitiesByName.item.id) ids.add(packet.entityId)
        })
        state.bot._client.on('entity_metadata', packet => {
          const key = state.legacy ? 7 : 8
          const stack = packet.metadata.find(entry => entry.key === key && entry.value?.itemCount)?.value
          if (stack) entries.set(packet.entityId, [state.bot.registry.items[stack.itemId]?.name, stack.itemCount])
        })
        return { ids, entries }
      })
      // Remove the Creative source seedlings before evaluating real pickup.
      actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(null) })
      if (berryPlanting && !actor.legacy) actor.bot._setSlot(37, null)
      if (berryPlanting) provision('sweet_berries', 6)
      provision('stick', 2)
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'could not test berry picking in Survival')
      positionPacket(actor, [open.x + 0.5, surface, open.z + 2.5], true)
      await sendFence()
      const pick = (pos, hand = 0, sequence = ++actor.sequence) => actor.bot._client.write('block_place', {
        hand, location: pos, direction: 3, cursorX: 0.5, cursorY: 0.5, cursorZ: 1,
        insideBlock: false, worldBorderHit: false, sequence
      })
      pick(open) // holding the stick
      select(7)
      await sendFence()
      pick(open, 1)
      pick(covered)
      await sendFence()
      assert.ok(ageIs(open, 3) && ageIs(covered, 0) && loot.every(l => l.ids.size === 0),
        'wrong hand, held item or young bush unexpectedly harvested')
      const request = ++actor.sequence
      pick(open, 0, request)
      if (!server.harvestEnabled) {
        await sendFence()
        assert.ok(ageIs(open, 3) && loot.every(l => l.ids.size === 0), 'berry picking enabled without its own flag')
        console.log(`PASS ${actor.version}: mature berry picking remains separately off by default.`)
        return
      }
      await wait(() => ageIs(open, 1) && loot.every(({ ids, entries }) => [...ids].some(id => entries.has(id))),
        'berry picking did not reset the mature bush and emit a real stack')
      await sendFence()
      assert.ok(loot.every(l => l.ids.size === 1), 'one berry interaction must produce one stack')
      const [own, remote] = loot.map(({ ids, entries }) => entries.get([...ids][0]))
      assert.deepEqual(own, remote, 'actor and observer differ on berry loot')
      assert.equal(own[0], 'sweet_berries')
      assert.ok(own[1] >= 2 && own[1] <= 3)
      pick(open, 0, request)
      pick(open)
      await sendFence()
      assert.ok(ageIs(open, 1) && loot.every(l => l.ids.size === 1) && ageIs(covered, 0), 'repeat pick changed a young bush')
      assert.ok(has(soilAt(open), 'grass_block'), 'harvest changed bush support')
      positionPacket(actor, [open.x + 0.5, open.y, open.z + 0.5], true)
      const untrustedSlot = 42
      const picked = () => actor.bot.inventory.items().find(item =>
        item.name === 'sweet_berries' && (!berryPlanting || item.slot !== untrustedSlot))
      await wait(() => picked()?.count === own[1], 'mature berry loot was not collectible')
      console.log(`PASS ${actor.version}: empty main hand picks exactly one collectible 2–3 berry stack, resets age 3→1 and cannot duplicate or affect young bushes.`)
      if (berryPlanting) {
        const useSeed = (support, { hand = 0, direction = 1, sequence = ++actor.sequence } = {}) =>
          actor.bot._client.write('block_place', {
            hand, location: support, direction, cursorX: 0.5,
            cursorY: direction === 1 ? 1 : 0.5, cursorZ: direction === 3 ? 1 : 0.5,
            insideBlock: false, worldBorderHit: false, sequence
          })
        select(6)
        await sendFence()
        assert.equal(actor.bot.inventory.slots[untrustedSlot]?.name, 'sweet_berries', 'missing Creative-origin control')
        useSeed(soilAt(newBush))
        await sendFence()
        assert.ok(has(newBush, 'air') && actor.bot.inventory.slots[untrustedSlot]?.count === 1,
          'Creative-origin berry worked or was consumed in strict Survival')
        const slot = picked().slot
        assert.ok(slot >= 36 && slot < 45, 'trusted berry did not land in hotbar')
        select(slot - 36)
        await sendFence()
        useSeed(soilAt(wrong))
        useSeed(soilAt(newBush), { direction: 3 })
        useSeed(soilAt(newBush), { hand: 1 })
        await sendFence()
        assert.ok(has(wrong, 'air') && has(newBush, 'air') && picked()?.count === own[1],
          'wrong soil, face or hand changed a plot or spent a berry')
        const plantSequence = ++actor.sequence
        useSeed(soilAt(newBush), { sequence: plantSequence })
        await wait(() => has(newBush, berries) && ageIs(newBush, 0) && picked()?.count === own[1] - 1,
          'fresh harvested berry did not plant or did not cost exactly one item')
        useSeed(soilAt(newBush))
        useSeed(soilAt(otherPlot), { sequence: plantSequence })
        await sendFence()
        if (!actor.legacy) {
          assert.ok(has(otherPlot, 'air') && picked()?.count === own[1] - 1,
            'stale modern packet planted a second berry on different soil')
          useSeed(soilAt(otherPlot))
        }
        await wait(() => ageIs(otherPlot, 0) && (picked()?.count ?? 0) === own[1] - 2,
          'second valid farmland planting spent the wrong amount')
        assert.ok(has(wrong, 'air') && ageIs(newBush, 0) && loot.every(l => l.ids.size === 1))
        console.log(`PASS ${actor.version}: replants two harvested berries on grass/farmland, one each, not Creative-origin or invalid faces/soil.`)
      }
      if (berryFood) {
        const vitals = []
        actor.bot._client.on('update_health', packet => vitals.push(packet))
        const observed = (food, saturation) => vitals.at(-1)?.food === food &&
          Math.abs(vitals.at(-1).foodSaturation - saturation) < 0.0001
        actor.bot.chat('/morecore test-vitals exhaust 20')
        await wait(() => observed(20, 0), 'could not exhaust saturation')
        actor.bot.chat('/morecore test-vitals exhaust 8')
        await wait(() => observed(18, 0), 'could not set two hunger points missing')
        const slot = picked().slot
        assert.ok(slot >= 36 && slot < 45, 'harvested stack did not land in hotbar')
        select(slot - 36)
        await sendFence()
        const before = vitals.length
        actor.bot._client.write('use_item', {
          hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 0 }
        })
        await sleep(900)
        assert.ok(picked()?.count === own[1] && vitals.length === before,
          'berry use committed before the 32-tick interval')
        if (server.foodEnabled) {
          await wait(() => picked()?.count === own[1] - 1 && observed(20, 0.4),
            'harvested sweet berry did not restore exactly two food and 0.4 saturation')
        }
        await sleep(1800)
        await sendFence()
        assert.ok(picked()?.count === own[1] - Number(server.foodEnabled) &&
          vitals.length === before + Number(server.foodEnabled),
        'berry use duplicated or worked without its separate food opt-in')
        console.log(`PASS ${actor.version}: harvested sweet berries ${server.foodEnabled ? 'restore 2 hunger and 0.4 saturation once' : 'remain uneaten with food off'}.`)
      }
      return
    }
    await cut(roof)
    await wait(() => ageIs(covered, 3), 'uncovered berry bush did not mature', 15_000)
    for (const ages of progress) assert.deepEqual(ages, [[[0, 1], [1, 2], [2, 3]], [[0, 1], [1, 2], [2, 3]]])
    await cut(soilAt(covered))
    await wait(() => has(covered, 'air'), 'direct soil removal did not clear the berry bush')
    assert.ok(has(open, berries) && ageIs(open, 3) && has(wrong, 'air'), 'neighboring healthy or rejected plots changed')
    console.log(`PASS ${actor.version}: daylight berries grow on grass and newly uncovered farmland through exact ages 0→3; stone rejects planting, direct support loss clears only its bush.`)
    return
  }
  if (stemFruit) {
    const write = async (pos, name) => {
      actor.bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} ${name}`)
      await wait(() => has(pos, name), `stem fixture did not set ${name} at ${pos}`)
    }
    const breakAt = async (pos, newName = 'air') => {
      select(7)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => has(pos, newName), `stem fixture could not break ${pos}`)
    }
    const mel = corner.offset(0, 1, 0)
    const pum = corner.offset(0, 1, 4)
    const fruitAt = pos => pos.offset(1, 0, 0)
    const opposite = pos => pos.offset(-1, 0, 0)
    // Only the east target is ever possible. Start melon on the last x
    // column of its chunk and the fruit's soil in the next loaded chunk.
    for (const pos of [mel, pum]) {
      for (const cell of [opposite(pos), pos.offset(0, 0, -1), pos.offset(0, 0, 1)]) await write(cell, 'stone')
    }
    // A solid future fruit substrate may still be illegal (stone).
    const pumpkinFruitSoil = fruitAt(pum).offset(0, -1, 0)
    await write(fruitAt(mel).offset(0, -1, 0), 'dirt')
    await write(pumpkinFruitSoil, 'stone')
    positionPacket(viewer, [x + 1, mel.y, mel.z + 0.5], false)
    await sendFence(viewer)
    positionPacket(actor, [x, surface, 8.5], true)
    await sendFence(actor)
    for (const [pos, seed, stem] of [[mel, 'melon_seeds', 'melon_stem'], [pum, 'pumpkin_seeds', 'pumpkin_stem']]) {
      const soil = pos.offset(0, -1, 0)
      await place('farmland', soil.offset(0, -1, 0), soil)
      provision(seed, 1)
      use(soil)
      await wait(() => has(pos, stem), 'stem fixture did not plant')
      await wait(() => ageIs(pos, 7), 'stem did not reach mature unattached age')
    }
    await sleep(900)
    assert.ok(has(fruitAt(mel), 'air') && ageIs(mel, 7), 'grew a colliding melon inside player')
    assert.ok(has(fruitAt(pum), 'air') && ageIs(pum, 7), 'grew a pumpkin on stone')
    positionPacket(viewer, [x + 5, surface, 9.5], true)
    await sendFence(viewer)
    await write(pumpkinFruitSoil, 'dirt')
    const attached = (pos, type) => has(pos, 'attached_' + type + '_stem') &&
      clients.every(c => c.bot.blockAt(pos)?.getProperties()?.facing === 'east')
    if (!server.fruitEnabled) {
      await sleep(1500)
      assert.ok(has(fruitAt(mel), 'air') && has(fruitAt(pum), 'air') && ageIs(mel, 7) && ageIs(pum, 7))
      console.log(`PASS ${actor.version}: natural stems grow through age 7 with the separate fruit flag off, but do not produce fruit.`)
      return
    }
    await wait(() => has(fruitAt(mel), 'melon') && has(fruitAt(pum), 'pumpkin')
      && attached(mel, 'melon') && attached(pum, 'pumpkin'), 'both fruits and their exact attachments did not appear')
    if (attachedHarvest || fruitHarvest) {
      const byClient = clients.map(state => {
        const drops = []
        const metadata = []
        state.bot._client.on('spawn_entity', packet => {
          if (packet.type === state.bot.registry.entitiesByName.item.id) drops.push(packet)
        })
        state.bot._client.on('entity_metadata', packet => metadata.push(packet))
        return { state, drops, metadata }
      })
      const lootAt = ({ state, drops, metadata }, pos) => {
        const ids = new Set(drops.filter(p => Math.abs(p.x - (pos.x + 0.375)) <= 0.125
          && Math.abs(p.z - (pos.z + 0.5)) <= 0.125 && Math.abs(p.y - pos.y) <= 0.75).map(p => p.entityId))
        return [...ids].map(id => {
          const key = state.legacy ? 7 : 8
          const stack = metadata.find(packet => packet.entityId === id &&
            packet.metadata.some(entry => entry.key === key && entry.value?.itemCount))
            ?.metadata.find(entry => entry.key === key)?.value
          return stack && [state.bot.registry.items[stack.itemId]?.name, stack.itemCount]
        })
      }
      if (fruitHarvest) {
        // Shade only these stems; the other protocol clients are still growing theirs.
        for (const stem of [mel, pum]) await write(stem.offset(0, 2, 0), 'stone')
        select(7)
        actor.bot.chat('/gamemode survival')
        await wait(() => actor.bot.game.gameMode === 'survival', 'could not test timed fruit harvest in Survival')
        const dig = (pos, status) => actor.bot._client.write('block_dig', {
          status, location: pos, face: 3, sequence: ++actor.sequence
        })
        for (const [stem, type] of [[mel, 'melon'], [pum, 'pumpkin']]) {
          const pos = fruitAt(stem)
          positionPacket(actor, [pos.x + 0.5, surface, pos.z + 2.5], true)
          await sendFence()
          dig(pos, 0)
          dig(pos, 2)
          await sendFence()
          assert.ok(has(pos, type) && attached(stem, type) &&
            byClient.every(observer => lootAt(observer, pos).length === 0),
          'premature stop harvested ripe fruit')
          dig(pos, 0)
          await sleep(2000)
          dig(pos, 2)
          if (!server.fruitHarvestEnabled) {
            await sendFence()
            assert.ok(has(pos, type) && attached(stem, type) &&
              byClient.every(observer => lootAt(observer, pos).length === 0),
            'ripe fruit harvest was enabled by ordinary mining alone')
            continue
          }
          await wait(() => has(pos, 'air') && ageIs(stem, 7) && byClient.every(observer =>
            lootAt(observer, pos).length === 1 && lootAt(observer, pos)[0]),
          'legal timed break did not restore its stem and emit one fruit stack')
          const [[own], [remote]] = byClient.map(observer => lootAt(observer, pos))
          assert.deepEqual(own, remote, 'actor and observer differ on ripe fruit loot')
          assert.equal(own[0], type === 'melon' ? 'melon_slice' : 'pumpkin')
          assert.ok(type === 'melon' ? own[1] >= 3 && own[1] <= 7 : own[1] === 1)
          dig(pos, 2)
          await sendFence()
          assert.ok(byClient.every(observer => lootAt(observer, pos).length === 1),
            'a repeated stop minted a second ripe fruit stack')
          positionPacket(actor, [pos.x + 0.5, pos.y, pos.z + 0.5], true)
          await wait(() => actor.bot.inventory.items().find(item => item.name === own[0])?.count === own[1],
            'timed harvest loot was not collectible')
        }
        console.log(`PASS ${actor.version}: timed empty-hand fruit harvest ${server.fruitHarvestEnabled ? 'drops collectible slices or a pumpkin and restores its stem exactly once' : 'stays off under generic mining'}.`)
        return
      }
      for (const pos of [mel, pum]) await write(pos.offset(0, 0, 1), 'air')
      provision('stick', 2)
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'could not test attached stem in Survival')
      const dig = (pos, sequence = ++actor.sequence) => actor.bot._client.write('block_dig', {
        status: 0, location: pos, face: 3, sequence
      })
      for (const [pos, fruit] of [[mel, 'melon'], [pum, 'pumpkin']]) {
        positionPacket(actor, [pos.x + 0.5, surface, pos.z + 2.5], true)
        select(2)
        await sendFence()
        dig(pos)
        await sendFence()
        assert.ok(attached(pos, fruit), 'held item entered bare-hand harvesting')
        select(7)
        await sendFence()
        const sequence = ++actor.sequence
        dig(pos, sequence)
        if (server.harvestEnabled) {
          await wait(() => has(pos, 'air'), 'bare hand could not remove attached stem')
          dig(pos, sequence)
          await sendFence()
        } else {
          await sendFence()
          assert.ok(attached(pos, fruit), 'harvesting was enabled without its own flag')
        }
        const seed = fruit + '_seeds'
        const [own, remote] = byClient.map(observer => lootAt(observer, pos))
        assert.deepEqual(own, remote, 'actor and observer differ on loot')
        assert.ok(own.length <= 1 && own.every(stack => stack && stack[0] === seed && stack[1] >= 1 && stack[1] <= 3),
          'attached stem drop is not a single 0–3 species-matching seed stack')
        if (!server.harvestEnabled) assert.deepEqual(own, [])
        assert.ok(has(fruitAt(pos), fruit) && has(pos.offset(0, -1, 0), 'farmland'),
          'harvesting changed the fruit or soil')
      }
      console.log(`PASS ${actor.version}: attached stem harvest ${server.harvestEnabled ? 'drops 0–3 matching seeds with empty hand and leaves its fruit' : 'is separately off by default'}.`)
      return
    }
    await write(opposite(mel), 'air')
    assert.ok(attached(mel, 'melon'), 'wrong-side edit detached a healthy crop')
    // Pause only fruit probes while observing the detached state.
    actor.bot.chat('/time set night')
    await sendFence(actor)
    await breakAt(fruitAt(mel))
    await wait(() => has(mel, 'melon_stem') && ageIs(mel, 7), 'breaking facing fruit did not reset the stem')
    assert.ok(attached(pum, 'pumpkin'), 'breaking melon changed an unrelated attachment')
    await breakAt(pum.offset(0, -1, 0))
    await wait(() => has(pum, 'air'), 'attached pumpkin stem remained over removed farmland')
    assert.ok(has(fruitAt(pum), 'pumpkin'), 'removing stem support disturbed the fruit')
    await write(opposite(mel), 'stone')
    actor.bot.chat('/time set day')
    await sendFence(actor)
    await wait(() => has(fruitAt(mel), 'melon') && attached(mel, 'melon'), 'age 7 stem did not fruit again')
    console.log(`PASS ${actor.version}: ripe stems grow exactly one adjacent fruit with correct facing, use legal soil and clear player space, detach on fruit/root loss, and re-fruit.`)
    return
  }
  const [wheat, carrots, covered, wrong, beetroot, coveredBeet, wrongBeet, wart, wrongWart] = plots
  const head = covered.pos.offset(0, 1, 0)
  const beetHead = coveredBeet.pos.offset(0, 1, 0)
  const wartHead = wart.pos.offset(0, 1, 0)
  const wall = head.offset(0, 0, -1)
  for (const cap of [head, beetHead, wartHead]) {
    const capWall = cap.offset(0, 0, -1)
    for (let y = surface; y <= surface + 2; y++) {
      const at = new Vec3(capWall.x, y, capWall.z)
      await place('stone', at.offset(0, -1, 0), at)
    }
    await place('stone', capWall, cap, 3)
  }

  const edges = clients.map(state => {
    const history = plots.map(() => [])
    state.bot.on('blockUpdate', (old, next) => {
      if (!old || !next) return
      const index = plots.findIndex(({ pos, crop }) => pos.equals(next.position) &&
        old.name === crop && next.name === crop)
      if (index < 0) return
      const before = Number(old.getProperties().age)
      const after = Number(next.getProperties().age)
      if (before !== after) history[index].push([before, after])
    })
    return history
  })
  // Plant in known light and leave the crop-soil experiment off so that the
  // purposely invalid historical stone placement is a real test specimen.
  for (const { soilAt, soil, item, crop, pos, direction = 1 } of plots) {
    await place(soil, soilAt.offset(0, -1, 0), soilAt)
    provision(item, 1)
    use(soilAt, direction)
    await wait(() => has(pos, crop), `failed to plant ${crop} on ${soil}`)
  }
  await sendFence()
  if (!enabled) {
    await sleep(1800)
    assert.ok(plots.every(({ pos }) => ageIs(pos, 0)), 'default-off natural growth changed age')
    assert.ok(edges.every(history => history.every(list => list.length === 0)))
    console.log(`PASS ${actor.version}: without natural growth opt-in, no planted crop age changes.`)
    return
  }

  await wait(() => ageIs(wart.pos, 3), 'covered wart did not reach age three on soul sand', 20_000)
  await wait(() => ageIs(cocoa, 2), 'cocoa did not mature on jungle log', 20_000)
  for (const history of edges) assert.deepEqual(history[9], [[0, 1], [1, 2]], 'cocoa skipped a stage')
  console.log(`PASS ${actor.version}: natural cocoa grew on its side support in ${dimension} (night=${night}).`)
  const wartStages = [[0, 1], [1, 2], [2, 3]]
  assert.ok(has(wartHead, 'stone') && has(wart.soilAt, 'soul_sand'))
  assert.ok(ageIs(wrongWart.pos, 0))
  for (const history of edges) {
    assert.deepEqual(history[7], wartStages, 'wart age transitions were not exactly 0→1→2→3')
    assert.deepEqual(history[8], [], 'wart grew on soul soil')
  }

  if (dimension !== 'overworld' || night) {
    assert.ok(plots.slice(0, 7).every(({ pos }) => ageIs(pos, 0)),
      'ordinary crops grew outside supported daylight Overworld conditions')
    assert.ok(edges.every(history => history.slice(0, 7).every(list => list.length === 0)))
    assert.ok(stems.every(({ pos }) => ageIs(pos, 0)))
    assert.ok(edges.every(history => history.slice(firstStem).every(list => list.length === 0)))
    console.log(`PASS ${actor.version}: covered Nether wart matured in ${night ? 'Overworld night' : dimension}; soul soil and ordinary daylight crops stayed age 0.`)
    return
  }
  await wait(() => ageIs(wheat.pos, 7) && ageIs(carrots.pos, 7) && ageIs(beetroot.pos, 3) &&
    ageIs(stems[0].pos, 7) && ageIs(stems[1].pos, 7),
    'open healthy crops did not mature in the deterministic test window', 20_000)
  const stages = Array.from({ length: 7 }, (_, age) => [age, age + 1])
  for (const history of edges) {
    assert.deepEqual(history[0], stages, 'wheat stages skipped, regressed, or duplicated')
    assert.deepEqual(history[1], stages, 'carrot stages skipped, regressed, or duplicated')
    assert.deepEqual(history[2], [], 'covered wheat grew')
    assert.deepEqual(history[3], [], 'wrong-soil wheat grew')
    assert.deepEqual(history[4], stages.slice(0, 3), 'beetroot stages skipped, regressed, or duplicated')
    assert.deepEqual(history[5], [], 'covered beetroot grew')
    assert.deepEqual(history[6], [], 'wrong-soil beetroot grew')
    assert.deepEqual(history[firstStem], stages, 'melon stem did not advance exactly one stage per success')
    assert.deepEqual(history[firstStem + 1], stages, 'pumpkin stem did not advance exactly one stage per success')
    assert.deepEqual(history[firstStem + 2], [], 'wrong-soil melon stem grew')
  }
  assert.ok(ageIs(covered.pos, 0) && ageIs(wrong.pos, 0) && ageIs(coveredBeet.pos, 0) && ageIs(wrongBeet.pos, 0))

  select(7)
  for (const cap of [head, beetHead]) {
    actor.bot._client.write('block_dig', { status: 0, location: cap, face: 1, sequence: ++actor.sequence })
    await wait(() => has(cap, 'air'), 'cover removal did not replicate')
  }
  await wait(() => clients.every(state => age(state, covered.pos) > 0),
    'crop remained dormant after its opaque overhead cover was removed', 10_000)
  await wait(() => ageIs(coveredBeet.pos, 3), 'beetroot did not reach age three after becoming uncovered', 10_000)
  await sleep(500)
  assert.ok(ageIs(wheat.pos, 7) && ageIs(carrots.pos, 7) && ageIs(wrong.pos, 0))
  assert.ok(edges.every(history => history[2][0]?.[0] === 0 && history[2][0]?.[1] === 1))
  assert.ok(edges.every(history => history[0].length === 7 && history[1].length === 7 && history[3].length === 0))
  assert.ok(ageIs(beetroot.pos, 3) && ageIs(wrongBeet.pos, 0))
  assert.ok(edges.every(history => history[4].length === 3 && history[5].length === 3 && history[6].length === 0))
  assert.ok(ageIs(stems[0].pos, 7) && ageIs(stems[1].pos, 7) && ageIs(stems[2].pos, 0))
  console.log(`PASS ${actor.version}: melon and pumpkin stems mature without fruit; wrong soil and attached conversion are absent.`)
  // Keep the chunk visible to both clients but remove its active players.
  // Replant under the cap, then take the cap off immediately before the
  // last Creative player switches to Spectator; there may be an initial tick.
  await place('stone', wall, head, 3)
  select(7)
  const dig = location => actor.bot._client.write('block_dig', {
    status: 0, location, face: 1, sequence: ++actor.sequence
  })
  dig(covered.pos)
  await wait(() => has(covered.pos, 'air'), 'could not prepare parked growth specimen')
  provision(covered.item, 1)
  use(covered.soilAt)
  await wait(() => has(covered.pos, covered.crop) && ageIs(covered.pos, 0), 'parked crop was not age zero')
  const spectator = async state => {
    state.bot.chat('/gamemode spectator')
    await wait(() => state.bot.game.gameMode === 'spectator', 'could not enter Spectator')
  }
  await spectator(viewer)
  select(7)
  dig(head)
  await spectator(actor)
  await wait(() => has(head, 'air') && age(actor, covered.pos) === age(viewer, covered.pos),
    'spectator clients could not see the uncovered crop')
  const paused = age(actor, covered.pos)
  assert.ok(Number.isInteger(paused) && paused < 7, 'specimen matured before both players were inactive')
  await sleep(900)
  assert.ok(ageIs(covered.pos, paused), 'a visible crop grew with only Spectators in its active area')
  actor.bot.chat('/gamemode creative')
  await wait(() => actor.bot.game.gameMode === 'creative' && age(actor, covered.pos) > paused &&
    age(actor, covered.pos) === age(viewer, covered.pos), 'crop did not resume when an active player returned', 10_000)
  console.log(`PASS ${actor.version}: wheat/carrots advance +1 through age 7 and beetroot through age 3; covered and wrong-soil stay age 0; removing cover restarts growth, spectator-only view pauses then active player resumes; covered wart grows separately on soul sand; observer agrees.`)
}

try {
  for (const [label, enabled, dimension, night] of (berryPlanting ? [
    ['berry-planting-on', true, 'overworld', false]
  ] : berryHarvest ? [
    ['berry-harvest-off', true, 'overworld', false],
    ['berry-harvest-on', true, 'overworld', false],
    ...(berryFood ? [['berry-food-on', true, 'overworld', false]] : [])
  ] : berryGrowth ? [
    ['berry-off', false, 'overworld', false],
    ['berry-night', true, 'overworld', true],
    ['berry-day', true, 'overworld', false]
  ] : fruitHarvest ? [
    ['fruit-harvest-off', true, 'overworld', false],
    ['fruit-harvest-on', true, 'overworld', false]
  ] : attachedHarvest ? [
    ['attached-harvest-off', true, 'overworld', false],
    ['attached-harvest-on', true, 'overworld', false]
  ] : stemFruit ? [
    ['stem-fruit-off', true, 'overworld', false],
    ['stem-fruit-on', true, 'overworld', false]
  ] : [
    ['default-off', false, 'overworld', false],
    ['overworld-day', true, 'overworld', false],
    ['overworld-night', true, 'overworld', true],
    ['nether-default-off', false, 'nether', false],
    ['nether', true, 'nether', false]
  ])) {
    const server = await launch(label, enabled, dimension, night)
    await Promise.all(versions.map((_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), enabled, dimension, night)))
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
