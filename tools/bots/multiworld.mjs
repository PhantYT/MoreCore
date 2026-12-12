// Exercise in-session transfers across the three temporary worlds on loopback.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import nbt from 'prismarine-nbt'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-multiworld-'))
const binary = process.env.MC_MULTIWORLD_BINARY
  ? resolve(process.env.MC_MULTIWORLD_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const profiles = versions.map((version, i) => ({ version, name: `Multi${i}`, i }))
const worlds = {
  overworld: { id: 'minecraft:overworld', ground: 'grass_block', y: 4 },
  nether: { id: 'minecraft:the_nether', ground: 'netherrack', y: 64 },
  end: { id: 'minecraft:the_end', ground: 'end_stone', y: 64 }
}
const clients = new Set()
const weatherCheck = process.env.MC_MULTIWORLD_WEATHER === '1'
const borderCheck = process.env.MC_MULTIWORLD_BORDER === '1'
const dimensionCheck = process.env.MC_MULTIWORLD_EXECUTE_DIMENSION === '1'
const clearSky = [['stop_raining', 0], ['rain_level_change', 0], ['thunder_level_change', 0]]
const wetSky = thunder => [['start_raining', 0], ['rain_level_change', 1], ['thunder_level_change', thunder]]
const weatherReasons = new Set([...clearSky, ...wetSky(1)].map(([reason]) => reason))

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
    await sleep(25)
  }
}

