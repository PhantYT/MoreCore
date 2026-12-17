// Exercise opt-in unarmed melee with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_MELEE_BINARY=/path/to/morecore node tools/bots/plain-melee.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-melee-'))
const binary = process.env.MC_PLAIN_MELEE_BINARY
  ? resolve(process.env.MC_PLAIN_MELEE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testFriendlyFire = process.env.MC_PLAIN_MELEE_FRIENDLY_FIRE === '1'
const testReceivedCost = process.env.MC_PLAIN_MELEE_RECEIVED_EXHAUSTION === '1'
const testPickaxeMelee = process.env.MC_PLAIN_MELEE_WOODEN_PICKAXE === '1'
const testWoodenCritical = process.env.MC_PLAIN_MELEE_WOODEN_CRITICAL === '1'
const testCritical = testWoodenCritical || process.env.MC_PLAIN_MELEE_CONFIRMED_CRITICAL === '1'
const testPassiveMainHand = process.env.MC_PLAIN_MELEE_PASSIVE_MAIN_HAND === '1'
const testPassiveOffhand = process.env.MC_PLAIN_MELEE_PASSIVE_OFFHAND === '1'
const testHitCost = process.env.MC_PLAIN_MELEE_EXHAUSTION === '1'
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `MeleeAtk${index}`, level: 3 },
  { version, index, name: `MeleeDef${index}`, level: 3 }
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

