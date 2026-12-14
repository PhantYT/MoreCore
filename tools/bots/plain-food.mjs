// Exercise opt-in ordinary food with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_FOOD_BINARY=/path/to/morecore node tools/bots/plain-food.mjs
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
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-food-'))
const binary = process.env.MC_PLAIN_FOOD_BINARY
  ? resolve(process.env.MC_PLAIN_FOOD_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const variants = new Map([
  ['apple', [4, 2.4]],
  ['chorus_fruit', [4, 2.4]],
  ['baked_potato', [5, 6]],
  ['cooked_porkchop', [8, 12.8]],
  ['beetroot', [1, 1.2]],
  ['potato', [1, 0.6]],
  ['pumpkin_pie', [8, 4.8]],
  ['cooked_chicken', [6, 7.2000003]],
  ['cooked_rabbit', [5, 6]],
  ['cod', [2, 0.4]],
  ['salmon', [2, 0.4]],
  ['tropical_fish', [1, 0.2]],
  ['cooked_mutton', [6, 9.6]],
  ['cooked_cod', [5, 6]],
  ['cooked_salmon', [6, 9.6]],
  ['cookie', [2, 0.4]],
  ['glow_berries', [2, 0.4]],
  ['melon_slice', [2, 1.2]],
  ['mushroom_stew', [6, 7.2000003, 'bowl']],
  ['rabbit_stew', [10, 12, 'bowl']],
  ['beetroot_soup', [6, 7.2000003, 'bowl']],
  ['golden_carrot', [6, 14.400001]],
  ['dried_kelp', [1, 0.6, null, 16]],
  ['honey_bottle', [6, 1.2, 'glass_bottle', 40]],
  ['beef', [3, 1.8000001]],
  ['porkchop', [3, 1.8000001]],
  ['mutton', [2, 1.2]],
  ['rabbit', [3, 1.8000001]]
])
const testSaturatedRegen = process.env.MC_PLAIN_SATURATED_REGEN === '1'
const foodKind = process.env.MC_PLAIN_FOOD_ITEM ?? 'apple'
assert.ok(variants.has(foodKind), 'unknown food fixture item')
const [nutrition, saturation, remainder, useTicks = 32] = variants.get(foodKind)
const testChorus = foodKind === 'chorus_fruit'
const testHoneyAtCap = process.env.MC_PLAIN_FOOD_HONEY_AT_CAP === '1'
const testHoney = foodKind === 'honey_bottle'
const testHoneyOffhandGlass = process.env.MC_PLAIN_FOOD_HONEY_OFFHAND_GLASS === '1'
const initialCount = testHoneyOffhandGlass ? 3 : remainder && !testHoney ? 1 : 2
const offhand = process.env.MC_PLAIN_FOOD_OFFHAND === '1'
assert.ok(!testHoneyOffhandGlass || (testHoney && !offhand), 'offhand-glass fixture requires main-hand honey')
assert.ok(!testHoneyAtCap || (testHoney && !testHoneyOffhandGlass), 'cap fixture requires the ordinary honey scenario')
const testHandLock = process.env.MC_PLAIN_FOOD_HAND_LOCK === '1'
assert.ok(!testHandLock || (!offhand && foodKind === 'apple'), 'hand-lock fixture requires ordinary apples')
const testMetadata = process.env.MC_PLAIN_FOOD_METADATA === '1'
const testFoodSprint = process.env.MC_PLAIN_FOOD_SPRINT === '1'
assert.ok(!testFoodSprint || foodKind === 'apple', 'sprint fixture requires ordinary apples')
const testFoodMenu = process.env.MC_PLAIN_FOOD_MENU === '1'
const testFoodSound = process.env.MC_PLAIN_FOOD_SOUND === '1'
const foodSlot = offhand ? 45 : 36
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `PlainFood${index}`, level: 3 }))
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

