// Exercise opt-in survival vitals with real protocol clients on private loopback fixtures.
// Run: MC_VITALS_BINARY=/path/to/morecore node tools/bots/vitals.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-vitals-'))
const binary = process.env.MC_VITALS_BINARY
  ? resolve(process.env.MC_VITALS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testPeacefulSaturation = process.env.MC_VITALS_PEACEFUL_SATURATION === '1'
const testPeaceful = process.env.MC_VITALS_PEACEFUL === '1'
const testStarvation = process.env.MC_VITALS_STARVATION === '1'
const testEnvironmentalHurt = process.env.MC_VITALS_ENVIRONMENT_HURT === '1'
const testFenceFall = process.env.MC_VITALS_OAK_FENCE_FALL === '1'
const testVoidDamage = process.env.MC_VITALS_VOID_DAMAGE === '1'
const testFarmlandFall = process.env.MC_VITALS_FARMLAND_FALL === '1'
const testPathFall = process.env.MC_VITALS_DIRT_PATH_FALL === '1'
assert.ok(!(testFarmlandFall && testPathFall), 'select exactly one fractional soil fixture')
const testSoilFall = testFarmlandFall || testPathFall
const testCarpetFall = process.env.MC_VITALS_WOOL_CARPET_FALL === '1'
const testUpperSlabFall = process.env.MC_VITALS_UPPER_SLAB_FALL === '1'
const testSlabFall = process.env.MC_VITALS_LOWER_SLAB_FALL === '1'
const testBedFall = process.env.MC_VITALS_BED_FALL === '1'
const testHoneyFall = process.env.MC_VITALS_HONEY_FALL === '1'
const testHayFall = process.env.MC_VITALS_HAY_FALL === '1'
const testSlimeFall = process.env.MC_VITALS_SLIME_FALL === '1'
const testCardinalFall = process.env.MC_VITALS_CARDINAL_FALL === '1'
const testJumpCost = process.env.MC_VITALS_JUMP_COST === '1'
const testSlabJump = process.env.MC_VITALS_SLAB_JUMP === '1'
const testCardinalJump = process.env.MC_VITALS_CARDINAL_JUMP === '1'
const testCampfire = process.env.MC_VITALS_CAMPFIRE ?? null
assert.ok(testCampfire === null || ['campfire', 'soul_campfire'].includes(testCampfire), 'choose a campfire variant')
const testHotFloorExhaustion = process.env.MC_VITALS_HOT_FLOOR_EXHAUSTION === '1'
const testHotFloor = testHotFloorExhaustion || process.env.MC_VITALS_HOT_FLOOR === '1'
const testAirRecovery = process.env.MC_VITALS_AIR_RECOVERY === '1'
const testPlainHelmetAir = process.env.MC_VITALS_PLAIN_HELMET_AIR === '1'
const testAirProtocol = process.env.MC_VITALS_AIR_PROTOCOL === '1'
const testAirFlowingCap = process.env.MC_VITALS_AIR_FLOWING_CAP === '1'
const testAirSurface = process.env.MC_VITALS_AIR_SURFACE === '1'
const testUnderwaterNeighbor = process.env.MC_VITALS_UNDERWATER_NEIGHBOR === '1'
const testUnderwaterExhaustion = testUnderwaterNeighbor || process.env.MC_VITALS_UNDERWATER_EXHAUSTION === '1'
const testWadingNeighbor = process.env.MC_VITALS_WADING_NEIGHBOR === '1'
const testWadingExhaustion = testWadingNeighbor || process.env.MC_VITALS_WADING_EXHAUSTION === '1'
const testDrowning = testWadingExhaustion || testUnderwaterExhaustion || testAirSurface || testAirFlowingCap || testPlainHelmetAir || testAirProtocol || testAirRecovery || process.env.MC_VITALS_DROWNING === '1'
const testSprintFood = process.env.MC_VITALS_SPRINT_FOOD === '1'
const testSprintSneak = process.env.MC_VITALS_SPRINT_SNEAK === '1'
const testSprintSlab = process.env.MC_VITALS_SPRINT_SLAB === '1'
const testSprintRounded = process.env.MC_VITALS_SPRINT_ROUNDED === '1'
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `Vitals${index}`, level: 3 }))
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