async function launch (label, experimental, pvp) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=survival', 'spawn-protection=0', `pvp=${pvp}`, ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-vitals = true\n' +
    (experimental ? 'experimental-melee = true\n' : '') +
    (experimental && (testWoodenCritical || testPickaxeMelee) ? 'experimental-combat-gear = true\n' : '') +
    (experimental && testPickaxeMelee ? 'experimental-ground-items = true\nexperimental-survival-mining = true\nexperimental-pickaxe-mining = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Melee fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, health: [], hurts: [], messages: [], fence: 0 }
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

async function check (server, attacker, target, enabled, label) {
  const x = 5.5 + Number(attacker.name.at(-1)) * 160
  const rear = [x, 4, 5.5]
  const front = [x, 4, 7.5]
  const far = [x, 4, 13.5]
  const wait = (ready, message) => until(ready, attacker.version + ': ' + message,
    () => problem(server, attacker) ?? problem(server, target))
  const sendFence = async (state = attacker) => {
    const marker = `mcmelee_${state.name}_${++state.fence}`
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
  const look = (yaw, pitch = 0, onGround = true) => {
    const flags = attacker.legacy ? { onGround } :
      { flags: { onGround, hasHorizontalCollision: false } }
    attacker.bot._client.write('look', { yaw, pitch, ...flags })
  }
  const mode = async mode => {
    attacker.bot.chat('/gamemode ' + mode)
    await wait(() => attacker.bot.game.gameMode === mode, 'missing gamemode change')
    await sendFence()
  }
  await Promise.all([teleport(attacker, rear), teleport(target, front)])
  const id = target.bot.entity.id
  await wait(() => attacker.bot.entities[id], 'target entity not tracked by attacker')
  look(0)
  await sendFence()
  const swing = () => attacker.bot._client.write('use_entity', { target: id, mouse: 1, sneaking: false })
  const baseline = () => [target.health.length, target.hurts.filter(hurt => hurt === id).length,
    attacker.hurts.filter(hurt => hurt === id).length]
  const deny = async message => {
    const before = baseline()
    const beforeAttacker = attacker.health.length
    swing()
    await sendFence()
    assert.deepEqual(baseline(), before, message)
    if (testHitCost) assert.equal(attacker.health.length, beforeAttacker, 'denied attack charged exhaustion')
  }
  const prime = async (state, amount) => {
    const before = state.health.length
    const beforeReplies = state.messages.length
    state.bot.chat('/morecore test-vitals exhaust ' + amount)
    await sendFence(state)
    assert.ok(state.messages.slice(beforeReplies).some(m => m.includes('No visible vitals change.')),
      'missing fresh prime fixture reply')
    assert.equal(state.health.length, before, 'priming unexpectedly changed visible vitals')
  }
  if (testHitCost) await prime(attacker, enabled ? 3.85 : 3.95)
  if (testReceivedCost) await prime(target, enabled ? 3.85 : 3.95)

  if (!enabled) {
    await deny('disabled/forbidden PvP should not change target health or broadcast hurt')
    if (testFriendlyFire) console.log(`PASS ${attacker.version}: friendly-fire mode=${label}; melee remains blocked.`)
    console.log(`PASS ${attacker.version}: control does not allow experimental melee.`)
    return
  }

  const hit = async (hp, doubled = false, sat = 5) => {
    const before = baseline()
    swing()
    if (doubled) swing()
    await wait(() => target.health.at(-1)?.[0] === hp &&
      baseline()[1] > before[1] && baseline()[2] > before[2], 'missing health and hurt-animation packets for legal hit')
    await sendFence()
    assert.deepEqual(baseline(), before.map(n => n + 1), 'legal attack expected exactly one damage and animation')
    assert.deepEqual(target.health.at(-1), [hp, 20, sat], 'victim HP and saturation must publish together as one update')
  }
  if (testFriendlyFire) {
    const team = 'ff' + attacker.name.at(-1)
    const update = async command => {
      const first = attacker.messages.length
      attacker.bot.chat(command)
      await wait(() => attacker.messages.slice(first).some(m => m.includes('Team updated.')), `missing reply to ${command}`)
    }
    await update(`/team add ${team}`)
    await update(`/team join ${team} ${attacker.name}`)
    await update(`/team join ${team} ${target.name}`)
    await hit(19)
    await sleep(650)
    console.log(`CONTROL ${attacker.version}: friendly-fire mode=opt-in; matching teammates take default melee damage.`)
    const flags = [[], []]
    for (const [j, state] of [attacker, target].entries()) {
      state.bot._client.on('teams', packet => {
        if (packet.team === team && (packet.mode === 2 || packet.mode === 'change')) {
          flags[j].push(state.version === '1.21.11' ? packet.flags.friendly_fire : Boolean(packet.friendlyFire & 1))
        }
      })
    }
    await update(`/team modify ${team} friendlyFire false`)
    await update(`/team modify ${team} friendlyFire false`)
    await wait(() => flags.every(list => list.length), 'missing native team friendly-fire packet')
    await deny('protected teammates cannot receive melee damage or hurt animation')
    assert.deepEqual(flags, [[false], [false]], 'no-op repeated team change emitted a packet')
    await update(`/team leave ${target.name}`)
    await hit(18)
    await sleep(650)
    await update(`/team join ${team} ${target.name}`)
    await deny('returning to protected team must block the next hit')
    await update(`/team modify ${team} friendlyFire true`)
    await hit(17)
    assert.deepEqual(flags, [[false, true], [false, true]])
    console.log(`PASS ${attacker.version}: friendly-fire mode=opt-in; live team rule and membership govern melee without stray hurt packets.`)
    return
  }
  if (testPickaxeMelee) {
    const { bot } = attacker
    const Item = prismarineItem(bot.registry)
    const pickaxe = bot.registry.itemsByName.wooden_pickaxe.id
    const wearPackets = []
    bot._client.on('set_slot', p => {
      if ((p.windowId === 0 || p.windowId === -2) && p.slot === 36 && p.item?.itemId === pickaxe) {
        wearPackets.push(attacker.legacy ? p.item.nbtData?.value?.Damage?.value ?? 0 :
          p.item.components?.find(component => component.type === 'damage')?.data ?? 0)
      }
    })
    await mode('creative')
    await bot.creative.setInventorySlot(37, new Item(pickaxe, 1))
    bot.setQuickBarSlot(1)
    await wait(() => bot.heldItem?.name === 'wooden_pickaxe', 'opaque Creative pickaxe missing')
    await mode('survival')
    await deny('opaque Creative pickaxe should not deal experimental damage')
    bot.setQuickBarSlot(0)
    bot.chat('/morecore test-pickaxe wooden_pickaxe')
    await wait(() => wearPackets.length === 1 && wearPackets[0] === 0 &&
      bot.heldItem?.name === 'wooden_pickaxe', 'real trusted wooden pickaxe missing')
    await hit(18, true)
    await wait(() => wearPackets.length >= 2, 'trusted tool wear update missing')
    assert.deepEqual(wearPackets, [0, 2], 'one accepted hit should use exactly two wear')
    console.log(`PASS ${attacker.version}: issued wooden pickaxe deals two damage and spends two durability; opaque item and repeat fail closed.`)
    return
  }
  if (testCritical) {
    const wearPackets = []
    const swordId = attacker.bot.registry.itemsByName.wooden_sword.id
    if (testWoodenCritical) {
      attacker.bot._client.on('set_slot', p => {
        if ((p.windowId === 0 || p.windowId === -2) && p.slot === 36 && p.item?.itemId === swordId) {
          wearPackets.push(attacker.legacy ? p.item.nbtData?.value?.Damage?.value ?? 0 :
            p.item.components?.find(component => component.type === 'damage')?.data ?? 0)
        }
      })
      attacker.bot._client.write('held_item_slot', { slotId: 0 })
      attacker.bot.chat('/morecore test-gear wooden_sword')
      await wait(() => wearPackets.length === 1 && wearPackets[0] === 0 &&
        attacker.bot.heldItem?.name === 'wooden_sword', 'real trusted wooden sword did not arrive')
    }
    positionPacket(attacker, [x, 5, rear[2]], false)
    look(0, 30, false)
    await hit(testWoodenCritical ? 16 : 19) // A verified rise is normal, not a critical.
    await sleep(550)
    await teleport(attacker, rear)
    positionPacket(attacker, [x, 5.25, rear[2]], false)
    await sleep(65)
    positionPacket(attacker, [x, 5, rear[2]], false)
    look(0, 30, false)
    const before = baseline()
    swing()
    swing()
    await wait(() => baseline().every((n, i) => n > before[i]), 'descending hit did not publish health and hurt')
    await sendFence()
    assert.deepEqual(baseline(), before.map(n => n + 1), 'descending hit or replay did not resolve exactly once')
    assert.equal(target.health.at(-1)?.[0], testWoodenCritical ? 10 : 17.5, 'valid descending hit did not add exact critical damage')
    if (testWoodenCritical) {
      await wait(() => wearPackets.length >= 3, 'authoritative sword wear did not arrive')
      assert.deepEqual(wearPackets, [0, 1, 2], 'one durability per accepted hit, no wear for duplicate')
    }
    console.log(`PASS ${attacker.version}: normal rising hit, one ${testWoodenCritical ? '6-HP wooden sword' : '1.5-HP fist'} confirmed falling hit, same-tick duplicate denied.`)
    return
  }
  if (testPassiveMainHand) {
    attacker.bot.chat('/give @s minecraft:stone 3')
    await wait(() => attacker.bot.inventory.slots[36]?.name === 'stone' &&
      attacker.bot.inventory.slots[36].count === 3, 'independently backed ordinary held stack did not arrive')
    await sendFence()
    const before = baseline()
    swing()
    swing()
    await wait(() => baseline().every((n, i) => n > before[i]), 'supported held stack failed to produce a base hit')
    await sendFence()
    assert.deepEqual(baseline(), before.map(n => n + 1))
    assert.deepEqual(target.health.at(-1), [19, 20, 5])
    assert.equal(attacker.bot.inventory.slots[36].count, 3, 'passive held stack was worn or consumed')

    await mode('creative')
    const Item = prismarineItem(attacker.bot.registry)
    await attacker.bot.creative.setInventorySlot(36, new Item(attacker.bot.registry.itemsByName.dirt.id, 3))
    await wait(() => attacker.bot.inventory.slots[36]?.name === 'dirt', 'opaque block fixture did not appear')
    await mode('survival')
    await sleep(550)
    look(0)
    await deny('opaque held stack must not be interpreted as a backed ordinary attack')
    assert.equal(attacker.bot.inventory.slots[36].count, 3)
    console.log(`PASS ${attacker.version}: supported held material hits once with base damage, is not spent, and opaque replacement is refused.`)
    return
  }
  if (testPassiveOffhand) {
    const stone = target.bot.registry.itemsByName.stone.id
    target.bot.chat('/give ' + target.name + ' minecraft:stone 2')
    await wait(() => target.bot.inventory.slots[36]?.type === stone &&
      target.bot.inventory.slots[36].count === 2, 'server did not give the plain control stack')
    target.bot._client.write('block_dig', {
      status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: 1
    })
    await wait(() => target.bot.inventory.slots[45]?.type === stone &&
      target.bot.inventory.slots[45].count === 2, 'plain victim stack did not move to offhand')
    await hit(19, true)
    assert.equal(target.bot.inventory.slots[45]?.type, stone)
    assert.equal(target.bot.inventory.slots[45].count, 2, 'accepted hit changed the ordinary offhand stack')

    target.bot.chat('/gamemode creative')
    await wait(() => target.bot.game.gameMode === 'creative', 'target did not enter Creative for opaque setup')
    const Item = prismarineItem(target.bot.registry)
    const shield = target.bot.registry.itemsByName.shield.id
    await target.bot.creative.setInventorySlot(36, new Item(shield, 1))
    target.bot._client.write('block_dig', {
      status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: 2
    })
    await wait(() => target.bot.inventory.slots[45]?.type === shield, 'target shield did not appear')
    target.bot.chat('/gamemode survival')
    await wait(() => target.bot.game.gameMode === 'survival', 'target did not return to Survival')
    await sendFence(target)
    await sleep(550)
    await deny('unsupported shield in the victim offhand must still be refused')
    assert.equal(target.bot.inventory.slots[45]?.type, shield)
    console.log(`PASS ${attacker.version}: normal backed offhand stack is untouched by one hit; unsupported shield remains refused.`)
    return
  }
  await hit(19, true)
  if (testHitCost) assert.ok(equal(attacker.health.at(-1), [20, 20, 5]), 'same-tick duplicate charged exhaustion')
  await sleep(550)
  await hit(18, false, testReceivedCost ? 4 : 5)
  if (testReceivedCost) await prime(target, 3.875)
  if (testHitCost) {
    await wait(() => equal(attacker.health.at(-1), [20, 20, 4]), 'second accepted hit did not cost one saturation')
    // Remaining 0.05 + 3.875 puts one extra incorrectly charged attempt across the threshold.
    await prime(attacker, 3.875)
  }
  await sleep(550)
  look(180)
  await deny('looked away from target')
  look(0)
  await teleport(target, far)
  await deny('target outside unarmed reach')
  await teleport(target, front)

  await mode('creative')
  await deny('creative attacker cannot melee')
  // Put a real two-block obstacle between both players without changing the
  // attacker's position, then restore Survival and an empty selected slot.
  const Item = prismarineItem(attacker.bot.registry)
  await attacker.bot.creative.setInventorySlot(36, new Item(attacker.bot.registry.itemsByName.stone.id, 64))
  const wall = new Vec3(Math.floor(x), 4, Math.floor(rear[2]) + 1)
  for (let dy = 0; dy < 2; dy++) {
    const cell = wall.offset(0, dy, 0)
    attacker.bot._client.write('block_place', {
      hand: 0, location: cell.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: dy + 1
    })
    await wait(() => attacker.bot.blockAt(cell)?.name === 'stone' && target.bot.blockAt(cell)?.name === 'stone',
      'real blocking wall not observed by both clients')
  }
  attacker.bot._client.write('held_item_slot', { slotId: 1 })
  await mode('survival')
  look(0)
  await deny('solid wall must occlude the melee ray')
  assert.ok(equal(target.health.at(-1), [18, 20, testReceivedCost ? 4 : 5]), 'invalid attack changed expected final vitals')
  if (testReceivedCost) console.log(`PASS ${attacker.version}: accepted melee hits charge victim exhaustion in the same HP update; all denials were free.`)
  if (testHitCost) {
    assert.ok(equal(attacker.health.at(-1), [20, 20, 4]), 'denials changed final attacker food')
    console.log(`PASS ${attacker.version}: two accepted hits spent one saturation; duplicate, range, aim, wall and gamemode denials were free.`)
  } else {
    console.log(`PASS ${attacker.version}: two legal unarmed hits, exact damage and animation, cooldown/range/aim/wall/gamemode denials.`)
  }
}

try {
  for (const [label, experiment, pvp] of [['default-off', false, true], ['pvp-off', true, false], ['opt-in', true, true]]) {
    const server = await launch(label, experiment, pvp)
    await Promise.all(versions.map((_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), experiment && pvp, label)))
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
