// Exercise opt-in trusted combat gear with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_COMBAT_GEAR_BINARY=/path/to/morecore node tools/bots/plain-combat-gear.mjs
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

const stoneSwordFixture = process.env.MC_PLAIN_STONE_SWORD === '1'
const swordName = stoneSwordFixture ? 'stone_sword' : 'iron_sword'
const chainmailFixture = process.env.MC_PLAIN_CHAINMAIL_ARMOR === '1'
const leatherFixture = process.env.MC_PLAIN_LEATHER_ARMOR === '1'
const diamondFixture = process.env.MC_PLAIN_DIAMOND_ARMOR === '1'
assert.ok([diamondFixture, leatherFixture, chainmailFixture, stoneSwordFixture].filter(Boolean).length <= 1,
  'select only one specialized combat fixture')
const chestName = chainmailFixture ? 'chainmail_chestplate' : leatherFixture ? 'leather_chestplate' : diamondFixture ? 'diamond_chestplate' : 'iron_chestplate'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-combat-gear-'))
const binary = process.env.MC_PLAIN_COMBAT_GEAR_BINARY
  ? resolve(process.env.MC_PLAIN_COMBAT_GEAR_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `GearAtk${index}`, level: 3 },
  { version, index, name: `GearDef${index}`, level: 3 }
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
    'gamemode=survival', 'spawn-protection=0', 'pvp=true', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-vitals = true\nexperimental-melee = true\n' +
    (experimental ? 'experimental-combat-gear = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Combat-gear fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, health: [], hurts: [], slots: Array(46).fill(null), slotEvents: [], messages: [], fence: 0 }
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
  bot._client.on(state.legacy ? 'entity_status' : 'hurt_animation', p => {
    if (!state.legacy || p.entityStatus === 2) state.hurts.push(p.entityId)
  })
  bot._client.on('set_slot', p => {
    if (p.windowId === 0 || p.windowId === -2) {
      state.slots[p.slot] = p.item
      state.slotEvents.push(p)
    }
  })
  bot._client.on('window_items', p => {
    if (p.windowId === 0) state.slots = [...p.items]
  })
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

const equal = (a, b) => a?.length === b.length && b.every((value, i) => value === a[i])

function damage (state, item) {
  if (state.legacy) return item?.nbtData?.value?.Damage?.value ?? 0
  return item?.components?.find(component => component.type === 'damage')?.data ?? 0
}

async function check (server, attacker, target, enabled) {
  const x = 5.5 + Number(attacker.name.at(-1)) * 160
  const rear = [x, 4, 5.5]
  const front = [x, 4, 7.5]
  const wait = (ready, message) => until(ready, attacker.version + ': ' + message,
    () => problem(server, attacker) ?? problem(server, target))
  const sendFence = async (state = attacker) => {
    const marker = `mcgear_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(m => m.includes(marker)), 'server never processed packet fence')
    await sleep(120)
  }
  const teleport = async (state, at) => {
    await wait(() => state.bot.entity && state.positions && state.health.length, 'client did not join')
    const previous = state.positions
    state.bot.chat('/tp ' + at.join(' '))
    await wait(() => state.positions > previous && equal(state.position, at), state.name + ': missing fixture teleport')
    const [x, y, z] = at
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === 'grass_block',
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  const forward = () => {
    const flags = attacker.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    attacker.bot._client.write('look', { yaw: 0, pitch: 0, ...flags })
  }
  const mode = async mode => {
    attacker.bot.chat('/gamemode ' + mode)
    await wait(() => attacker.bot.game.gameMode === mode, 'missing gamemode change')
    await sendFence()
  }
  await Promise.all([teleport(attacker, rear), teleport(target, front)])
  const id = target.bot.entity.id
  await wait(() => attacker.bot.entities[id], 'target entity not tracked by attacker')
  forward()
  await sendFence()
  const swing = () => attacker.bot._client.write('use_entity', { target: id, mouse: 1, sneaking: false })
  const baseline = () => [target.health.length, target.hurts.filter(hurt => hurt === id).length,
    attacker.hurts.filter(hurt => hurt === id).length]
  const hasHp = hp => {
    const last = target.health.at(-1)
    return last && Math.abs(last[0] - hp) < 0.0001 && last[1] === 20 && last[2] === 5
  }
  const hit = async (hp, doubled = false) => {
    const before = baseline()
    swing()
    if (doubled) swing()
    await wait(() => hasHp(hp) && baseline()[1] > before[1] && baseline()[2] > before[2],
      'missing target HP ' + hp + ' or observer/self animation')
    await sendFence()
    assert.deepEqual(baseline(), before.map(n => n + 1), 'each legal attack produces exactly one damage and animation')
  }
  const gear = async (state, name, slot, enabled) => {
    const itemId = state.bot.registry.itemsByName[name].id
    state.bot.chat('/morecore test-gear ' + name)
    await sendFence(state)
    if (enabled) {
      await wait(() => state.slots[slot]?.itemId === itemId, 'missing issued ' + name)
      assert.equal(state.slots[slot].itemCount, 1, 'issued exactly one ' + name)
      assert.equal(damage(state, state.slots[slot]), 0, 'issued ' + name + ' starts pristine')
    } else {
      assert.notEqual(state.slots[slot]?.itemId, itemId, 'gear issued despite default-off flag')
    }
    return itemId
  }

  if (!enabled) {
    await gear(attacker, swordName, 36, false)
    await gear(target, chestName, 6, false)
    await hit(19)
    console.log(`PASS ${attacker.version}: gear is opt-in; enabling only melee still allows the one-point fist hit.`)
    return
  }

  await mode('creative')
  const Item = prismarineItem(attacker.bot.registry)
  await attacker.bot.creative.setInventorySlot(36,
    new Item(attacker.bot.registry.itemsByName[swordName].id, 1))
  await mode('survival')
  forward()
  const beforeSpoof = baseline()
  swing()
  await sendFence()
  assert.deepEqual(baseline(), beforeSpoof, 'ordinary creative sword must not become trusted combat gear')
  attacker.bot._client.write('held_item_slot', { slotId: 1 })
  await sendFence()

  const sword = await gear(attacker, swordName, 37, true)
  const swordStart = attacker.slotEvents.length
  await hit(stoneSwordFixture ? 15 : 14, true)
  await wait(() => damage(attacker, attacker.slots[37]) === 1,
    'first hit did not add exactly one durability damage to sword')
  const chest = await gear(target, chestName, 6, true)
  const helmet = diamondFixture ? await gear(target, 'iron_helmet', 5, true) : null
  const lightArmor = []
  if (chainmailFixture || leatherFixture) {
    const member = chainmailFixture ? 'chainmail' : 'leather'
    for (const [piece, slot] of [['helmet', 5], ['leggings', 7], ['boots', 8]]) {
      lightArmor.push([slot, await gear(target, member + '_' + piece, slot, true)])
    }
  }
  const chestStart = target.slotEvents.length
  await sleep(550)
  // 6 raw damage, 10 armor and 2 toughness: 6 × (1 − (10 − 6/2.5)/25) = 4.176.
  // Seven leather armor points and zero toughness: damage 5.04, leaving 8.96.
  await hit(stoneSwordFixture ? 10.7 : chainmailFixture ? 10.16 : leatherFixture ? 8.96 : diamondFixture ? 9.824 : 8.72,
    chainmailFixture || leatherFixture || stoneSwordFixture)
  await wait(() => damage(attacker, attacker.slots[37]) === 2 && damage(target, target.slots[6]) === 1,
    'armored hit did not apply exact weapon and chestplate wear')
  const deltas = (state, mark, slot, id) => state.slotEvents.slice(mark)
    .filter(p => p.slot === slot && p.item?.itemId === id)
    .map(p => damage(state, p.item))
  assert.deepEqual(deltas(attacker, swordStart, 37, sword), [1, 2], 'unexpected sword slot updates')
  assert.deepEqual(deltas(target, chestStart, 6, chest), [1], 'unexpected armor slot updates')
  for (const [slot, item] of lightArmor) {
    await wait(() => damage(target, target.slots[slot]) === 1, 'light armor wear missing')
    assert.deepEqual(deltas(target, chestStart, slot, item), [1], 'unexpected extra armor slot updates')
  }
  if (diamondFixture) {
    await wait(() => damage(target, target.slots[5]) === 1, 'mixed armor helmet wear missing')
    assert.deepEqual(deltas(target, chestStart, 5, helmet), [1], 'unexpected helmet slot updates')
  }
  console.log(`PASS ${attacker.version}: trusted ${swordName} and ${chainmailFixture ? 'complete chainmail armor' : leatherFixture ? 'complete leather armor' : diamondFixture ? 'mixed diamond and iron armor' : 'iron chestplate'}, correct mitigation/wear, Creative spoof and cooldown fail closed.`)
}

try {
  for (const enabled of [false, true]) {
    const server = await launch(enabled ? 'opt-in' : 'default-off', enabled)
    await Promise.all(versions.map((_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), enabled)))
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