async function launch (label, experimental, starvation) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=survival', 'spawn-protection=0', ...(starvation ? ['difficulty=' + starvation.difficulty] : []), ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  if (experimental || testDrowning || testCarpetFall || testSoilFall) {
    await writeFile(join(cwd, 'morecore.toml'), '[world]\n' +
      (experimental ? 'experimental-vitals = true\n' : '') +
      (experimental && testCampfire ? 'experimental-campfire-contact = true\n' : '') +
      (experimental && testPlainHelmetAir ? 'experimental-melee = true\nexperimental-combat-gear = true\n' : '') +
      (testSoilFall ? `flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:${testPathFall ? 'dirt_path' : 'farmland'}"\n` : '') +
      (testCarpetFall ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:stone"\n' : '') +
      (testDrowning ? `flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block,3*minecraft:water${testAirFlowingCap ? ',minecraft:water[level=3]' : ''}"\n` : '') +
      (starvation?.enabled ? 'experimental-starvation = true\n' : '') +
      (starvation?.death ? 'experimental-death = true\n' : '') +
      (starvation?.food ? 'experimental-food = true\n' : '') +
      (starvation?.saturation ? 'experimental-peaceful-saturation = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Vitals fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, health: [], air: [], hurt: [], messages: [], fence: 0 }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true, physicsEnabled: false, ...(testStarvation ? { respawn: false } : {})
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
  bot._client.on(state.legacy ? 'entity_status' : 'damage_event', packet => {
    if (!state.legacy || packet.entityStatus === 2) state.hurt.push(packet)
  })
  bot._client.on('update_health', p => state.health.push([p.health, p.food, p.foodSaturation]))
  bot._client.on('entity_metadata', packet => {
    if (packet.entityId !== bot.entity?.id) return
    for (const entry of packet.metadata) {
      if (entry.key === 1 && Number.isInteger(entry.value)) state.air.push(entry.value)
    }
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

async function checkSprintFood (server, state) {
  const wait = (ready, text) => until(ready, state.version + ': ' + text, () => problem(server, state))
  const { bot } = state
  const foods = () => state.health.at(-1)?.[1]
  const saturation = () => state.health.at(-1)?.[2]
  let sprinting = false
  let changes = 0
  bot._client.on('entity_metadata', packet => {
    if (!bot.entity || packet.entityId !== bot.entity.id) return
    const flags = packet.metadata?.find(entry => entry.key === 0)?.value
    if (typeof flags !== 'number') return
    const next = (flags & 8) !== 0
    if (sprinting !== next) changes++
    sprinting = next
  })
  await wait(() => bot.entity && state.positions && foods() === 20 && saturation() === 5, 'did not join')
  const exhaust = async (amount, expectFood, expectSaturation = 0) => {
    bot.chat('/morecore test-vitals exhaust ' + amount)
    await wait(() => foods() === expectFood && saturation() === expectSaturation, 'missing food update')
  }
  const sprint = () => bot._client.write('entity_action', {
    entityId: bot.entity.id, actionId: 'start_sprinting', jumpBoost: 0
  })
  const mode = async mode => {
    bot.chat('/gamemode ' + mode)
    await wait(() => bot.game.gameMode === mode, 'missing ' + mode + ' mode update')
  }
  await exhaust(20, 20)
  await exhaust(20, 15)
  await exhaust(20, 10)
  await exhaust(12, 7)
  sprint()
  await wait(() => sprinting, 'seven food should permit sprinting')
  await exhaust(4, 6)
  await wait(() => !sprinting, 'active sprint must stop at six food')
  const before = changes
  sprint()
  const marker = 'mcsprintfood_' + state.name
  bot.chat('/me ' + marker)
  await wait(() => state.messages.some(message => message.includes(marker)), 'missing packet fence')
  await sleep(220)
  assert.equal(changes, before, 'six food allowed a new sprint')
  await mode('creative')
  sprint()
  await wait(() => sprinting, 'creative sprint should bypass hunger')
  await mode('survival')
  await wait(() => !sprinting, 'return to hungry survival must stop sprint')
  console.log(`PASS ${state.version}: sprint starts at food 7; food 6 clears and refuses sprint, unless in Creative.`)
}

async function checkDrowning (server, state, index, enabled) {
  const x = 5.5 + index * 160
  const wet = [x, 4, 5.5]
  const dry = [x, 8, 5.5]
  const wait = (ready, text) => until(ready, state.version + ': ' + text, () => problem(server, state))
  const hp = () => state.health.at(-1)?.[0]
  await wait(() => state.bot.entity && state.positions && hp() === 20, 'did not join')
  const previous = state.positions
  state.bot.chat('/tp ' + dry.join(' '))
  await wait(() => state.positions > previous && state.position.every((v, i) => v === dry[i]),
    'fixture teleport missing')
  await wait(() => [4, 5, 6].every(y => state.bot.blockAt(new Vec3(Math.floor(x), y, 5))?.name === 'water'),
    'flat source water not received')
  if (enabled && testPlainHelmetAir) {
    const name = index === 1 ? 'diamond_helmet' : 'iron_helmet'
    state.bot.chat('/morecore test-gear ' + name)
    await wait(() => state.bot.inventory.slots[5]?.name === name,
      'server-attested plain helmet did not occupy the head slot')
  }
  const sustain = async (position, millis, healthBefore = null) => {
    const end = performance.now() + millis
    while (performance.now() < end) {
      const error = problem(server, state)
      if (error) throw error
      positionPacket(state, position, false)
      if (healthBefore !== null && hp() < healthBefore) return
      await sleep(110)
    }
  }
  if (testUnderwaterExhaustion || testWadingExhaustion) {
    const fence = async label => {
      const marker = `mcwet_${state.name}_${label}`
      state.bot.chat('/me ' + marker)
      await wait(() => state.messages.some(m => m.includes(marker)), 'missing waterproof movement fence')
      await sleep(120)
    }
    const arm = async (value, reply) => {
      const mark = state.messages.length
      state.bot.chat('/morecore test-vitals exhaust ' + value)
      await wait(() => state.messages.slice(mark).some(m => m.includes(reply)), 'could not seed exact water exhaustion')
    }
    const last = () => state.health.at(-1)
    if (enabled) await arm(testUnderwaterNeighbor ? 3.9978 : testWadingNeighbor ? 3.9984 : testWadingExhaustion ? 3.9966 : 3.9964, 'No visible vitals change.')
    const start = testUnderwaterNeighbor ? [x + 0.42, 4, 5.92] : testWadingNeighbor ? [x + 0.42, 6, 5.92] : testWadingExhaustion ? [x, 6, 5.5] : wet
    await sustain(dry, 220)
    positionPacket(state, start, false)
    await fence('entered')
    await sustain(start, 450)
    assert.deepEqual(last(), [20, 20, 5], 'dry approach, entry, or stationary immersion charged exhaustion')
    if (testUnderwaterNeighbor) {
      // Both occupied columns and the diagonal control are real water blocks.
      for (const [cx, cz] of [[Math.floor(x), 5], [Math.floor(x) + 1, 5], [Math.floor(x) + 1, 6]]) {
        await wait(() => [4, 5, 6].every(y => {
          const block = state.bot.blockAt(new Vec3(cx, y, cz))
          return block?.name === 'water' && Number(block.getProperties().level) === 0
        }), 'fixture is not exact loaded source water')
      }
      positionPacket(state, [x + 0.59, 4.17, 6.09], false)
      await fence('submerged-diagonal')
      assert.deepEqual(last(), [20, 20, 5], 'diagonal skipping source columns must not charge')
      positionPacket(state, start, false)
      await fence('submerged-reset')
      assert.deepEqual(last(), [20, 20, 5], 'reverse diagonal must not charge')
      const advanced = [x + 0.59, 4.17, start[2]]
      positionPacket(state, advanced, false) // 24 cm XYZ; horizontal 17 cm alone cannot cross.
      await fence('submerged-cardinal')
      if (enabled) await wait(() => last()?.[2] === 4, 'one known immersed cardinal border did not charge XYZ distance')
      await sustain(advanced, 650)
      assert.deepEqual(last(), [20, 20, enabled ? 4 : 5], 'stationary or disabled cardinal crossing changed more vitals')
      if (enabled) assert.ok(state.air.some(air => air < 300), 'the eyes did not become immersed')
      console.log(`PASS ${state.version}: adjacent immersed source crossing ${enabled ? 'charges XYZ distance and excludes diagonals' : 'remains disabled'}.`)
      return
    }
    if (testWadingNeighbor) {
      const diagonal = [x + 0.59, 6, 6.09]
      positionPacket(state, diagonal, false)
      await fence('diagonal')
      assert.deepEqual(last(), [20, 20, 5], 'diagonal skipping unverified cells must not charge')
      positionPacket(state, start, false)
      await fence('reset')
      assert.deepEqual(last(), [20, 20, 5], 'reverse diagonal must not charge')
      const advanced = [x + 0.59, 6, start[2]]
      positionPacket(state, advanced, false) // 17 horizontal cm across one known cardinal face.
      await fence('cardinal')
      if (enabled) await wait(() => last()?.[2] === 4, 'one known wet cardinal border did not charge wading')
      await sustain(advanced, 650)
      assert.deepEqual(last(), [20, 20, enabled ? 4 : 5], 'unchanged or disabled wading changed more vitals')
      assert.ok(state.air.every(air => air === 300), 'dry eyes must not spend any breath')
      console.log(`PASS ${state.version}: adjacent dry-eyed source crossing ${enabled ? 'costs one horizontal move, excludes diagonal' : 'remains inert by default'}.`)
      return
    }
    const moved = [x + 0.33, start[1] + 0.17, 5.5] // 37 cm three-axis, 33 horizontal.
    positionPacket(state, moved, false)
    await fence('moved')
    if (testWadingExhaustion) {
      assert.deepEqual(last(), [20, 20, 5], 'wading must not charge the vertical component')
      const advanced = [x + 0.35, moved[1], 5.5]
      positionPacket(state, advanced, false) // More horizontal 2cm crosses the threshold.
      await fence('advanced')
      if (enabled) await wait(() => last()?.[2] === 4, 'verified wading did not charge horizontal motion')
      await sustain(advanced, 650)
      assert.deepEqual(last(), [20, 20, enabled ? 4 : 5], 'unchanged or disabled wading changed more vitals')
      assert.ok(state.air.every(air => air === 300), 'dry eyes must not spend any breath')
      console.log(`PASS ${state.version}: known source water and dry eyes ${enabled ? 'cost only rounded horizontal movement' : 'remain inert by default'}.`)
      return
    }
    if (enabled) await wait(() => last()?.[2] === 4, 'verified underwater direction did not charge food')
    else assert.deepEqual(last(), [20, 20, 5], 'water exhaustion enabled with default vitals')
    await sustain(moved, 650)
    assert.deepEqual(last(), [20, 20, enabled ? 4 : 5], 'stationary samples or surface crossing changed more vitals')
    console.log(`PASS ${state.version}: one verified source-water movement ${enabled ? 'charges rounded three-axis distance only' : 'is inert without opt-in'}.`)
    return
  }
  if (testAirFlowingCap) {
    await wait(() => {
      const column = y => state.bot.blockAt(new Vec3(Math.floor(x), y, 5))
      const cap = column(7)
      return [5, 6].every(y => column(y)?.name === 'water' && Number(column(y).getProperties().level) === 0) &&
        cap?.name === 'water' && Number(cap.getProperties().level) === 3
    }, 'expected exact source feet/head states and a flowing cap')
    await sustain([x, 5.34, 5.5], 1050) // eye 6.96: above 8/9 but below the top of the continued fluid
    if (enabled) {
      assert.ok(state.air.at(-1) < 300, 'flowing water above did not keep high eyes submerged')
      await sustain(dry, 1050)
      assert.equal(state.air.at(-1), 300, 'moving above the flowing cap did not restore air')
    } else {
      assert.deepEqual(state.air, [])
    }
    assert.equal(hp(), 20)
    console.log(`PASS ${state.version}: a flowing cap above an exact source ${enabled ? 'keeps high eyes submerged' : 'leaves default vitals untouched'}.`)
    return
  }
  if (testAirSurface) {
    // All points use standing eyes (feet + 1.62); the packet samples are
    // inside the same known column with exact source-water feet/head cells.
    await sustain([x, 4.34, 5.5], 1050) // eye 5.96, source above the head
    if (!enabled) {
      assert.deepEqual(state.air, [])
      assert.equal(hp(), 20)
      console.log(`PASS ${state.version}: no air HUD packets at source-fluid boundaries with default vitals.`)
      return
    }
    const covered = state.air.at(-1)
    assert.ok(covered < 300, 'eyes at 5.96 under a source above must spend breath')
    await sustain([x, 5.24, 5.5], 950) // eye 6.86, below exposed 6 + 8/9
    const below = state.air.at(-1)
    assert.ok(below < covered, 'eyes below the exposed 8/9 surface must keep spending breath')
    await sustain([x, 5.34, 5.5], 1050) // eye 6.96, above fluid but still inside head block
    assert.equal(state.air.at(-1), 300, 'eyes above the exposed surface must regain breath')
    assert.equal(hp(), 20)
    console.log(`PASS ${state.version}: known full source column and exposed 8/9 fluid height drive the native air HUD.`)
    return
  }
  if (testAirProtocol) {
    await sustain(wet, 2500)
    if (!enabled) {
      assert.deepEqual(state.air, [], 'disabled vitals sent an air HUD packet')
      assert.equal(hp(), 20)
      console.log(`PASS ${state.version}: no air HUD packets with default vitals.`)
      return
    }
    const falling = state.air.slice()
    assert.ok(falling.length >= 5 && falling[0] < 300 && falling.at(-1) < falling[0])
    assert.ok(falling.every((air, i) => i === 0 || air < falling[i - 1]), 'air samples did not strictly descend')
    const prior = falling.at(-1)
    assert.equal(hp(), 20)
    const beginDry = state.air.length
    await sustain(dry, 600)
    assert.ok(state.air.slice(beginDry).some(air => air > prior), 'surfacing did not restore air')
    await sustain(dry, 1200)
    assert.equal(state.air.at(-1), 300)
    await sustain(wet, 1000)
    assert.ok(state.air.at(-1) < 300, 'second immersion did not spend air')
    const beforeTeleportReset = state.air.length
    state.bot.chat('/tp ' + dry.join(' '))
    await wait(() => state.air.slice(beforeTeleportReset).includes(300), 'teleport did not restore full air HUD')
    assert.equal(hp(), 20)
    console.log(`PASS ${state.version}: native air metadata drains from water, refills at surface and resets on teleport.`)
    return
  }
  await sustain(wet, 14000)
  assert.equal(hp(), 20, 'submerged air budget ended too soon')
  await sustain(wet, enabled ? 6500 : 3600, enabled ? 20 : null)
  assert.equal(hp(), enabled ? 18 : 20, 'expected exact first drowning damage only when enabled')
  if (testPlainHelmetAir && enabled) {
    const helmet = state.bot.inventory.slots[5]
    assert.equal(helmet?.name, index === 1 ? 'diamond_helmet' : 'iron_helmet')
    assert.equal(helmet?.durabilityUsed ?? 0, 0)
    assert.ok(state.air.some(air => air > 0 && air < 300) && state.air.includes(0),
      'a plain equipped helmet must not suppress the authoritative air countdown')
    const mark = state.air.length
    await sustain(dry, 1150)
    assert.ok(state.air.slice(mark).some(air => air > 0), 'plain helmet suppressed air recovery')
    assert.equal(hp(), 18, 'surfacing with a plain helmet must stop underwater damage')
    console.log(`PASS ${state.version}: server-attested ${helmet.name} does not grant breathing; exact damage, air and armor conserved.`)
    return
  }
  if (enabled && testAirRecovery) {
    await sustain(dry, 650)
    assert.equal(hp(), 18, 'surfacing must stop underwater damage')
    await sustain(wet, 1100)
    assert.equal(hp(), 18, 'short surfacing should restore more than one second of air')
    await sustain(wet, 4300, 18)
    assert.equal(hp(), 16, 'second immersion incorrectly refilled the entire air supply')
    await sustain(dry, 4500)
    await sustain(wet, 5500)
    assert.equal(hp(), 16, 'long surfacing should refill the air supply')
    console.log(`PASS ${state.version}: brief surfacing partly refills air; a long surface interval replenishes it.`)
    return
  }
  await sustain(dry, 1150)
  assert.equal(hp(), enabled ? 18 : 20, 'surfacing must stop underwater damage')
  await sustain(wet, 1150)
  assert.equal(hp(), enabled ? 18 : 20, 'restored air must keep the next short dip safe')
  console.log(`PASS ${state.version}: source-water drowning ${enabled ? 'waits the air budget, deals 2 HP and restores air on surfacing' : 'is disabled by default'}.`)
}

async function checkPeacefulSaturation (server, state, scenario) {
  const wait = (ready, label, timeout) => until(ready, state.version + ': ' + label, () => problem(server, state), timeout)
  const last = () => state.health.at(-1)
  await wait(() => last()?.[0] === 20 && last()?.[1] === 20, 'initial full health and food missing')
  if (!scenario.active) {
    await sleep(2350)
    assert.deepEqual(last(), [20, 20, 5], 'saturation changed without both flags and Peaceful')
    console.log(`PASS ${state.version}: no peaceful saturation without all prerequisites (${scenario.label}).`)
    return
  }
  await wait(() => last()?.[2] >= 7, 'missing separately opted-in peaceful saturation')
  assert.deepEqual(state.health.slice(0, 3), [[20, 20, 5], [20, 20, 6], [20, 20, 7]])
  await wait(() => last()?.[2] === 20, 'peaceful saturation did not reach cap', 20000)
  const capped = state.health.length
  await sleep(1250)
  assert.equal(state.health.length, capped, 'saturation advanced after cap')
  assert.deepEqual(state.health.slice(1).map(row => row[2]), Array.from({ length: 15 }, (_, i) => 6 + i))
  console.log(`PASS ${state.version}: native peaceful saturation rises by exact one-point steps and stops at 20.`)
}

async function checkPeaceful (server, state, enabled) {
  const wait = (ready, label) => until(ready, state.version + ': peaceful: ' + label,
    () => problem(server, state))
  const last = () => state.health.at(-1)
  await wait(() => last()?.[0] === 20 && last()?.[1] === 20, 'initial vitals not received')
  state.bot.chat('/morecore test-vitals exhaust 20')
  await wait(() => last()?.[2] === 0, 'saturation did not drain before hunger')
  const mark = state.health.length
  state.bot.chat('/morecore test-vitals exhaust 20')
  state.bot.chat('/morecore test-vitals damage 3')
  await wait(() => last()?.[0] === 17 && last()?.[1] === 15, 'exact low-health and low-food start not received')
  if (!enabled) {
    await sleep(1450)
    assert.deepEqual(last(), [17, 15, 0], state.version + ': peaceful refill despite food flag off')
  } else {
    await wait(() => last()?.[0] === 20 && last()?.[1] === 20, 'health and hunger did not refill')
    const after = state.health.slice(mark)
    for (const food of [16, 17, 18, 19, 20]) {
      assert.ok(after.some(packet => packet[1] === food), state.version + ': missed one-food refill')
    }
    for (const hp of [18, 19, 20]) {
      assert.ok(after.some(packet => packet[0] === hp), state.version + ': missed one-HP refill')
    }
    assert.ok(after.every(packet => packet[2] === 0), state.version + ': refill unexpectedly changed saturation')
  }
  console.log(`PASS ${state.version}: peaceful HP and hunger refill follow the food flag ${enabled}; no saturation is spent or created.`)
}

async function checkStarvation (server, state, scenario) {
  const wait = (ready, label) => until(ready, state.version + ': ' + scenario.difficulty + ': ' + label,
    () => problem(server, state))
  const last = () => state.health.at(-1)
  await wait(() => last()?.[0] === 20 && last()?.[1] === 20, 'initial health not received')
  const health = scenario.difficulty === 'easy' ? 11 : 2
  state.bot.chat('/morecore test-vitals damage ' + (20 - health))
  await wait(() => last()?.[0] === health, 'near-threshold starting health not observed')
  state.bot.chat('/morecore test-vitals exhaust 20')
  await wait(() => last()?.[2] === 0, 'not saturated')
  for (let food = 15; food >= 0; food -= 5) {
    state.bot.chat('/morecore test-vitals exhaust 20')
    await wait(() => last()?.[0] === health && last()?.[1] === food, 'failed to drain food')
  }
  const cutoff = state.health.length
  const damage = () => state.hurt.filter(p => p.entityId === state.bot.entity?.id)
  const expectEvents = async count => {
    if (count) await wait(() => damage().length >= count, 'missing native starvation notification')
    assert.equal(damage().length, count, 'starvation notification count differs from real HP changes')
    if (!state.legacy) {
      for (const packet of damage()) {
        assert.deepEqual([packet.sourceTypeId, packet.sourceCauseId, packet.sourceDirectId],
          [state.version === '1.21.4' ? 39 : 40, 0, 0])
        assert.equal(packet.sourcePosition ?? null, null)
      }
    }
  }
  await sleep(2800)
  assert.deepEqual(state.health.slice(cutoff), [], 'starvation fired too early')
  await expectEvents(0)
  if (scenario.enabled && scenario.difficulty !== 'peaceful') {
    await wait(() => state.health.slice(cutoff).some(p => p[0] === health - 1 && p[1] === 0),
      'missing first one-point starvation hit')
    await expectEvents(1)
    if (scenario.death) {
      await wait(() => state.health.slice(cutoff).some(p => p[0] === 0 && p[1] === 0),
        'hard starvation did not kill with the death opt-in')
      assert.deepEqual(state.health.slice(cutoff), [[1, 0, 0], [0, 0, 0]], 'unexpected lethal starvation cadence')
      await expectEvents(2)
      state.bot.respawn()
      await wait(() => last()?.[0] === 20 && last()?.[1] === 20, 'ordinary respawn did not reset starvation')
      console.log(`PASS ${state.version}: hard starvation deals one point per step and respects the death flag.`)
      return
    }
    await sleep(4400)
    assert.deepEqual(state.health.slice(cutoff), [[health - 1, 0, 0]], 'difficulty floor failed')
    await expectEvents(1)
  } else {
    await sleep(1700)
    assert.deepEqual(state.health.slice(cutoff), [], 'starvation changed vitals while off or on Peaceful')
    await expectEvents(0)
  }
  console.log(`PASS ${state.version}: ${scenario.difficulty} starvation ${scenario.enabled ? 'honors its difficulty floor' : 'is disabled by default'}.`)
}

async function check (server, state, index, enabled) {
  const x = 5.5 + index * 160
  const z = 5.5
  const fail = () => problem(server, state)
  const wait = (ready, message) => until(ready, state.version + ': ' + message, fail)
  await wait(() => state.bot.entity && state.positions, 'initial spawn not observed')
  const same = (a, b) => a?.length === b.length && b.every((value, i) => value === a[i])
  const sendFence = async () => {
    const marker = `mcvitals_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(p => p.includes(marker)), 'server did not process follow-up command')
    await sleep(120)
  }
  const tele = async y => {
    const previous = state.positions
    const to = [x, y, z]
    state.bot.chat('/tp ' + to.join(' '))
    await wait(() => state.positions > previous && same(state.position, to), 'fixture teleport not observed')
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), 3, Math.floor(z)))?.name === (testPathFall ? (state.version === '1.16.5' ? 'grass_path' : 'dirt_path') : testFarmlandFall ? 'farmland' : testCarpetFall ? 'stone' : 'grass_block'),
      'flat fixture terrain not loaded')
    await sendFence()
  }
  const trip = async points => {
    for (const [height, onGround] of points) {
      positionPacket(state, [x, height, z], onGround)
      await sleep(65)
    }
    await sendFence()
  }
  const fall = async () => {
    await tele(12)
    await trip([[12, false], [11, false], [9, false], [7, false], [5, false], [4, true]])
  }
  const expectUnchanged = (mark, label) => assert.deepEqual(state.health.slice(mark), [], label)
  const expectLast = async (value, label, mark) => {
    await wait(() => state.health.slice(mark).some(p => same(p, value)), label)
    assert.deepEqual(state.health.slice(mark), [value], label)
  }
  const command = async (text, value, label) => {
    const mark = state.health.length
    state.bot.chat('/morecore test-vitals ' + text)
    await sendFence()
    if (value) await expectLast(value, label, mark)
    else expectUnchanged(mark, label)
  }
  const mode = async name => {
    state.bot.chat('/gamemode ' + name)
    await wait(() => state.bot.game.gameMode === name, 'gamemode change not observed: ' + name)
    await sendFence()
  }

  if (testSlabJump) {
    await mode('creative')
    await tele(6)
    const Item = prismarineItem(state.bot.registry)
    const slab = new Item(state.bot.registry.itemsByName.stone_slab.id, 1)
    await state.bot.creative.setInventorySlot(36, slab)
    state.bot.setQuickBarSlot(0)
    const surface = new Vec3(Math.floor(x), 4, Math.floor(z))
    state.bot._client.write('block_place', {
      hand: 0, location: surface.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await wait(() => {
      const placed = state.bot.blockAt(surface)
      return placed?.name === 'stone_slab' && placed.getProperties().type === 'bottom' &&
        placed.getProperties().waterlogged === false
    }, 'native dry lower stone slab missing')
    await mode('survival')
    if (enabled) await command('exhaust 3.85', null, 'slab takeoff exhaustion prime must be hidden')
    state.bot._client.write('entity_action', {
      entityId: state.bot.entity.id, actionId: 'start_sprinting', jumpBoost: 0
    })
    const mark = state.health.length
    const takeoff = height => {
      positionPacket(state, [x, height, z], true)
      positionPacket(state, [x, height + 0.42, z], false)
      positionPacket(state, [x, height + 0.42, z], false)
    }
    takeoff(4.515)
    await sendFence()
    expectUnchanged(mark, 'offset start should not masquerade as confirmed slab support')
    takeoff(4.5)
    await sendFence()
    if (enabled) {
      await expectLast([20, 20, 4], 'real centered sprint jump from lower slab must spend one exact cost', mark)
      await command('exhaust 3.8', null, 'repeat airborne packet must leave no extra charge')
    } else {
      expectUnchanged(mark, 'slab jump exhaustion remains disabled by default')
    }
    console.log(`PASS ${state.version}: backed lower slab sprint jump ${enabled ? 'charges once' : 'stays disabled'}; wrong height and repeats stay quiet.`)
    return
  }

  if (testCardinalJump) {
    await tele(4)
    if (enabled) await command('exhaust 3.85', null, 'takeoff exhaustion prime must be hidden')
    const start = [x + 0.4, 4, z + 0.4]
    const sprint = actionId => state.bot._client.write('entity_action', {
      entityId: state.bot.entity.id, actionId, jumpBoost: 0
    })
    positionPacket(state, start, true)
    await sendFence()
    const mark = state.health.length
    sprint('start_sprinting')
    // Equal stock-height rise and short horizontal distance are insufficient
    // when the trajectory crosses a diagonal corner rather than one face.
    positionPacket(state, [x + 0.6, 4.42, z + 0.6], false)
    await sendFence()
    expectUnchanged(mark, 'diagonal takeoff would charge without a checked swept column')
    positionPacket(state, start, true)
    await sendFence()
    const landing = [x + 0.6, 4.42, z + 0.4]
    positionPacket(state, landing, false)
    positionPacket(state, landing, false)
    await sendFence()
    if (enabled) {
      await expectLast([20, 20, 4], 'one verified cardinal sprint takeoff must charge exhaustion', mark)
      await command('exhaust 3.8', null, 'a duplicate airborne sample must not leave a second jump cost')
    } else {
      expectUnchanged(mark, 'cardinal jump cost must remain disabled')
    }
    console.log(`PASS ${state.version}: cardinal sprint takeoff ${enabled ? 'charges once' : 'stays disabled'}; diagonals stayed quiet.`)
    return
  }

  if (testJumpCost) {
    await tele(4)
    const sprint = actionId => state.bot._client.write('entity_action', {
      entityId: state.bot.entity.id, actionId, jumpBoost: 0
    })
    const sameX = (y, ground) => positionPacket(state, [x, y, z], ground)
    const mark = state.health.length
    sprint('start_sprinting')
    // Tiny and duplicate-airborne samples must never create exhaustion.
    for (let i = 0; i < 21; i++) {
      sameX(4, true)
      sameX(4.1, false)
      sameX(4, true)
      sameX(4.42, false)
      sameX(4.42, false)
      await sleep(175)
      sameX(4, true)
      await sleep(300)
    }
    sprint('stop_sprinting')
    await sendFence()
    if (enabled) {
      await expectLast([20, 20, 4], '21 sprint jumps must spend exactly one saturation', mark)
    } else {
      expectUnchanged(mark, 'jump cost disabled without experimental vitals')
    }
    console.log(`PASS ${state.version}: 21 verified sprint takeoffs ${enabled ? 'spent one saturation' : 'remain free with opt-in off'}; tiny and repeat-airborne packets did not add cost.`)
    return
  }

  if (testCampfire) {
    await mode('creative')
    await tele(6)
    const Item = prismarineItem(state.bot.registry)
    await state.bot.creative.setInventorySlot(36, new Item(state.bot.registry.itemsByName[testCampfire].id, 1))
    state.bot.setQuickBarSlot(0)
    const ground = new Vec3(Math.floor(x), 3, Math.floor(z))
    const surface = ground.offset(0, 1, 0)
    state.bot._client.write('block_place', {
      hand: 0, location: ground, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await wait(() => {
      const placed = state.bot.blockAt(surface)
      return placed?.name === testCampfire && placed.getProperties().lit === true &&
        placed.getProperties().waterlogged === false
    }, 'actual lit dry campfire missing')
    const contact = (grounded, offset = 0) => positionPacket(state, [x, 4 + 7 / 16 + offset, z], grounded)
    const exit = () => positionPacket(state, [x + 1, 4, z], true)
    const quiet = async (label, action) => {
      const mark = state.health.length
      action()
      await sleep(600)
      await sendFence()
      expectUnchanged(mark, label)
    }
    await quiet('Creative center should be immune', () => contact(true))
    exit()
    await sendFence()
    await mode('survival')
    await quiet('airborne contact is not confirmed standing contact', () => contact(false))
    await quiet('wrong height is not campfire support', () => contact(true, 0.015))
    if (enabled) {
      await command('exhaust 3.85', null, 'two contact fees should cross the exhaustion threshold only on the second hit')
      if (state.legacy) {
        state.bot._client.write('entity_action', {
          entityId: state.bot.entity.id, actionId: 'start_sneaking', jumpBoost: 0
        })
      } else {
        state.bot._client.write('player_input', { inputs: { shift: true } })
      }
      const amount = testCampfire === 'soul_campfire' ? 2 : 1
      const mark = state.health.length
      const hurtStart = state.hurt.length
      contact(true)
      await wait(() => same(state.health.at(-1), [20 - amount, 20, 5]), 'first exact campfire contact did not hurt while sneaking')
      const first = performance.now()
      await wait(() => same(state.health.at(-1), [20 - 2 * amount, 20, 4]), 'second exact contact did not repeat with the damage-source exhaustion')
      assert.ok(performance.now() - first >= 380, 'campfire contact bypassed the ten-tick cadence')
      exit()
      await quiet('leaving campfire must stop damage', () => {})
      assert.deepEqual(state.health.slice(mark), [[20 - amount, 20, 5], [20 - 2 * amount, 20, 4]])
      const hits = state.hurt.slice(hurtStart).filter(p => p.entityId === state.bot.entity?.id)
      assert.equal(hits.length, 2, 'two real health changes must have two damage notifications')
      if (!state.legacy) {
        for (const hit of hits) {
          assert.deepEqual([hit.sourceTypeId, hit.sourceCauseId, hit.sourceDirectId], [3, 0, 0])
        }
      }
    } else await quiet('campfire damage stays off by default', () => contact(true))
    console.log(`PASS ${state.version}: exact dry ${testCampfire} center ${enabled ? 'hurts even sneaking, with cadence and exhaustion' : 'is disabled by default'}.`)
    return
  }

  if (testHotFloor) {
    await mode('creative')
    await tele(6)
    const Item = prismarineItem(state.bot.registry)
    const magma = new Item(state.bot.registry.itemsByName.magma_block.id, 1)
    state.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(magma) })
    state.bot._client.write('held_item_slot', { slotId: 0 })
    const ground = new Vec3(Math.floor(x), 3, Math.floor(z))
    state.bot._client.write('block_place', {
      hand: 0, location: ground, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await wait(() => state.bot.blockAt(ground.offset(0, 1, 0))?.name === 'magma_block', 'fixture magma not placed')
    const sneak = value => {
      if (state.legacy) {
        state.bot._client.write('entity_action', {
          entityId: state.bot.entity.id, actionId: value ? 'start_sneaking' : 'stop_sneaking', jumpBoost: 0
        })
      } else {
        state.bot._client.write('player_input', { inputs: { shift: value } })
      }
    }
    const contact = grounded => positionPacket(state, [x, 5, z], grounded)
    const exit = () => positionPacket(state, [x + 1, 4, z], true)
    const quiet = async (label, action) => {
      const mark = state.health.length
      action()
      await sleep(650)
      await sendFence()
      expectUnchanged(mark, label)
    }
    await quiet('Creative is immune to magma contact', () => contact(true))
    exit()
    await sendFence()
    await mode('survival')
    if (enabled && testHotFloorExhaustion) {
      await command('exhaust 3.85', null, 'priming magma exhaustion must be below the wire threshold')
    }
    await quiet('airborne sample alone cannot start magma contact', () => contact(false))
    sneak(true)
    await quiet('sneaking over magma stays safe', () => contact(true))
    exit()
    sneak(false)
    await sendFence()
    if (enabled) {
      const mark = state.health.length
      contact(true)
      await wait(() => same(state.health.at(-1), [19, 20, 5]), 'first contact must deal one damage')
      const first = performance.now()
      await wait(() => state.health.at(-1)?.[0] === 18, 'stationary magma contact must repeat')
      const second = [18, 20, testHotFloorExhaustion ? 4 : 5]
      assert.deepEqual(state.health.at(-1), second, 'second magma hit must publish health and damage-source exhaustion together')
      assert.ok(performance.now() - first >= 380, 'hot-floor damage ignored its 10-tick rate')
      exit()
      await sleep(650)
      await sendFence()
      assert.deepEqual(state.health.slice(mark), [[19, 20, 5], second], 'stepping off magma must leave no damage debt')
      if (testHotFloorExhaustion) {
        await command('exhaust 3.875', null, 'airborne, sneaking and exit must not accumulate hidden exhaustion')
        console.log(`PASS ${state.version}: two legal magma hits charge their exact exhaustion in the damage update.`)
      }
    } else {
      await quiet('hot-floor damage disabled without opt-in', () => contact(true))
    }
    console.log(`PASS ${state.version}: known grounded magma contact ${enabled ? 'deals exact spaced damage and stops on exit' : 'is disabled by default'}; Creative, airborne and sneak stay quiet.`)
    return
  }

  if (testSprintSneak) {
    await tele(4)
    if (enabled) await command('exhaust 3.95', null, 'arming the crouch/sprint fatigue threshold')
    const before = state.health.length
    const action = actionId => state.bot._client.write('entity_action', {
      entityId: state.bot.entity.id, actionId, jumpBoost: 0
    })
    const sneak = value => {
      if (state.legacy) action(value ? 'start_sneaking' : 'stop_sneaking')
      else state.bot._client.write('player_input', { inputs: { shift: value } })
    }
    const move = async offset => {
      positionPacket(state, [x + offset, 4, z], true)
      await sendFence()
    }
    action('start_sprinting')
    await sendFence()
    sneak(true)
    await sendFence()
    await move(0.6)
    expectUnchanged(before, 'entering crouch must cancel the running sprint')
    action('start_sprinting')
    await sendFence()
    await move(1.2)
    expectUnchanged(before, 'new sprint must be refused while crouching')
    sneak(false)
    await sendFence()
    await move(1.8)
    expectUnchanged(before, 'releasing crouch must not resume a stale sprint')
    action('start_sprinting')
    await sendFence()
    await move(2.4)
    if (enabled) await expectLast([20, 20, 4], 'fresh standing sprint did not resume fatigue', before)
    else expectUnchanged(before, 'default-off vitals emitted a sprint update')
    console.log(`PASS ${state.version}: crouch cancels running or new sprint until a fresh standing action, without changing defaults.`)
    return
  }

  if (testSprintSlab) {
    await mode('creative')
    await tele(6)
    const bot = state.bot
    const Item = prismarineItem(bot.registry)
    bot._client.write('set_creative_slot', { slot: 36,
      item: Item.toNotch(new Item(bot.registry.itemsByName.stone_slab.id, 1)) })
    bot._client.write('held_item_slot', { slotId: 0 })
    const ground = new Vec3(Math.floor(x), 3, Math.floor(z))
    bot._client.write('block_place', {
      hand: 0, location: ground, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await wait(() => {
      const slab = bot.blockAt(ground.offset(0, 1, 0))
      return slab?.name === 'stone_slab' && slab.getProperties().type === 'bottom' &&
        slab.getProperties().waterlogged === false
    }, 'exact dry bottom sprint slab missing')
    await mode('survival')
    await tele(4.515)
    if (enabled) await command('exhaust 3.995', null, 'arming the exact slab sprint threshold')
    const before = state.health.length
    const sprint = actionId => bot._client.write('entity_action', { entityId: bot.entity.id, actionId, jumpBoost: 0 })
    positionPacket(state, [x, 4.515, z], true)
    await sendFence()
    sprint('start_sprinting')
    positionPacket(state, [x + 0.1, 4.515, z], true)
    await sendFence()
    expectUnchanged(before, 'grounded client alone cannot charge above the dry slab top')
    positionPacket(state, [x, 4.5, z], true)
    await sendFence()
    expectUnchanged(before, 'falling from the wrong height is not grounded slab travel')
    positionPacket(state, [x + 0.1, 4.5, z], true)
    await sendFence()
    if (enabled) await expectLast([20, 20, 4], 'real level sprint moved on the exact dry slab', before)
    else expectUnchanged(before, 'sprint fatigue must remain off at defaults')
    console.log(`PASS ${state.version}: exact dry slab sprint ${enabled ? 'charges at real contact only' : 'keeps fatigue disabled'}.`)
    return
  }

  if (testSprintRounded) {
    await tele(4)
    if (enabled) await command('exhaust 3.9984', null, 'arming the exact exhaustion boundary')
    const before = state.health.length
    const action = actionId => state.bot._client.write('entity_action', {
      entityId: state.bot.entity.id, actionId, jumpBoost: 0
    })
    action('start_sprinting')
    await sendFence()
    positionPacket(state, [x + 0.014, 4, z], true) // 1.4 cm rounds to one.
    await sendFence()
    expectUnchanged(before, 'one rounded sprint centimetre should not reach the threshold')
    positionPacket(state, [x + 0.018, 4, z], true) // Additional 0.4 cm rounds to zero.
    await sendFence()
    expectUnchanged(before, 'sub-centimetre sprint travel must not charge exhaustion')
    positionPacket(state, [x + 0.024, 4, z], true) // 0.6 cm rounds to one.
    await sendFence()
    if (enabled) await expectLast([20, 20, 4], 'second rounded centimetre should cross the food threshold', before)
    else expectUnchanged(before, 'ordinary sprint cost should stay disabled')
    const after = state.health.length
    if (enabled) await command('exhaust 3.9989', null, 'arming the walk boundary after the exact sprint debit')
    action('stop_sprinting')
    await sendFence()
    positionPacket(state, [x + 0.034, 4, z], true)
    await sendFence()
    expectUnchanged(after, 'ordinary walk should not spend sprint exhaustion')
    console.log(`PASS ${state.version}: grounded sprint ${enabled ? 'charges only rounded horizontal centimetres' : 'remains opt-in'}.`)
    return
  }

  if (testCardinalFall) {
    const crossing = async diagonal => {
      await tele(12)
      for (const [at, onGround] of [
        [[x, 12, z], false], [[x, 11, z], false], [[x, 9, z], false], [[x, 7, z], false],
        [[x + 0.6, 5, z + (diagonal ? 0.6 : 0)], false],
        [[x + 0.6, 4, z + (diagonal ? 0.6 : 0)], true]
      ]) {
        positionPacket(state, at, onGround)
        await sleep(65)
      }
      await sendFence()
    }
    const before = state.health.length
    await crossing(true)
    expectUnchanged(before, 'unverified diagonal fall crossing must discard the prior trace')
    await crossing(false)
    if (enabled) await expectLast([15, 20, 5], 'known cardinal crossing lost the eight-block fall trace', before)
    else expectUnchanged(before, 'cardinal fall damage remains opt-in')
    const after = state.health.length
    positionPacket(state, [x + 0.6, 4, z], true)
    await sendFence()
    expectUnchanged(after, 'repeated landing cannot charge a second fall')
    console.log(`PASS ${state.version}: known dry cardinal crossing ${enabled ? 'keeps one exact fall trace, not diagonal' : 'keeps fall damage disabled'}.`)
    return
  }

  if (testVoidDamage) {
    await mode('creative')
    let baseline = state.health.length
    await tele(-129)
    await sleep(600)
    expectUnchanged(baseline, 'Creative must not be sampled by bounded Survival void damage')
    await tele(4)
    await mode('survival')
    baseline = state.health.length
    await tele(-128)
    await sleep(600)
    expectUnchanged(baseline, 'exact below-world boundary is still safe')
    await tele(-129)
    if (enabled) {
      await wait(() => state.health.slice(baseline).some(p => same(p, [12, 20, 5])),
        'stationary confirmed player did not receive successive void pulses')
      assert.deepEqual(state.health.slice(baseline, baseline + 2), [[16, 20, 5], [12, 20, 5]])
    } else {
      await sleep(700)
      expectUnchanged(baseline, 'void damage must default off')
    }
    await tele(4)
    const escaped = state.health.length
    await sleep(650)
    expectUnchanged(escaped, 'void damage may not follow an escaped player')
    console.log(`PASS ${state.version}: exact void boundary, stationary ${enabled ? 'four-point pulses' : 'default-off'}, safe escape.`)
    return
  }

  if (testSoilFall) {
    const soil = testPathFall ? (state.version === '1.16.5' ? 'grass_path' : 'dirt_path') : 'farmland'
    const floor = () => state.bot.blockAt(new Vec3(Math.floor(x), 3, Math.floor(z)))
    const landing = 3 + 15 / 16
    const peak = landing + 6.5
    const land = async y => {
      await tele(peak - 0.5)
      assert.equal(floor()?.name, soil, 'exact fractional soil fixture missing')
      if (testFarmlandFall) assert.equal(Number(floor()?.getProperties().moisture), 0, 'dry farmland fixture missing')
      await trip([[peak, false], [peak - 0.5, false], [peak - 1.5, false], [8, false], [6, false], [y, true]])
    }
    const before = state.health.length
    await land(landing + 0.015)
    expectUnchanged(before, 'grounded packet above farmland is not a landing')
    await land(landing)
    if (enabled) await expectLast([16, 20, 5], 'exact farmland top must charge four fall damage once', before)
    else expectUnchanged(before, 'farmland damage remains opt-in')
    const after = state.health.length
    await trip([[landing, true], [landing, true]])
    expectUnchanged(after, 'repeated farmland landing cannot charge a second fall')
    assert.equal(floor()?.name, soil, 'fall accounting must not replace the soil')
    console.log(`PASS ${state.version}: exact ${soil} landing ${enabled ? 'charges one fall' : 'keeps damage disabled'}, no terrain edits.`)
    return
  }

  if (testBedFall || testSlabFall || testFenceFall || testUpperSlabFall || testCarpetFall) {
    await mode('creative')
    await tele(6)
    const Item = prismarineItem(state.bot.registry)
    const blockName = testCarpetFall ? 'white_carpet' : testFenceFall ? 'oak_fence' : testSlabFall || testUpperSlabFall ? 'stone_slab' : 'red_bed'
    const surface = new Item(state.bot.registry.itemsByName[blockName].id, 1)
    const ground = new Vec3(Math.floor(x), 3, Math.floor(z))
    const oppositeSupport = ground.offset(-1, 1, 0)
    if (testCarpetFall) {
      await wait(() => state.bot.blockAt(ground)?.name === 'stone', 'exact stone floor for carpet missing')
    }
    if (testUpperSlabFall) {
      state.bot.chat(`/setblock ${oppositeSupport.x} ${oppositeSupport.y} ${oppositeSupport.z} stone`)
      await wait(() => state.bot.blockAt(oppositeSupport)?.name === 'stone', 'native side support for upper slab missing')
    }
    await state.bot.creative.setInventorySlot(36, surface)
    state.bot.setQuickBarSlot(0)
    state.bot._client.write('block_place', {
      hand: 0, location: testUpperSlabFall ? oppositeSupport : ground, direction: testUpperSlabFall ? 5 : 1,
      cursorX: testUpperSlabFall ? 1 : 0.5, cursorY: testUpperSlabFall ? 0.75 : 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await wait(() => {
      const placed = state.bot.blockAt(ground.offset(0, 1, 0))
      return placed?.name === blockName && (!testFenceFall || placed.getProperties().waterlogged === false) &&
        (!(testSlabFall || testUpperSlabFall) ||
        (placed.getProperties().type === (testUpperSlabFall ? 'top' : 'bottom') && placed.getProperties().waterlogged === false))
    }, 'fixture landing surface not placed in the exact state')
    await mode('survival')
    const landing = 4 + (testCarpetFall ? 1 / 16 : testFenceFall ? 1.5 : testUpperSlabFall ? 1 : testSlabFall ? 0.5 : 9 / 16)
    const peak = landing + 6.5
    const land = async y => {
      await tele(peak - 0.5)
      // The exact peak must be an airborne movement sample, not the teleport.
      await trip([[peak, false], [peak - 0.5, false], [peak - 1.5, false], [8, false], [6, false], [y, true]])
    }
    const before = state.health.length
    await land(landing + 0.015)
    expectUnchanged(before, 'grounded packet above the collision top should not land')
    await land(landing)
    if (enabled) await expectLast([testSlabFall || testFenceFall || testUpperSlabFall || testCarpetFall ? 16 : 19, 20, 5], 'exact collision top must charge its proper fall damage', before)
    else expectUnchanged(before, 'partial landing fall damage remains opt-in')
    const after = state.health.length
    await trip([[landing, true], [landing, true]])
    expectUnchanged(after, 'partial landing may not repeat damage')
    console.log(`PASS ${state.version}: centered ${blockName} landing ${enabled ? 'charges its exact damage once' : 'keeps damage disabled'}.`)
    return
  }

  if (testHoneyFall) {
    await mode('creative')
    await tele(6)
    const Item = prismarineItem(state.bot.registry)
    const honey = new Item(state.bot.registry.itemsByName.honey_block.id, 1)
    state.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(honey) })
    state.bot._client.write('held_item_slot', { slotId: 0 })
    const ground = new Vec3(Math.floor(x), 3, Math.floor(z))
    state.bot._client.write('block_place', {
      hand: 0, location: ground, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await wait(() => state.bot.blockAt(ground.offset(0, 1, 0))?.name === 'honey_block', 'fixture honey not placed')
    await mode('survival')
    const landing = 4 + 15 / 16
    const peak = landing + 8
    const land = async y => {
      await tele(peak - 0.5)
      // The exact peak must be an airborne movement sample, not the teleport.
      await trip([[peak, false], [12, false], [10, false], [8, false], [6, false], [y, true]])
    }
    const before = state.health.length
    await land(landing + 0.015)
    expectUnchanged(before, 'grounded packet above the collision top should not land')
    await land(landing)
    if (enabled) await expectLast([19, 20, 5], 'honey should charge one damage point at the exact collision top', before)
    else expectUnchanged(before, 'honey fall damage remains opt-in')
    const after = state.health.length
    await trip([[landing, true], [landing, true]])
    expectUnchanged(after, 'honey landing may not repeat damage')
    console.log(`PASS ${state.version}: valid centered honey landing ${enabled ? 'charges one reduced damage hit' : 'keeps damage disabled'}.`)
    return
  }

  if (testSlimeFall) {
    await mode('creative')
    await tele(6)
    const Item = prismarineItem(state.bot.registry)
    const slime = new Item(state.bot.registry.itemsByName.slime_block.id, 1)
    state.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(slime) })
    state.bot._client.write('held_item_slot', { slotId: 0 })
    const ground = new Vec3(Math.floor(x), 3, Math.floor(z))
    state.bot._client.write('block_place', {
      hand: 0, location: ground, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await wait(() => state.bot.blockAt(ground.offset(0, 1, 0))?.name === 'slime_block', 'fixture slime not placed')
    await mode('survival')
    const sneak = value => {
      if (state.legacy) {
        state.bot._client.write('entity_action', {
          entityId: state.bot.entity.id, actionId: value ? 'start_sneaking' : 'stop_sneaking', jumpBoost: 0
        })
      } else {
        state.bot._client.write('player_input', { inputs: { shift: value } })
      }
    }
    const land = async crouched => {
      await tele(12)
      sneak(crouched)
      await sendFence()
      // Record the peak as actual airborne movement, not as the teleport destination.
      await trip([[13, false], [12, false], [10, false], [8, false], [6, false], [5, true]])
    }
    const before = state.health.length
    await land(false)
    expectUnchanged(before, 'ordinary slime landing should absorb fall damage')
    await land(true)
    if (enabled) await expectLast([15, 20, 5], 'crouching on slime must suppress its fall damage exemption', before)
    else expectUnchanged(before, 'slime fall damage remains opt-in')
    const after = state.health.length
    await trip([[5, true], [5, true]])
    expectUnchanged(after, 'slime landing may not repeat damage')
    console.log(`PASS ${state.version}: slime landing ${enabled ? 'cushions only without crouch' : 'keeps damage disabled'}; no bounce tested.`)
    return
  }

  if (testHayFall) {
    await mode('creative')
    await tele(6)
    const Item = prismarineItem(state.bot.registry)
    const hay = new Item(state.bot.registry.itemsByName.hay_block.id, 1)
    state.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(hay) })
    state.bot._client.write('held_item_slot', { slotId: 0 })
    const ground = new Vec3(Math.floor(x), 3, Math.floor(z))
    state.bot._client.write('block_place', {
      hand: 0, location: ground, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await wait(() => state.bot.blockAt(ground.offset(0, 1, 0))?.name === 'hay_block', 'fixture hay not placed')
    await sendFence()
    const hayFall = async (top) => {
      await tele(top)
      await trip([[top - 1, false], [10, false], [8, false], [6, false], [5, true]])
    }
    const creativeProof = state.health.length
    await hayFall(13)
    expectUnchanged(creativeProof, 'Creative mode over hay must not take fall damage')
    await mode('survival')
    const shorter = state.health.length
    await hayFall(12)
    expectUnchanged(shorter, 'seven-block hay landing is cushioned completely by the modern rule')
    const mark = state.health.length
    await hayFall(13)
    if (enabled) await expectLast([19, 20, 5], 'eight-block hay landing should deal one damage', mark)
    else expectUnchanged(mark, 'hay fall damage remains opt-in')
    const repeated = state.health.length
    await trip([[5, true], [5, true]])
    expectUnchanged(repeated, 'repeated landing flags must not repeat hay damage')
    console.log(`PASS ${state.version}: known hay landing ${enabled ? 'cushions seven blocks and deals one point at eight' : 'leaves opt-in fall damage disabled'}; Creative and repeated landing flags stay quiet.`)
    return
  }

  if (testEnvironmentalHurt) {
    await tele(4)
    const watcher = enter(server, { name: 'EnvWatcher' + index, version: versions[(index + 1) % versions.length] })
    await wait(() => watcher.bot.entity && watcher.positions, 'observer did not join')
    const destination = [x + 2, 4, z]
    state.bot.chat('/tp ' + watcher.name + ' ' + destination.join(' '))
    const entityId = state.bot.entity.id
    await wait(() => same(watcher.position, destination) && watcher.bot.entities[entityId],
      'near observer did not reach its arena and track the victim')
    const packets = viewer => viewer.hurt.filter(p => p.entityId === entityId)
    assert.deepEqual(packets(state), [])
    assert.deepEqual(packets(watcher), [])
    const mark = state.health.length
    await fall()
    if (enabled) {
      await expectLast([15, 20, 5], 'supported fall must apply exact damage', mark)
      await wait(() => packets(state).length && packets(watcher).length, 'native event missed victim or viewer')
      for (const viewer of [state, watcher]) {
        assert.equal(packets(viewer).length, 1)
        if (!viewer.legacy) {
          const [event] = packets(viewer)
          assert.deepEqual([event.sourceTypeId, event.sourceCauseId, event.sourceDirectId], [10, 0, 0])
          assert.equal(event.sourcePosition ?? null, null)
        }
      }
    } else {
      expectUnchanged(mark, 'fall damage must stay disabled by default')
    }
    await trip([[4, true], [4, true], [4, true]])
    assert.equal(packets(state).length, Number(enabled))
    assert.equal(packets(watcher).length, Number(enabled))
    console.log(`PASS ${state.version}: environmental damage notifies the victim and tracked watcher exactly once only when real damage applies.`)
    return
  }

  if (!enabled) {
    const mark = state.health.length
    await fall()
    expectUnchanged(mark, 'fall damage must stay disabled by default')
    await command('damage 8', null, 'operator fixture must stay disabled by default')
    console.log(`PASS ${state.version}: no experimental fall/command updates without opt-in.`)
    return
  }

  await wait(() => state.health.some(p => same(p, [20, 20, 5])), 'initial vitals snapshot not observed')
  await mode('creative')
  const creative = state.health.length
  await fall()
  expectUnchanged(creative, 'creative fall should not damage')
  await command('damage 8', null, 'operator fixture must not change creative vitals')
  await mode('survival')
  await tele(12)
  const unsupportedLanding = state.health.length
  await trip([[12, false], [10, false], [8, false], [6, true]])
  expectUnchanged(unsupportedLanding, 'airborne position cannot claim a supported landing')

  const mark = state.health.length
  await fall()
  await expectLast([15, 20, 5], 'one eight-block landing should deal five damage', mark)
  await trip([[4, true], [4, true], [4, true]])
  await expectLast([15, 20, 5], 'repeated landing flags must not repeat damage', mark)

  await command('heal 2', [17, 20, 5], 'heals exactly two points')
  await command('heal 21', null, 'oversize fixture amount must be refused')
  await command('heal 20', [20, 20, 5], 'healing is capped at twenty')
  await command('exhaust 20', [20, 20, 0], 'exhaustion drains saturation before food')
  await command('exhaust 4', [20, 19, 0], 'later exhaustion drains one food')
  const sprint = actionId => state.bot._client.write('entity_action', {
    entityId: state.bot.entity.id, actionId, jumpBoost: 0
  })
  const beforeSprint = state.health.length
  sprint('start_sprinting')
  for (let move = 0; move < 22; move++) {
    // At 20 TPS, these samples occupy separate ticks. Start/stop use symbolic
    // action IDs because the numeric wire mapping changes in 1.21.11.
    positionPacket(state, [x + (move % 2 === 0 ? 2 : 0), 4, z], true)
    await sleep(65)
  }
  sprint('stop_sprinting')
  await sendFence()
  await expectLast([20, 18, 0], 'supported sprint consumes exactly one more food point', beforeSprint)
  await command('damage 20', [1, 18, 0], 'experimental damage is nonlethal')
  await command('damage 4', null, 'additional damage at the floor must be quiet')
  console.log(`PASS ${state.version}: exact fall damage, creative immunity, unsupported/repeated landing ignored, capped healing, saturation-first exhaustion (including sprint) and nonlethal operator damage.`)
}

try {
  if (testSprintFood) {
    const server = await launch('sprint-food', true)
    await Promise.all(profiles.map(profile => checkSprintFood(server, enter(server, profile))))
    await stop(server, true)
  } else if (testDrowning) {
    for (const enabled of [false, true]) {
      const server = await launch(`drowning-${enabled}`, enabled)
      await Promise.all(profiles.map((profile, index) => checkDrowning(server, enter(server, profile), index, enabled)))
      await stop(server, true)
    }
  } else if (testPeacefulSaturation) {
    for (const scenario of [
      { label: 'no-flag', difficulty: 'peaceful', food: true },
      { label: 'no-food', difficulty: 'peaceful', saturation: true },
      { label: 'wrong-difficulty', difficulty: 'normal', food: true, saturation: true },
      { label: 'full', difficulty: 'peaceful', food: true, saturation: true, active: true }
    ]) {
      const server = await launch('peaceful-saturation-' + scenario.label, true, scenario)
      await Promise.all(profiles.map(profile => checkPeacefulSaturation(server, enter(server, profile), scenario)))
      await stop(server, true)
    }
  } else if (testPeaceful) {
    for (const enabled of [false, true]) {
      const server = await launch(`peaceful-${enabled}`, true, { difficulty: 'peaceful', food: enabled })
      await Promise.all(profiles.map(profile => checkPeaceful(server, enter(server, profile), enabled)))
      await stop(server, true)
    }
  } else if (testStarvation) {
    for (const scenario of [
      { difficulty: 'normal', enabled: false },
      { difficulty: 'peaceful', enabled: true },
      { difficulty: 'easy', enabled: true },
      { difficulty: 'normal', enabled: true },
      { difficulty: 'hard', enabled: true },
      { difficulty: 'hard', enabled: true, death: true }
    ]) {
      const server = await launch(`starve-${scenario.difficulty}-${scenario.enabled}-${Boolean(scenario.death)}`,
        true, scenario)
      await Promise.all(profiles.map(profile => checkStarvation(server, enter(server, profile), scenario)))
      await stop(server, true)
    }
  } else {
    for (const enabled of [false, true]) {
      const server = await launch(enabled ? 'opt-in' : 'default-off', enabled)
      await Promise.all(profiles.map((profile, index) => check(server, enter(server, profile), index, enabled)))
      await stop(server, true)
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