async function launch (label, experimental, saturated = false, chorus = false) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=survival', 'spawn-protection=0',
    ...(experimental && testHoneyAtCap ? ['difficulty=peaceful'] : []), ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  await writeFile(join(cwd, 'morecore.toml'),
    '[world]\nexperimental-vitals = true\nexperimental-ground-items = true\n' +
    (experimental ? 'experimental-food = true\n' : '') +
    (chorus ? 'experimental-chorus-fruit = true\n' : '') +
    (experimental && testHoneyAtCap ? 'experimental-peaceful-saturation = true\n' : '') +
    (saturated ? 'experimental-saturated-regen = true\n' : '') +
    (testFoodMenu ? 'experimental-plain-inventory = true\nexperimental-plain-crafting = true\nexperimental-workbench = true\nflat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:crafting_table"\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Plain-food fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, health: [], completions: 0, livingFlags: [], sounds: [], menus: [], inventorySnapshots: 0, messages: [], drops: [], removals: [], slots: Array(46).fill(null), fence: 0, sequence: 0 }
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
  bot._client.on('entity_destroy', p => state.removals.push(...p.entityIds))
  bot._client.on('set_slot', p => {
    if (p.windowId === 0 || p.windowId === -2) state.slots[p.slot] = p.item
  })
  bot._client.on('open_window', p => state.menus.push(p.windowId))
  bot._client.on('window_items', p => {
    if (p.windowId === 0) {
      state.slots = [...p.items]
      state.inventorySnapshots++
    }
  })
  bot._client.on('entity_status', p => {
    if (p.entityId === bot.entity?.id && p.entityStatus === 9) state.completions++
  })
  if (testFoodSound) {
    for (const packet of ['named_sound_effect', 'sound_effect']) {
      bot._client.on(packet, event => {
        const name = event.soundName ?? event.sound?.data?.soundName
        if (name === 'minecraft:entity.generic.eat' || name === 'minecraft:item.honey_bottle.drink') {
          state.sounds.push({ name, category: event.soundCategory ?? event.category })
        }
      })
    }
  }
  if (testMetadata || testFoodSound || testFoodMenu || testHandLock || testFoodSprint) {
    bot._client.on('entity_metadata', packet => {
      const flags = packet.metadata.find(entry => entry.key === (state.legacy ? 7 : 8))
      if (flags && typeof flags.value === 'number') state.livingFlags.push([packet.entityId, flags.value])
    })
  }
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

async function checkSaturated (server, state, enabled) {
  const wait = (ready, message) => until(ready, state.version + ': ' + message, () => problem(server, state))
  const last = () => state.health.at(-1)
  await wait(() => last()?.[0] === 20 && last()?.[1] === 20 && last()?.[2] === 5, 'initial full-food vitals')
  state.bot.chat('/morecore test-vitals damage 2')
  await wait(() => last()?.[0] === 18, 'damage fixture did not apply')
  let baseline = state.health.length
  await sleep(270)
  assert.deepEqual(state.health.slice(baseline), [], 'fast regen fired before 10 active ticks')
  if (!enabled) {
    await sleep(1300)
    assert.deepEqual(state.health.slice(baseline), [], 'fast regen enabled without its own flag')
    console.log(`PASS ${state.version}: saturated regeneration is disabled with the normal food flag alone.`)
    return
  }
  await wait(() => state.health.slice(baseline).some(row => row[0] === 20), 'fast regeneration did not finish in three steps')
  const h1 = Math.fround(18 + Math.fround(5 / 6))
  const h2 = Math.fround(h1 + Math.fround(4 / 6))
  assert.deepEqual(state.health.slice(baseline), [[h1, 20, 4], [h2, 20, 3], [20, 20, 2]],
    'fractional health and saturation steps must be exact')
  await sleep(750)
  assert.equal(state.health.length, baseline + 3, 'fast regeneration at full health produced an extra step')

  state.bot.chat('/morecore test-vitals exhaust 12')
  await wait(() => last()?.[1] === 19 && last()?.[2] === 0, 'could not test sub-full food')
  state.bot.chat('/morecore test-vitals damage 1')
  await wait(() => last()?.[0] === 19, 'second damage fixture did not apply')
  baseline = state.health.length
  await sleep(1350)
  assert.deepEqual(state.health.slice(baseline), [], 'lower food must not use the fast timer')
  await wait(() => last()?.[0] === 20, 'slow regeneration should still work below full food')
  assert.deepEqual(state.health.slice(baseline), [[20, 18, 0]], 'slow regeneration changed under fast opt-in')
  console.log(`PASS ${state.version}: exact three fast saturation steps, no healing at full health, slow fallback below full food.`)
}

async function check (server, state, index, enabled, chorus) {
  const x = 5.5 + index * 160
  const z = 5.5
  const fail = () => problem(server, state)
  const wait = (ready, message) => until(ready, state.version + ': ' + message, fail)
  await wait(() => state.bot.entity && state.positions && state.health.some(p => same(p, [20, 20, 5])),
    'initial spawn and baseline vitals not observed')
  const sendFence = async () => {
    const marker = `mcfood_${state.name}_${++state.fence}`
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
  const previous = state.positions
  const anchor = [x, 4, z]
  state.bot.chat('/tp ' + anchor.join(' '))
  await wait(() => state.positions > previous && same(state.position, anchor), 'fixture teleport not observed')
  await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), 3, Math.floor(z)))?.name ===
    (testFoodMenu ? 'crafting_table' : 'grass_block'), 'fixture terrain not loaded')
  await sendFence()

  if (!enabled) {
    state.bot.chat('/morecore test-item ' + foodKind + ' ' + initialCount)
    await sendFence()
    assert.equal(state.drops.length, 0, 'food fixture must not spawn before opt-in')
    assert.deepEqual(state.sounds, [], 'disabled food emitted a completion sound')
    await command('damage 5', [15, 20, 5])
    const baseline = state.health.length
    await sleep(4500)
    await sendFence()
    assert.deepEqual(state.health.slice(baseline), [], 'natural regeneration must stay disabled by default')
    console.log(`PASS ${state.version}: no food items or timed regeneration without separate opt-in.`)
    return
  }

  if (foodKind === 'glow_berries' && state.version === '1.16.5') {
    assert.equal(state.bot.registry.itemsByName[foodKind], undefined, 'legacy client unexpectedly has native glow berries')
    console.log('PASS 1.16.5: glow berries have no native item; eating is tested on modern clients.')
    return
  }
  state.bot.chat('/morecore test-item ' + foodKind + ' ' + initialCount)
  await wait(() => state.drops.length === 1, 'source food not spawned')
  positionPacket(state, [x + 2, 4, z], true)
  const foodId = state.bot.registry.itemsByName[foodKind].id
  const countAt = slot => state.slots[slot]?.itemId === foodId ? state.slots[slot].itemCount : 0
  const heldCount = () => countAt(foodSlot)
  const finalItem = () => remainder
    ? state.slots[foodSlot]?.itemId === state.bot.registry.itemsByName[remainder].id && state.slots[foodSlot].itemCount === 1
    : heldCount() === initialCount - 1
  await wait(() => countAt(36) === initialCount && state.removals.includes(state.drops[0].entityId),
    'cannot pick up server-known food items')
  const swap = () => state.bot._client.write('block_dig', {
    status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: ++state.sequence
  })
  const swapTo = async (slot) => {
    swap()
    const other = slot === 36 ? 45 : 36
    await wait(() => countAt(slot) === initialCount && countAt(other) === 0, 'food hand swap missing')
  }
  if (offhand || testHandLock) await swapTo(45)
  if (testHandLock) {
    positionPacket(state, anchor, true)
    await sendFence()
    const before = state.drops.length
    state.bot.chat('/morecore test-item apple ' + initialCount)
    const source = () => state.drops.slice(before).find(drop =>
      drop.x === x + 2 && drop.y === 4.125 && drop.z === z)
    await wait(source, 'second canonical apple stack was not spawned')
    positionPacket(state, [x + 2, 4, z], true)
    await wait(() => countAt(36) === initialCount && state.removals.includes(source().entityId),
      'second canonical apple stack was not picked up')
    assert.equal(countAt(45), initialCount)
  }
  let observer
  const readFlags = viewer => viewer.livingFlags
    .filter(([id]) => id === state.bot.entity.id)
    .map(([, flags]) => flags)
  if (testMetadata || testFoodSound || testFoodMenu || testFoodSprint) {
    observer = enter(server, { name: `FoodWatcher${index}`, version: versions[(index + 1) % versions.length] })
    await wait(() => observer.bot.entity && observer.positions > 0, 'watcher login')
    state.bot.chat(`/tp ${observer.name} ${state.name}`)
    await wait(() => readFlags(observer).includes(0), 'watcher did not receive the initial inactive entity flags')
  }
  let farObserver
  if (testFoodSound) {
    farObserver = enter(server, { name: `FoodFar${index}`, version: versions[(index + 2) % versions.length] })
    await wait(() => farObserver.bot.entity && farObserver.positions, 'far watcher login')
    const destination = [x + 35, 4, z]
    state.bot.chat('/tp ' + farObserver.name + ' ' + destination.join(' '))
    await wait(() => same(farObserver.position, destination), 'far watcher did not reach its arena')
  }
  const expectSound = async expected => {
    if (!testFoodSound) return
    if (expected) await wait(() => observer.sounds.length >= expected, 'near tracked observer missed completion sound')
    const name = testHoney ? 'minecraft:item.honey_bottle.drink' : 'minecraft:entity.generic.eat'
    assert.equal(observer.sounds.length, expected, 'sound did not match committed consumption count')
    assert.ok(observer.sounds.every(event => event.name === name && event.category === (observer.legacy ? 7 : 'player')))
    assert.deepEqual(state.sounds, [], 'server duplicated the local consumer sound')
    assert.deepEqual(farObserver.sounds, [], 'server leaked the sound to a far observer')
  }
  const sources = observer ? [state, observer] : []
  const activeFlag = offhand ? 3 : 1
  const flagMark = () => sources.map(viewer => readFlags(viewer).length)
  const waitFlags = (marks, expected, label) => wait(() => sources.every((viewer, i) => {
    const flags = readFlags(viewer).slice(marks[i])
    return expected.length === 1 ? flags.includes(expected[0]) :
      flags.includes(expected[0]) && flags.slice(flags.indexOf(expected[0]) + 1).includes(expected[1])
  }), label)
  const use = (hand = offhand ? 1 : 0) => state.bot._client.write('use_item', {
    hand, sequence: ++state.sequence, rotation: { x: 0, y: 0 }
  })
  const release = () => state.bot._client.write('block_dig', {
    status: 5, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: ++state.sequence
  })
  const select = slotId => state.bot._client.write('held_item_slot', { slotId })
  const silent = async (label, interrupt = null, hand = undefined) => {
    const before = state.health.length
    use(hand)
    if (interrupt) {
      // The action reaches the server, but stops before even the 16-tick finish.
      await sleep(250)
      await interrupt()
    }
    await sleep(1800)
    await sendFence()
    assert.equal(heldCount(), initialCount, label + ': food count changed')
    assert.deepEqual(state.health.slice(before), [], label + ': unexpected health update')
    assert.equal(state.completions, 0, label + ': unexpected completion event')
    await expectSound(0)
    release()
  }

  if (testFoodSprint) {
    const sprintFlags = []
    observer.bot._client.on('entity_metadata', packet => {
      if (packet.entityId !== state.bot.entity.id) return
      const flags = packet.metadata.find(entry => entry.key === 0)
      if (flags && typeof flags.value === 'number') sprintFlags.push(flags.value)
    })
    const sprinting = () => (sprintFlags.at(-1) & 8) === 8
    const action = () => state.bot._client.write('entity_action', {
      entityId: state.bot.entity.id, actionId: 'start_sprinting', jumpBoost: 0
    })
    action()
    await wait(sprinting, 'observer did not see sprint before food')
    use()
    await sendFence()
    assert.ok(sprinting(), 'rejected full-hunger use unexpectedly stopped sprint')
    assert.equal(heldCount(), initialCount)
    await command('exhaust 20', [20, 20, 0])
    await command('exhaust 4', [20, 19, 0])
    const marks = flagMark()
    use()
    await waitFlags(marks, [activeFlag], 'real hungry food use did not start')
    await sendFence()
    assert.ok(!sprinting(), 'accepted food use left sprint active')
    const canceled = flagMark()
    action()
    await sendFence()
    assert.ok(!sprinting(), 'sprint request during active food use was accepted')
    release()
    await waitFlags(canceled, [0], 'release did not end active food use')
    await sendFence()
    assert.ok(!sprinting(), 'release automatically restarted sprint')
    assert.equal(heldCount(), initialCount, 'interrupted use spent an item')
    assert.equal(state.completions, 0, 'interrupted use emitted completion')
    action()
    await wait(sprinting, 'fresh sprint after release was not accepted')
    console.log(`PASS ${state.version}: valid food use cancels sprint, rejects a sprint request until release and spends no item on cancel.`)
    return
  }

  if (testChorus) {
    const source = state.position = [x + 2, 4, z]
    const before = state.positions
    if (!chorus) {
      await silent('ordinary food alone cannot use chorus fruit')
      assert.equal(state.positions, before)
      console.log(`PASS ${state.version}: chorus fruit disabled without its own flag.`)
      return
    }
    await silent('release cancels chorus fruit activation', release)
    assert.equal(state.positions, before)
    const mark = state.health.length
    const began = performance.now()
    use()
    await sleep(900)
    assert.equal(heldCount(), 2)
    assert.equal(state.positions, before)
    await expect(mark, [20, 20, 7.4], 'full-hunger chorus fruit consumption did not publish nutrition')
    await wait(() => state.positions === before + 1 && heldCount() === 1 && state.completions === 1,
      'committed chorus fruit did not make exactly one local teleport')
    assert.ok(performance.now() - began >= 1450)
    const dx = Math.abs(state.position[0] - source[0])
    const dz = Math.abs(state.position[2] - source[2])
    assert.ok(dx < 8 && dz < 8 && Math.hypot(dx, dz) >= 0.6)
    assert.equal(state.position[1], 4)
    release()
    await sleep(1750)
    await sendFence()
    assert.equal(state.positions, before + 1)
    assert.equal(heldCount(), 1)
    console.log(`PASS ${state.version}: timed full-hunger chorus fruit spends one and teleports once to a known safe local cell.`)
    return
  }
  if (testHoney) {
    const glass = state.bot.registry.itemsByName.glass_bottle.id
    const bottles = () => state.slots.reduce((count, item) =>
      count + (item?.itemId === glass ? item.itemCount : 0), 0)
    if (testHoneyAtCap) {
      await until(() => same(state.health.at(-1), [20, 20, 20]),
        state.version + ': peaceful fixture did not naturally reach full saturation', fail, 25_000)
      const healthMark = state.health.length
      use()
      await wait(() => bottles() === 1 && heldCount() === 1 && state.completions === 1,
        'full-saturation drink did not consume one item and publish one completion')
      release()
      await sendFence()
      assert.deepEqual(state.health.slice(healthMark), [], 'stat-equivalent drink emitted redundant vitals')
      assert.equal(state.completions, 1)
      console.log(`PASS ${state.version}: drinking at the cap emits one completion and correct inventory, not duplicate health.`)
      return
    }
    await silent('releasing interrupted honey', release)
    assert.equal(bottles(), 0)
    if (testHoneyOffhandGlass) {
      const first = state.health.length
      use(0)
      await expect(first, [20, 20, 6.2], 'first honey drink must raise saturation')
      await wait(() => bottles() === 1 && countAt(36) === 2 && state.completions === 1,
        'first drink must produce one genuinely backed empty glass bottle')
      release()
      const bottleSlot = state.slots.findIndex(item => item?.itemId === glass)
      assert.ok(bottleSlot > 36 && bottleSlot <= 44, 'first bottle must be in an ordinary hotbar slot')
      select(bottleSlot - 36)
      swap()
      await wait(() => state.slots[45]?.itemId === glass && state.slots[45].itemCount === 1,
        'first glass bottle did not move to offhand')
      select(0)
      await sendFence()
      const second = state.health.length
      use(0)
      await expect(second, [20, 20, 7.4], 'second honey drink must finish normally')
      await wait(() => bottles() === 2 && countAt(36) === 1 && state.completions === 2,
        'second drink must consume one honey and produce only one more bottle')
      assert.equal(state.slots[45]?.itemId, glass)
      assert.equal(state.slots[45].itemCount, 2, 'new glass did not merge into the existing offhand stack')
      release()
      await sendFence()
      assert.equal(state.completions, 2)
      console.log(`PASS ${state.version}: stacked honey merges exact bottle count into genuinely backed offhand glass.`)
      return
    }
    for (const [drink, sat] of [[1, 6.2], [2, 7.4]]) {
      const before = state.health.length
      const started = performance.now()
      use()
      await sleep(900)
      assert.equal(heldCount(), 3 - drink, 'honey disappeared before forty ticks')
      await expect(before, [20, 20, sat], 'honey raises saturation even at full food')
      assert.ok(performance.now() - started >= 1850, 'honey finished early')
      await wait(() => bottles() === drink && heldCount() === 2 - drink &&
        state.completions === drink, 'wrong count of consumed honey or empty glass bottles')
      release()
      await expectSound(drink)
      if (drink === 1) assert.notEqual(state.slots[foodSlot]?.itemId, glass,
        'stacked remainder replaced the still-present honey')
    }
    assert.equal(state.slots[foodSlot]?.itemId, glass, 'final bottle stays in the exact held slot')
    await sendFence()
    assert.equal(state.completions, 2)
    assert.equal(bottles(), 2)
    console.log(`PASS ${state.version}: forty-tick honey use at full food preserves two exact glass remainders and handles release.`)
    return
  }

  const fullMarks = flagMark()
  await silent('cannot eat when hunger is full')
  for (const [i, viewer] of sources.entries()) assert.ok(
    !readFlags(viewer).slice(fullMarks[i]).some(flag => flag !== 0), 'full hunger must not advertise an active hand')

  await command('exhaust 20', [20, 20, 0])
  let lost = 0
  while (lost < nutrition) {
    const next = Math.min(5, nutrition - lost)
    lost += next
    await command('exhaust ' + (next * 4), [20, 20 - lost, 0])
  }
  if (testHandLock) {
    const marks = flagMark()
    const before = state.health.length
    use(0)
    await waitFlags(marks, [1], 'watchers did not see the main hand start')
    use(1)
    await sendFence()
    for (const [i, viewer] of sources.entries()) assert.ok(
      !readFlags(viewer).slice(marks[i]).includes(3), 'opposite hand stole the active timer')
    assert.equal(countAt(36), initialCount)
    assert.equal(countAt(45), initialCount)
    await expect(before, [20, 20, saturation], 'the original main hand alone should finish')
    await wait(() => countAt(36) === initialCount - 1 && state.completions === 1,
      'main hand did not spend exactly one apple')
    await waitFlags(marks, [1, 0], 'watchers did not see original active use end')
    await sleep(1750)
    await sendFence()
    assert.equal(countAt(45), initialCount, 'opposite hand consumed despite being ignored')
    assert.equal(state.completions, 1)
    assert.equal(state.health.length, before + 1)
    assert.equal(state.drops.length, 2)
    console.log(`PASS ${state.version}: opposite hand did not replace or enqueue a native timed use.`)
    return
  }
  const releaseMarks = flagMark()
  await silent('releasing use early cancels consumption', async () => {
    await waitFlags(releaseMarks, [activeFlag], 'watchers never saw start of interrupted use')
    release()
  })
  await waitFlags(releaseMarks, [activeFlag, 0], 'watchers never saw interrupted use clear')

  if (testFoodMenu) {
    const first = state.menus.length
    const location = { x: Math.floor(x + 2), y: 3, z: Math.floor(z) }
    const marks = flagMark()
    await silent('opening the workbench cancels active use', async () => {
      await waitFlags(marks, [activeFlag], 'watcher never saw use before the workbench opened')
      state.bot._client.write('block_place', {
        hand: 0, location, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++state.sequence
      })
      await wait(() => state.menus.length === first + 1, 'real workbench menu did not open')
    })
    await waitFlags(marks, [activeFlag, 0], 'watcher never saw workbench clear the active flag')
    const openMarks = flagMark()
    await silent('workbench blocks a fresh use attempt')
    for (const [i, viewer] of sources.entries()) assert.ok(
      !readFlags(viewer).slice(openMarks[i]).some(flag => flag !== 0), 'open workbench advertised active food')
    const beforeClose = state.inventorySnapshots
    state.bot._client.write('close_window', { windowId: state.menus[first] })
    await wait(() => state.inventorySnapshots > beforeClose, 'closing did not reconcile canonical inventory')
    await sleep(1800)
    await sendFence()
    assert.equal(heldCount(), initialCount, 'blocked use ran after closing workbench')
    assert.equal(state.completions, 0)
    console.log(`PASS ${state.version}: native workbench cancels and blocks food use until a fresh post-close attempt.`)
  }

  if (offhand) {
    await silent('main-hand request cannot consume offhand food', null, 0)
    await silent('removing and restoring the offhand stack cancels its original timer', async () => {
      await swapTo(36)
      await swapTo(45)
    })
  } else {
    await silent('switching hotbar slots cancels consumption', async () => {
      select(1)
      await sendFence()
      select(0)
    })
  }

  const before = state.health.length
  const started = performance.now()
  const completedMarks = flagMark()
  use()
  await sleep(useTicks * 28)
  assert.equal(heldCount(), initialCount, 'food disappeared before the use interval elapsed')
  assert.deepEqual(state.health.slice(before), [], 'food restored hunger too soon')
  await expect(before, [20, 20, saturation], 'one food restores expected hunger and saturation')
  assert.ok(performance.now() - started >= useTicks * 50 - 150, `use finished earlier than ${useTicks} ticks allows`)
  await wait(finalItem, 'server did not consume exactly one ' + foodKind + ' or return its remainder')
  await expectSound(1)
  await waitFlags(completedMarks, [activeFlag, 0], 'watchers never saw completed use clear')
  if (testMetadata) console.log(
    `PASS ${state.version}: eater and ${observer.version} watcher saw flags ${activeFlag} → 0 on completion and cancellation.`)
  await sleep(1750)
  await sendFence()
  assert.ok(finalItem(), 'the same use action changed the selected slot again')
  assert.equal(state.health.length, before + 1, 'the same use action changed vitals again')
  assert.equal(state.completions, 1, 'one native use completion event')
  assert.equal(state.drops.length, 1, 'finished food use must not release a ghost drop')
  if (offhand) assert.equal(state.slots[36]?.itemCount ?? 0, 0, 'offhand consumption changed the main hand')
  release()

  await command('damage 5', [15, 20, saturation])
  const afterDamage = state.health.length
  const wounded = performance.now()
  await sleep(2700)
  assert.deepEqual(state.health.slice(afterDamage), [], 'no fast saturation regeneration before the 80-tick period')
  await expect(afterDamage, [16, 20, Math.max(0, saturation - 1)], 'slow regeneration restores one point and charges exhaustion')
  assert.ok(performance.now() - wounded >= 3650, 'regeneration finished before its 80-tick period')
  console.log(`PASS ${state.version}: timed ${foodKind} consumption (${useTicks} ticks)${remainder ? ' with a bowl returned to the same slot' : ''} in ${offhand ? 'the offhand' : 'the main hand'}, full-hunger refusal and cancellation, no duplicate and slow regeneration.`)
}

try {
  const scenarios = testChorus
    ? [['default-off', false, false], ['fruit-off', true, false], ['opt-in', true, true]]
    : [['default-off', false, false], ['opt-in', true, false]]
  for (const [label, enabled, chorus] of scenarios) {
    const server = await launch(label, testSaturatedRegen || enabled,
      testSaturatedRegen && enabled, chorus)
    await Promise.all(profiles.map((profile, index) => {
      const state = enter(server, profile)
      return testSaturatedRegen ? checkSaturated(server, state, enabled) : check(server, state, index, enabled, chorus)
    }))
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