function launch () {
  const proc = spawn(binary, [], {
    cwd: root, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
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

function problem (server, states = []) {
  return states.map(s => s.error).find(Boolean) ??
    server.error ?? (server.done ? new Error('Multiworld fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, experience: [], respawns: [], dimensions: [], loads: 0, connections: 0, weather: [], messages: [] }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${name} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked ${name}: ${JSON.stringify(reason)}`) })
  bot._client.on('registry_data', p => {
    if (p.id === 'minecraft:dimension_type') state.dimensions = p.entries
  })
  bot._client.on('login', p => {
    state.connections++
    state.login = p
    state.entityId = p.entityId
  })
  bot._client.on('position', () => { state.positions = (state.positions ?? 0) + 1 })
  bot._client.on('experience', p => {
    state.experience.push([p.experienceBar, p.level, p.totalExperience])
  })
  bot._client.on('respawn', p => {
    const d = p.worldState || p
    state.respawns.push({
      key: d.name ?? d.worldName,
      type: version === '1.16.5' ? nbt.simplify(d.dimension).effects : state.dimensions[d.dimension]?.key,
      keep: p.copyMetadata
    })
  })
  if (borderCheck) {
    state.border = []
    bot._client.on('initialize_world_border', p => state.border.push(['init', p.warningBlocks, p.warningTime]))
    bot._client.on('world_border', p => {
      if (p.action === 3) state.border.push(['init', p.warning_blocks, p.warning_time])
      if (p.action === 4) state.border.push(['time', p.warning_time])
      if (p.action === 5) state.border.push(['distance', p.warning_blocks])
    })
    bot._client.on('world_border_warning_delay', p => state.border.push(['time', p.warningTime]))
    bot._client.on('world_border_warning_reach', p => state.border.push(['distance', p.warningBlocks]))
  }
  if (weatherCheck || borderCheck) bot.on('messagestr', text => state.messages.push(text))
  if (weatherCheck) {
    bot._client.on('game_state_change', ({ reason, gameMode }) => {
      if (weatherReasons.has(reason)) state.weather.push([reason, gameMode])
    })
    bot._client.on('respawn', () => state.weather.push(['respawn', state.respawns.at(-1)?.key]))
  }
  bot._client.on('map_chunk', p => {
    if (p.x === 0 && p.z === 0) state.loads++
  })
  return state
}

function visible (state, other) {
  return Boolean(state.bot.entities[other.entityId])
}

function groundIs (state, world) {
  return state.bot.blockAt(new Vec3(0, world.y - 1, 0))?.name === world.ground
}

function command (server, text) {
  server.proc.stdin.write(text + '\n')
}

async function transfer (server, state, world, issue) {
  assert.ok(state.experience.length > 0, 'Initial player experience was not sent')
  assert.deepEqual(state.experience.at(-1), [0, 0, 0], 'Fresh player experience')
  const experienceBefore = state.experience.length
  const old = state.respawns.length
  const loads = state.loads
  const positions = state.positions ?? 0
  issue()
  await until(() => state.respawns.length > old && state.loads > loads && state.positions > positions && groundIs(state, world),
    `${state.name}: no respawn and terrain in ${world.id}; got ${JSON.stringify(state.respawns)}`,
    () => problem(server, [state]))
  assert.equal(state.respawns.length, old + 1, 'Expected exactly one Respawn packet')
  await until(() => state.experience.length > experienceBefore, 'Transfer did not resend experience')
  assert.deepEqual(state.experience.slice(experienceBefore), [[0, 0, 0]], 'Transfer sent incorrect experience')
  assert.deepEqual(state.respawns.at(-1), { key: world.id, type: world.id, keep: state.version === '1.16.5' ? true : 3 })
  assert.equal(state.connections, 1, 'Transfer must not reconnect or send a second login')
  // The client confirms SyncPlayerPosition; let the tick consume its acknowledgement.
  await sleep(150)
}

async function inject (state, slot, name, count) {
  const Item = prismarineItem(state.bot.registry)
  await state.bot.creative.setInventorySlot(slot, new Item(state.bot.registry.itemsByName[name].id, count))
}

async function checkWeather (server, states) {
  let seq = 0
  const transferTo = (state, dimension) => transfer(server, state, worlds[dimension], () =>
    command(server, `morecore dimension ${dimension} ${state.name}`))
  const phase = async (label, action, expected) => {
    const offsets = states.map(s => s.weather.length)
    await action()
    const fence = `morecore_weather_fence_${++seq}`
    command(server, 'say ' + fence)
    await until(() => states.every(s => s.messages.some(text => text.includes(fence))),
      `weather fence did not reach all clients: ${label}`, () => problem(server, states))
    for (const [i, state] of states.entries()) {
      assert.deepEqual(state.weather.slice(offsets[i]), expected(state), `${label}: ${state.version}`)
    }
  }
  for (const mover of states) {
    await phase('wet Overworld', () => command(server, 'weather rain 120'), () => wetSky(0))
    await phase('leave wet Overworld', () => transferTo(mover, 'nether'), state =>
      state === mover ? [['respawn', worlds.nether.id], ...clearSky] : [])
    await phase('Nether operator cannot change climate', async () => {
      const before = mover.messages.length
      mover.bot.chat('/weather clear')
      await until(() => mover.messages.slice(before).some(text => text.includes('only in the Overworld')),
        'Nether /weather did not reply with denial', () => problem(server, states))
      const ruleBefore = mover.messages.length
      mover.bot.chat('/gamerule doWeatherCycle false')
      await until(() => mover.messages.slice(ruleBefore).some(text => text.includes('only in the Overworld')),
        'Nether weather-cycle command did not reply with denial', () => problem(server, states))
    }, () => [])
    await phase('wet update stays in Overworld', () => command(server, 'weather thunder 120'), state =>
      state === mover ? [] : wetSky(1))
    await phase('Nether to End', () => transferTo(mover, 'end'), state =>
      state === mover ? [['respawn', worlds.end.id]] : [])
    await phase('restore current Overworld weather', () => transferTo(mover, 'overworld'), state =>
      state === mover ? [['respawn', worlds.overworld.id], ...wetSky(1)] : [])
    await phase('reset all in Overworld', () => command(server, 'weather clear'), () => clearSky)
    console.log(`PASS ${mover.version}: weather isolation for Nether and End; returns get current Overworld state.`)
  }
  async function rule (state, raw, expected) {
    const from = state.messages.length
    state.bot.chat('/gamerule ' + raw)
    await until(() => state.messages.slice(from).some(text => text.includes(expected)),
      'Weather-cycle rule did not reply: ' + raw, () => problem(server, states))
  }
  await rule(states[1], 'doWeatherCycle', 'Weather advancement: true')
  await phase('manual rain before pausing', () => command(server, 'weather rain 40t'), () => wetSky(0))
  await phase('suspend current weather without a packet', () =>
    rule(states[2], 'minecraft:advance_weather false', 'Weather advancement: false'), () => [])
  await phase('pause exceeds original expiry', () => sleep(2300), () => [])
  await phase('manual replacement works while paused', () => command(server, 'weather thunder 18t'), () => wetSky(1))
  await phase('replacement timer remains paused', () => sleep(1150), () => [])
  const offsets = states.map(s => s.weather.length)
  await rule(states[0], 'doWeatherCycle true', 'Weather advancement: true')
  await until(() => states.every((s, i) => s.weather.length >= offsets[i] + 3),
    'Resumed weather did not expire', () => problem(server, states))
  for (const [i, state] of states.entries()) assert.deepEqual(state.weather.slice(offsets[i]), clearSky)
  console.log('PASS 1.16.5/1.21.4/1.21.11: gamerule freezes/resumes the weather timer and preserves manual overrides.')

}

async function checkBorder (server, states) {
  let seq = 0
  const transferTo = (state, dimension) => transfer(server, state, worlds[dimension], () =>
    command(server, `morecore dimension ${dimension} ${state.name}`))
  const phase = async (label, action, expected) => {
    const offsets = states.map(s => s.border.length)
    await action()
    const fence = `morecore_border_fence_${++seq}`
    command(server, 'say ' + fence)
    await until(() => states.every(s => s.messages.some(text => text.includes(fence))),
      `border fence did not reach all clients: ${label}`, () => problem(server, states))
    for (const [i, state] of states.entries()) {
      assert.deepEqual(state.border.slice(offsets[i]), expected(state), `${label}: ${state.version}`)
    }
  }
  for (const [i, mover] of states.entries()) {
    const blocks = 20 + i
    const time = 30 + i
    await phase('change Overworld distance', () => command(server, `worldborder warning distance ${blocks}`),
      () => [['distance', blocks]])
    await phase('Nether receives default border', () => transferTo(mover, 'nether'), state =>
      state === mover ? [['init', 5, 15]] : [])
    await phase('Nether operator cannot change warning', async () => {
      const before = mover.messages.length
      mover.bot.chat('/worldborder warning distance 100')
      await until(() => mover.messages.slice(before).some(text => text.includes('only in the Overworld')),
        'Nether /worldborder warning did not reply with denial', () => problem(server, states))
    }, () => [])
    await phase('warning time stays in Overworld', () => command(server, `worldborder warning time ${time}`), state =>
      state === mover ? [] : [['time', time]])
    await phase('End also receives default border', () => transferTo(mover, 'end'), state =>
      state === mover ? [['init', 5, 15]] : [])
    await phase('return receives latest Overworld warnings', () => transferTo(mover, 'overworld'), state =>
      state === mover ? [['init', blocks, time]] : [])
    console.log(`PASS ${mover.version}: Overworld border warnings do not leak across dimensions; return restores current warning.`)
  }
}

async function checkExecuteDimension (server, states) {
  async function expectCondition (state, line, expected) {
    const received = []
    function onPacket (packet, meta) {
      if (['chat', 'system_chat'].includes(meta.name)) {
        const payload = JSON.stringify(packet)
        const match = payload.match(/commands\.execute\.conditional\.(pass|fail)\b/)
        if (match) received.push(match[1])
      }
    }
    state.bot._client.on('packet', onPacket)
    try {
      state.bot.chat(line)
      await until(() => received.length > 0, `${state.version}: no condition result for ${line}`,
        () => problem(server, states))
      assert.deepEqual(received, [expected], `${state.version}: ${line}`)
    } finally {
      state.bot._client.off('packet', onPacket)
    }
  }

  for (const mover of states) {
    for (const [dimension, world] of Object.entries(worlds)) {
      if (dimension !== 'overworld') {
        await transfer(server, mover, world, () => command(server, `morecore dimension ${dimension} ${mover.name}`))
      }
      const other = dimension === 'overworld' ? worlds.nether : worlds.overworld
      const exact = world.id.slice('minecraft:'.length)
      await expectCondition(mover, `/minecraft:execute if dimension ${world.id}`, 'pass')
      await expectCondition(mover, `/execute if dimension ${other.id}`, 'fail')
      await expectCondition(mover, `/execute unless dimension ${exact}`, 'fail')
      await expectCondition(mover, `/execute unless dimension ${other.id}`, 'pass')
    }
    await transfer(server, mover, worlds.overworld, () => command(server, `morecore dimension overworld ${mover.name}`))
    console.log(`PASS ${mover.version}: if/unless dimension follows the issuer through all three worlds.`)
  }
}

let server
async function run () {
  await writeFile(join(root, 'eula.txt'), 'eula=true\n')
  await writeFile(join(root, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n[world]\ndimension = "overworld"\nmultiworld = true\npersistent = false\n' +
    (weatherCheck ? 'experimental-weather = true\n' : ''))
  await writeFile(join(root, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(root, 'ops.json'), JSON.stringify(profiles.map(p => ({
    name: p.name, uuid: uuid(p.name), level: 3, bypassesPlayerLimit: false
  }))))
  server = launch()
  await until(() => server.port && server.ready, 'Multiworld fixture did not bind', () => problem(server))
  const states = profiles.map(p => enter(server, p))
  await until(() => states.every(s => s.login && s.loads && groundIs(s, worlds.overworld) &&
    states.every(o => o === s || visible(s, o))),
  'Three clients did not join the same Overworld region', () => problem(server, states))
  if (weatherCheck || borderCheck || dimensionCheck) {
    if (dimensionCheck) await checkExecuteDimension(server, states)
    if (weatherCheck) await checkWeather(server, states)
    if (borderCheck) await checkBorder(server, states)
    await stop(server, true)
    return
  }
  for (const state of states) {
    assert.deepEqual([...state.login.worldNames].sort(), Object.values(worlds).map(w => w.id).sort())
    await inject(state, 37, 'apple', 7)
    state.bot.setQuickBarSlot(1)
    await until(() => state.bot.heldItem?.name === 'apple', `${state.name}: initial held stack not applied`,
      () => problem(server, states))
  }

  // Distinct blocks at the same chunk and vertical coordinate in the two alternate worlds.
  const marker = new Vec3(2, 64, 0)
  for (const state of states) {
    const others = states.filter(o => o !== state)
    const unaffected = others.map(o => o.respawns.length)
    await transfer(server, state, worlds.nether, () =>
      command(server, `morecore dimension nether ${state.name}`))
    await until(() => others.every(o => !visible(o, state) && !visible(state, o)),
      `${state.name}: old-world player entity leaked into another dimension`, () => problem(server, states))
    assert.deepEqual(others.map(o => o.respawns.length), unaffected)
    assert.ok(others.every(o => groundIs(o, worlds.overworld)))
    const prior = state.bot.blockAt(marker)?.name
    if (state === states[0]) {
      assert.equal(prior, 'air')
      await inject(state, 36, 'glowstone', 1)
      state.bot.setQuickBarSlot(0)
      await state.bot.placeBlock(state.bot.blockAt(marker.offset(0, -1, 0)), new Vec3(0, 1, 0))
      state.bot.setQuickBarSlot(1)
    }
    await until(() => state.bot.blockAt(marker)?.name === 'glowstone',
      `${state.name}: shared Nether marker missing`, () => problem(server, states))
    await transfer(server, state, worlds.end, () => state.bot.chat("/morecore dimension end"))
    assert.equal(state.bot.blockAt(marker)?.name, 'air', 'Nether chunk leaked into End')
    await transfer(server, state, worlds.overworld, () =>
      command(server, `morecore dimension overworld ${state.name}`))
    await until(() => others.every(o => visible(o, state) && visible(state, o)),
      `${state.name}: entities not replayed on return`, () => problem(server, states))
    assert.equal(state.bot.quickBarSlot, 1)
    assert.equal(state.bot.heldItem?.name, 'apple', `${state.name}: item lost during transfer`)
    assert.equal(state.bot.heldItem?.count, 7)
    console.log(`PASS ${state.version}: all 3 Respawn paths, same session, independent chunks and entities, kept inventory.`)
  }

  const [a, b, c] = states
  await transfer(server, b, worlds.end, () => command(server, `morecore dimension end ${b.name}`))
  await transfer(server, a, worlds.end, () => command(server, `tp ${a.name} ${b.name}`))
  await until(() => visible(a, b) && visible(b, a) && !visible(c, a) && !visible(c, b),
    'Cross-world /tp did not follow the destination or isolate entities', () => problem(server, states))
  assert.equal(c.respawns.length, 3)
  console.log('PASS cross-dimension /tp follows its target without moving the third player.')
  await stop(server, true)
}

try {
  await run()
} catch (error) {
  if (server) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (server && !server.done) await stop(server, false)
  await rm(root, { recursive: true, force: true })
}
