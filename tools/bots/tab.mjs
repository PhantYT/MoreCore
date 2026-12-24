// Confirm real protocol round trips and permission gating for Tab completion.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createHash } from 'node:crypto'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const dir = await mkdtemp(join(tmpdir(), 'mc-local-tab-'))
const clients = []
const reconnectClients = []
let server, port, failure
const logs = []
let tx = 400
const volatile = process.env.MC_TAB_VOLATILE === '1'
const single = process.env.MC_TAB_SINGLE === '1'
const mode = single ? 'single' : 'regions'
const testStopSoundFeedback = process.env.MC_TAB_STOPSOUND_FEEDBACK === '1'
const testSoundFeedback = process.env.MC_TAB_SOUND_FEEDBACK === '1'
const testLocalTp = process.env.MC_TAB_LOCAL_TP === '1'
const stopSyntax = process.env.MC_TAB_STOP_SYNTAX === '1'
const difficulty = volatile ? 'peaceful' : 'hard'
const asLong = value => Array.isArray(value)
  ? Number(BigInt.asIntN(64, (BigInt(value[0]) << 32n) | BigInt(value[1] >>> 0)))
  : Number(value)
function timeEvents (state) {
  state.times = []
  state.client.on('update_time', packet => {
    const raw = asLong(packet.time)
    state.times.push({
      age: asLong(packet.age),
      daytime: Math.abs(raw),
      ticking: state.version === '1.16.5' ? raw >= 0 : packet.tickDayTime
    })
  })
}

async function expectCommand (state, line, pattern) {
  const match = new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      state.client.off('packet', onPacket)
      reject(new Error(`${state.version} ${state.username}: no reply for ${line}`))
    }, 3500)
    function onPacket (data, meta) {
      if (!['chat', 'system_chat'].includes(meta.name)) return
      const body = JSON.stringify(data)
      if (!pattern.test(body)) return
      clearTimeout(timer)
      state.client.off('packet', onPacket)
      resolve(body)
    }
    state.client.on('packet', onPacket)
  })
  state.client.chat(line)
  return match
}

function op (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return { name, uuid: `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`, level: 4 }
}

async function until (predicate, message) {
  const end = performance.now() + 15_000
  while (!predicate()) {
    if (failure) throw failure
    if (performance.now() > end) throw new Error(`${message}: ${logs.slice(-8).join(' | ')}`)
    await sleep(25)
  }
}

async function complete (state, text, start, length, matches) {
  const transactionId = tx++
  const signal = AbortSignal.timeout(3000)
  const reply = (async () => {
    while (true) {
      const [packet] = await once(state.client, 'tab_complete', { signal })
      if (packet.transactionId === transactionId) return packet
    }
  })()
  state.client.write('tab_complete', { transactionId, text })
  const p = await reply
  assert.deepEqual({ start: p.start, length: p.length, matches: p.matches.map(m => m.match) },
    { start, length, matches }, `${state.version} ${state.username}: ${text}`)
  assert.ok(p.matches.every(m => m.tooltip == null))
}

function borderEvents (state) {
  state.borderUpdates = []
  state.client.on('initialize_world_border', data => {
    state.diameter = data.newDiameter
    state.borderSnapshot = [data.warningBlocks, data.warningTime]
  })
  state.client.on('world_border', data => {
    if (data.action === 3) {
      state.diameter = data.new_radius
      state.borderSnapshot = [data.warning_blocks, data.warning_time]
    }
    if (data.action === 4) state.borderUpdates.push(['time', data.warning_time])
    if (data.action === 5) state.borderUpdates.push(['distance', data.warning_blocks])
  })
  state.client.on('world_border_warning_delay', data => state.borderUpdates.push(['time', data.warningTime]))
  state.client.on('world_border_warning_reach', data => state.borderUpdates.push(['distance', data.warningBlocks]))
}

try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), `online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\nlevel-seed=777\ndifficulty=${difficulty}\n`)
  await writeFile(join(dir, 'morecore.toml'), `[world]\npersistent = ${!volatile}\nflat-biome = "desert"\n[threading]\nmode = "${mode}"\ntick-threads = 2\n`)
  await writeFile(join(dir, 'ops.json'), JSON.stringify(versions.flatMap((_, i) => [op(`Admin${i}`), op(`KickSelf${i}`)])))
  await writeFile(join(dir, 'whitelist.json'), JSON.stringify([{ name: 'AllowedOffline', uuid: op('AllowedOffline').uuid }]))
  await writeFile(join(dir, 'banned-players.json'), JSON.stringify([
    { name: 'DeniedOffline', uuid: op('DeniedOffline').uuid, expires: 'forever', reason: 'private fixture reason' },
    { name: 'ExpiredOffline', uuid: op('ExpiredOffline').uuid, expires: '2000-01-01 00:00:00 +0000' }
  ]))
  await writeFile(join(dir, 'banned-ips.json'), JSON.stringify([{ ip: '198.51.100.20', expires: 'forever' }]))
  server = spawn(resolve(process.env.MC_TAB_BINARY ?? '../../target/debug/morecore'), [], {
    cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  server.once('error', e => { failure = e })
  server.once('exit', code => {
    failure = new Error(`Fixture exited: ${code}`)
    if (stopSyntax) console.log(`OBSERVED stop-syntax fixture exit: ${code}; ${logs.slice(-5).join(' | ')}`)
  })
  for (const stream of [server.stdout, server.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      logs.push(line)
      const match = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && match) port = Number(match[1])
    })
  }
  await until(() => port, 'Fixture did not bind')
  for (const [i, version] of versions.entries()) {
    const admin = openClient(port, version, `Admin${i}`)
    const guest = openClient(port, version, `Guest${i}`)
    if (version !== '1.16.5') guest.holdChunkAcks = true
    for (const c of [admin, guest]) {
      c.client.on('declare_commands', data => { c.tree = data })
      c.client.once('login', data => { c.entityId = data.entityId })
      c.client.on('position', data => { c.y = data.y })
      c.title = []
      c.client.on('packet', (data, meta) => {
        if (['title', 'set_title_text', 'set_title_subtitle', 'set_title_time', 'clear_titles'].includes(meta.name)) {
          c.title.push([meta.name, data])
        }
      })
      c.particles = []
      c.client.on('world_particles', data => { c.particles.push(data) })
      c.playsound = []
      c.client.on('packet', (data, meta) => {
        if (['sound_effect', 'named_sound_effect'].includes(meta.name) && JSON.stringify(data).includes('block.note_block.harp')) {
          c.playsound.push(data)
        }
      })
      c.stopsound = []
      c.client.on('stop_sound', data => { c.stopsound.push(data) })
      c.actionbars = []
      c.client.on('packet', (data, meta) => {
        if (meta.name !== 'action_bar' && !(meta.name === 'title' && data.action === 2)) return
        c.actionbars.push(JSON.stringify(data))
      })
      c.tellraw = []
      c.client.on('packet', (data, meta) => {
        if (!['chat', 'system_chat'].includes(meta.name)) return
        const packet = JSON.stringify(data)
        if (packet.includes('tellraw-probe-')) c.tellraw.push(packet)
      })
      timeEvents(c)
      c.difficultyEvents = []
      c.client.on('difficulty', data => { c.difficulty = data.difficulty; c.difficultyEvents.push(data) })
      borderEvents(c)
    }
    clients.push(admin, guest)
  }
  await until(() => clients.every(c => c.tree && c.centerChunkReady && Number.isFinite(c.diameter)), 'Clients did not receive tree, border and spawn chunks')
  await until(() => clients.every(c => c.difficulty === difficulty), 'Clients did not receive configured difficulty')
  const holding = clients.filter(c => c.holdChunkAcks)
  await until(() => holding.every(c => c.heldChunkAcks === 1), 'Modern guests did not hold exactly one chunk batch')
  const congested = await expectCommand(clients[0], '/morecore stats queues', /MoreCore queues/)
  const depth = congested.match(/chunk views pending: (\d+), batches awaiting acknowledgement: (\d+)/)
  assert.ok(depth && +depth[1] >= 2 && +depth[2] >= 2, congested)
  for (const client of holding) {
    client.holdChunkAcks = false
    client.client.write('chunk_batch_received', { chunksPerTick: 8 })
  }
  if (stopSyntax) {
    for (const [i, version] of versions.entries()) {
      const [admin, guest] = clients.slice(i * 2, i * 2 + 2)
      await expectCommand(guest, '/stop', /command.unknown.command/)
      await expectCommand(admin, '/list', /commands.list.players/)
      console.log(`CONTROL ${version}: stop-syntax mode=operator; unauthorized exact stop refused and fixture alive.`)
      await expectCommand(admin, '/minecraft:stop now', /Usage: \/stop/)
      await expectCommand(admin, '/list', /commands.list.players/)
      assert.ok(clients.every(client => !client.ended))
      console.log(`PASS ${version}: stop-syntax mode=operator; malformed namespaced stop is refused without shutdown.`)
    }
    const before = logs.length
    server.stdin.write('stop now\n')
    await until(() => logs.slice(before).some(line => line.includes('Usage: /stop')), 'Malformed console stop was not rejected')
    await expectCommand(clients[0], '/list', /commands.list.players/)
    console.log('PASS stop-syntax mode=console; malformed stop is refused without shutdown.')
  }
  server.stdin.write('random value -37..-37\n')
  await until(() => logs.some(line => line.includes('Random value: -37')), 'Console did not receive random value')
  server.stdin.write(`xp query ${clients[0].username} levels\n`)
  await until(() => logs.some(line => line.includes(`commands.experience.query.levels ${clients[0].username} 0`)), 'Console did not query exact player experience')
  server.stdin.write('difficulty\n')
  await until(() => logs.some(line => line.includes(`commands.difficulty.query options.difficulty.${difficulty}`)), 'Console did not report active difficulty')
  server.stdin.write('worldborder get\n')
  await until(() => logs.some(line => line.includes(`commands.worldborder.get ${clients[0].diameter}`)), 'Console did not report the active border diameter')
  server.stdin.write('seed\n')
  await until(() => logs.some(line => line.includes(volatile ? 'World seed is not available.' : 'commands.seed.success 0')), 'Console did not report the Overworld seed state')
  server.stdin.write('time set 60000\ntime query day\n')
  await until(() => logs.some(line => line.includes('commands.time.query 2')), 'Console did not query the configured world day')
  for (const [i, version] of versions.entries()) {
    const [admin, guest] = clients.slice(i * 2, i * 2 + 2)
    assert.match(JSON.stringify(admin.tree), /minecraft:ask_server/, `${version}: missing server suggestion flag`)
    assert.match(JSON.stringify(admin.tree), /minecraft:block_predicate/, `${version}: missing native block predicate parser`)
    const fillFilter = '/fill 0 64 0 1 64 0 stone replace '
    await complete(admin, fillFilter + 'g', fillFilter.length, 1, ['glass', 'granite'])
    await complete(guest, fillFilter + 'g', fillFilter.length, 1, [])
    const clonePrefix = '/clone 0 64 0 1 64 0 5 64 5 '
    await complete(admin, clonePrefix + 'm', clonePrefix.length, 1, ['masked'])
    await complete(guest, clonePrefix + 'm', clonePrefix.length, 1, [])
    const filteredClone = clonePrefix + 'filtered '
    await complete(admin, filteredClone + 'g', filteredClone.length, 1, ['glass', 'granite'])
    const dataTarget = `/data get entity ${guest.username} `
    await complete(admin, dataTarget + 'P', dataTarget.length, 1, ['playerGameType', 'Pos'])
    await complete(guest, dataTarget + 'P', dataTarget.length, 1, [])
    await expectCommand(guest, dataTarget + 'Health', /command.unknown.command/)
    const blockData = '/data get block ~ ~ ~ '
    await complete(admin, blockData + 'x', blockData.length, 1, ['x'])
    await complete(guest, blockData + 'x', blockData.length, 1, [])
    await expectCommand(guest, blockData + 'x', /command.unknown.command/)
    await expectCommand(admin, '/data get entity @a Health', /Expected one online player or @s/)
    await expectCommand(admin, dataTarget + 'Inventory', /Unsupported player data path/)
    await expectCommand(admin, `/data merge entity ${guest.username} {"Health":1.0f}`, /Only .*data get entity/)
    const seenByOther = []
    function guardDataReply (packet, meta) {
      if (['chat', 'system_chat'].includes(meta.name) && /commands\.data\.entity\.(query|get)/.test(JSON.stringify(packet))) {
        seenByOther.push(packet)
      }
    }
    guest.client.on('packet', guardDataReply)
    const vitalsReply = await expectCommand(admin, `/minecraft:data get entity ${guest.username} Health`, /commands.data.entity.query/)
    assert(vitalsReply.includes(guest.username) && vitalsReply.includes('20.0f'))
    const foodReply = await expectCommand(admin, '/data get entity @s foodSaturationLevel', /commands.data.entity.query/)
    assert(foodReply.includes(admin.username) && foodReply.includes('5.0f'))
    await complete(admin, dataTarget + 'foodE', dataTarget.length, 5, ['foodExhaustionLevel'])
    await complete(guest, dataTarget + 'foodE', dataTarget.length, 5, [])
    await expectCommand(guest, '/data get entity @s foodExhaustionLevel', /command.unknown.command/)
    await expectCommand(admin, dataTarget + 'foodExhaustionLevel[0]', /Unsupported player data path/)
    const exhaustion = await expectCommand(admin, '/data get entity @s foodExhaustionLevel', /commands.data.entity.query/)
    assert(exhaustion.includes(admin.username) && exhaustion.includes('0.0f'), exhaustion)
    await complete(admin, dataTarget + 'Ai', dataTarget.length, 2, ['Air'])
    await complete(guest, dataTarget + 'Ai', dataTarget.length, 2, [])
    await expectCommand(guest, '/data get entity @s Air', /command.unknown.command/)
    await expectCommand(admin, '/data get entity @s Air[0]', /Unsupported player data path/)
    const air = await expectCommand(admin, '/data get entity @s Air', /commands.data.entity.query/)
    assert(air.includes(admin.username) && air.includes('300s'), air)
    await complete(admin, dataTarget + 'playerG', dataTarget.length, 7, ['playerGameType'])
    await complete(guest, dataTarget + 'playerG', dataTarget.length, 7, [])
    await expectCommand(guest, dataTarget + 'playerGameType', /command.unknown.command/)
    await expectCommand(admin, dataTarget + 'playerGameType[0]', /Unsupported player data path/)
    await expectCommand(admin, dataTarget + 'previousPlayerGameType', /Unsupported player data path/)
    for (const [mode, id] of [['creative', 1], ['adventure', 2], ['spectator', 3], ['survival', 0]]) {
      await expectCommand(admin, `/gamemode ${mode} ${guest.username}`, /commands.gamemode.success.other/)
      const modeQuery = await expectCommand(admin, dataTarget + 'playerGameType', /commands.data.entity.query/)
      assert.ok(modeQuery.includes(guest.username) &&
        modeQuery.replaceAll('\\', '').includes(JSON.stringify(String(id))), modeQuery)
      if (mode === 'spectator') {
        const modeScaled = await expectCommand(admin, dataTarget + 'playerGameType -0.5', /commands.data.entity.get/)
        const plain = modeScaled.replaceAll('\\', '')
        assert.ok(plain.includes('"playerGameType"') && plain.includes('"-0.50"') && plain.includes('"-2"'), modeScaled)
      }
    }
    assert.match(JSON.stringify(admin.tree), /brigadier:double/, `${version}: missing native scale parser`)
    const scaledReply = await expectCommand(admin, dataTarget + 'Health -0.02', /commands.data.entity.get/)
    for (const part of [guest.username, 'Health', '-0.02', '-1']) assert.ok(scaledReply.includes(part), scaledReply)
    const scaledIndex = await expectCommand(admin, '/data get entity @s Rotation[-1] 0', /commands.data.entity.get/)
    assert.ok(scaledIndex.includes('Rotation[-1]') && scaledIndex.includes('0.00'), scaledIndex)
    await expectCommand(admin, dataTarget + 'Pos 2', /requires a numeric player data path/)
    await expectCommand(admin, dataTarget + 'Health NaN', /Expected finite decimal scale/)
    await expectCommand(admin, dataTarget + 'Health 2147483647', /signed 32-bit result/)
    await expectCommand(guest, dataTarget + 'Health 2', /command.unknown.command/)
    assert.deepEqual(seenByOther, [], 'Data query was broadcast to the player being inspected')
    guest.client.off('packet', guardDataReply)
    await complete(guest, '/help s', 6, 1, [])
    await complete(guest, '/ver', 1, 3, ['version'])
    await complete(admin, '/morecore ver', 10, 3, ['version'])
    await complete(guest, '/morecore ver', 10, 3, [])
    const versionReply = /MoreCore [0-9]+\.[0-9]+\.[0-9]+.*Minecraft Java: 1\.16\.5, 1\.21\.4, 1\.21\.11/
    for (const [client, line] of [[guest, '/version'], [admin, '/morecore version']]) {
      await expectCommand(client, line, versionReply)
    }
    await expectCommand(guest, '/morecore version', /command.unknown.command/)
    assert.match(JSON.stringify(admin.tree), /"plugins"/)
    assert.match(JSON.stringify(admin.tree), /"pl"/)
    assert.doesNotMatch(JSON.stringify(admin.tree), /"minecraft:(plugins|pl)"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"(plugins|pl)"/)
    await complete(admin, '/plu', 1, 3, ['plugins'])
    await complete(guest, '/plu', 1, 3, [])
    await complete(admin, '/help plu', 6, 3, ['plugins'])
    await complete(guest, '/help plu', 6, 3, [])
    const pluginStatus = /Loaded plugins \(0\)\. The Java\/Paper plugin bridge is not implemented/
    for (const name of ['plugins', 'pl']) {
      await expectCommand(admin, '/' + name, pluginStatus)
      await expectCommand(guest, '/' + name, /command.unknown.command/)
      await expectCommand(admin, '/minecraft:' + name, /command.unknown.command/)
    }
    await expectCommand(admin, '/plugins extra', /Usage:.*plugins/)
    await expectCommand(admin, '/help minecraft:plugins', /commands.help.failed/)

    assert.match(JSON.stringify(admin.tree), /"random"/)
    assert.match(JSON.stringify(admin.tree), /"minecraft:random"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"(?:minecraft:)?random"/)
    await complete(admin, '/random va', 8, 2, ['value'])
    await complete(admin, '/random ro', 8, 2, ['roll'])
    await complete(guest, '/random va', 8, 2, [])
    const leaked = []
    function onRandomGuestPacket (data, meta) {
      if (['chat', 'system_chat'].includes(meta.name) && JSON.stringify(data).includes('Random value:')) leaked.push(data)
    }
    guest.client.on('packet', onRandomGuestPacket)
    await expectCommand(guest, '/random value -2..2', /command.unknown.command/)
    await expectCommand(admin, '/minecraft:random value -2147483648..-2147483648', /Random value: -2147483648/)
    await expectCommand(admin, '/random value 2147483647..2147483647', /Random value: 2147483647/)
    for (let n = 0; n < 3; n++) {
      const result = await expectCommand(admin, '/random value -3..2', /Random value: -?\d+/)
      assert.match(result, /Random value: (?:-3|-2|-1|0|1|2)\b/)
    }
    await expectCommand(admin, '/random value -2147483648..2147483647', /Random value: -?\d+/)
    for (const bad of ['1', '3..2', '1..2147483648', '1...', '..1', '1..2..3']) {
      await expectCommand(admin, '/random value ' + bad, /ordered signed 32-bit range/)
    }
    await expectCommand(admin, '/random value 1..6 extra', /Usage:.*random value/)
    assert.equal(leaked.length, 0, 'Private random result leaked to guest')
    guest.client.off('packet', onRandomGuestPacket)
    const observedRolls = []
    const rollText = new RegExp(`${admin.username} rolled (1|2) \\(from 1 to 2\\)`)
    function onRoll (data, meta) {
      if (!['chat', 'system_chat'].includes(meta.name)) return
      const match = JSON.stringify(data).match(rollText)
      if (match) observedRolls.push(match[1])
    }
    guest.client.on('packet', onRoll)
    await expectCommand(guest, '/random roll 1..2', /command.unknown.command/)
    await expectCommand(admin, '/random roll 1..1', /Expected an ordered roll range/)
    await expectCommand(admin, '/random roll 0..2147483647', /Expected an ordered roll range/)
    await expectCommand(admin, '/random roll 1..2 sequence', /Usage:.*random value/)
    assert.equal(observedRolls.length, 0, 'Denied roll reached the observer')
    const roll = await expectCommand(admin, '/minecraft:random roll 1..2', rollText)
    await until(() => observedRolls.length > 0, 'Public roll did not reach guest')
    assert.deepEqual(observedRolls, [roll.match(rollText)[1]], 'Recipients saw different rolls')
    guest.client.off('packet', onRoll)


    await complete(admin, '/morecore re', 10, 2, ['regions'])
    await complete(guest, '/morecore re', 10, 2, [])
    await expectCommand(admin, '/morecore regions', /MoreCore regions: [1-9][0-9]*; tick workers: [1-9][0-9]*.*Overworld: [1-9][0-9]*, slowest region [0-9.]+ ms/)
    await expectCommand(guest, '/morecore regions', /command.unknown.command/)
    await complete(admin, '/morecore th', 10, 2, ['threads'])
    await complete(guest, '/morecore th', 10, 2, [])
    const threads = await expectCommand(admin, '/morecore threads', /MoreCore threads/)
    const tickWorkers = single ? '1 (main, normalized budget 1)' : '2 (pool, normalized budget 2)'
    const ioWorkers = Number(!volatile)
    assert.ok(threads.includes(`mode ${mode}; tick workers: ${tickWorkers}; lighting workers: 2; chunk I/O: ${ioWorkers}; level I/O: ${ioWorkers}; player I/O: ${ioWorkers}`), threads)
    await expectCommand(guest, '/morecore threads', /command.unknown.command/)
    await complete(admin, '/morecore sta', 10, 3, ['stats'])
    await complete(guest, '/morecore sta', 10, 3, [])
    const stats = await expectCommand(admin, '/morecore stats', /MoreCore stats/)
    const samples = stats.match(/MoreCore stats: (\d+) sampled ticks, (\d+) at or above 50 ms/)
    assert.ok(samples && +samples[1] > 0 && +samples[1] <= 1200 && +samples[2] <= +samples[1], stats)
    assert.match(stats, /MSPT avg [0-9.]+, max [0-9.]+, p50 [0-9.]+, p95 [0-9.]+, p99 [0-9.]+/)
    assert.match(stats, /[1-9][0-9]* loaded chunks/)
    // Each earlier version leaves one reconnected TagSession on this fixture.
    const expectedProtocols = versions.map((v, j) => `${v}=${j < i ? 3 : 2}`).join(', ')
    assert.ok(stats.includes('online by protocol: ' + expectedProtocols), stats)
    await expectCommand(guest, '/morecore stats', /command.unknown.command/)
    await complete(admin, '/morecore stats q', 16, 1, ['queues'])
    await complete(guest, '/morecore stats q', 16, 1, [])
    const queues = await expectCommand(admin, '/morecore stats queues', /MoreCore queues/)
    assert.match(queues, /MoreCore queues: [6-8] players; chunk views pending: [0-9]+, batches awaiting acknowledgement: [0-9]+; lighting queued: [0-9]+, in flight: [0-9]+; ingress events: [0-9]+, player inbox packets: [0-9]+; outbound bytes: [0-9]+/)
    assert.ok(queues.includes(`MoreCore queues: ${6 + i} players;`), queues)
    const diskDepth = queues.match(/chunk I\/O admitted: (\d+)\/(\d+)/)
    assert.ok(diskDepth && +diskDepth[2] === 96 * ioWorkers && +diskDepth[1] <= +diskDepth[2], queues)
    await expectCommand(guest, '/morecore stats queues', /command.unknown.command/)
    console.log(`PASS ${version}: operator queue diagnostics report bounded admitted chunk I/O without changing access.`)
    await complete(guest, '/list uu', 6, 2, ['uuids'])
    const guestUuid = op(guest.username).uuid
    const listReply = await expectCommand(guest, '/list', /commands.list.players/)
    assert.ok(listReply.includes(guest.username) && !listReply.includes(guestUuid))
    const listUuidsReply = await expectCommand(guest, '/minecraft:list uuids', /commands.list.players/)
    assert.ok(listUuidsReply.includes(guest.username + ' (' + guestUuid + ')'), listUuidsReply)
    const rejectedList = await expectCommand(guest, '/list uuids extra', /commands.list|command.unknown|Usage:|\/list/)
    assert.doesNotMatch(rejectedList, /commands.list.players/)
    await complete(admin, '/execute ', 9, 0, ['if', 'unless'])
    await complete(admin, '/execute unless b', 16, 1, ['biome', 'block', 'blocks'])
    await complete(guest, '/execute ', 9, 0, [])
    await expectCommand(guest, '/execute if block ~ 100 ~ air', /command.unknown.command/)
    await expectCommand(admin, '/execute if block ~ 100 ~ minecraft:air', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/minecraft:execute unless block ~ 100 ~ stone', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if block ~ 100 ~ stone', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless block ~ 100 ~ air', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless block 123456 100 123456 air', /requires loaded terrain/)
    await expectCommand(admin, '/execute if block ~ 100 ~ minecraft:not_a_block', /Expected a known block id/)
    // Server canonical tags are the same regardless of the native client protocol.
    await expectCommand(admin, '/execute if block ~ 3 ~ #minecraft:dirt', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if block ~ 3 ~ #dirt', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if block ~ 3 ~ #minecraft:logs', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless block ~ 3 ~ #minecraft:logs', /commands.execute.conditional.pass/)
    await expectCommand(guest, '/execute if block ~ 3 ~ #dirt', /command.unknown.command/)
    await expectCommand(admin, '/execute unless block 123456 3 123456 #dirt', /requires loaded terrain/)
    await expectCommand(admin, '/execute if block ~ 3 ~ #dirt[]', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if block ~ 3 ~ #dirt[snowy=false]', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if block ~ 3 ~ #dirt[snowy=true]', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute if block ~ 3 ~ #dirt[axis=x]', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless block ~ 3 ~ #dirt[snowy=not_a_boolean]', /commands.execute.conditional.pass/)
    for (const tag of ['#minecraft:missing_morecore_tag', '#dirt[snowy=]', '#dirt[snowy=false,snowy=true]', '#dirt{}']) {
      await expectCommand(admin, '/execute unless block ~ 3 ~ ' + tag, /Expected a known block id/)
    }
    // The loaded flat terrain is grass_block with snowy=false on all three protocols.
    const snowy = '/execute if block ~ 3 ~ minecraft:grass_block'
    await expectCommand(admin, snowy + '[snowy=false]', /commands.execute.conditional.pass/)
    await expectCommand(admin, snowy + '[snowy=true]', /commands.execute.conditional.fail/)
    await expectCommand(admin, snowy.replace(' if ', ' unless ') + '[snowy=true]', /commands.execute.conditional.pass/)
    await expectCommand(guest, snowy + '[snowy=false]', /command.unknown.command/)
    for (const suffix of ['[snowy=maybe]', '[snowy=false,snowy=true]', '[snowy=false,]', '[snowy=false]{}']) {
      await expectCommand(admin, snowy + suffix, /Expected a known block id/)
    }
    await expectCommand(admin, '/execute unless block 123456 3 123456 grass_block[snowy=false]', /requires loaded terrain/)
    await expectCommand(admin, '/execute if block ~ 100 ~ air run list', /Expected if\/unless block/)
    await complete(admin, '/execute unless ', 16, 0, ['biome', 'block', 'blocks', 'data', 'dimension', 'entity', 'items', 'loaded', 'score'])
    const blocksPrefix = '/execute if blocks ~ 100 ~ ~ 100 ~ ~ 100 ~ '
    await complete(admin, blocksPrefix, blocksPrefix.length, 0, ['all', 'masked'])
    await complete(guest, blocksPrefix, blocksPrefix.length, 0, [])
    await expectCommand(guest, blocksPrefix + 'all', /command.unknown.command/)
    await expectCommand(admin, blocksPrefix + 'all', /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/execute unless blocks ~ 100 ~ ~ 100 ~ ~ 100 ~ all', /commands.execute.conditional.fail_count/)
    await expectCommand(admin, '/execute if blocks ~ 100 ~ ~ 100 ~ ~ 1 ~ all', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute if blocks ~ 100 ~ ~ 100 ~ ~ 1 ~ masked', /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/execute unless blocks ~ 100 ~ ~ 100 ~ ~ 0 ~ all', /outside the supported plain palette/)
    await expectCommand(admin, '/execute unless blocks ~ 100 ~ ~ 100 ~ 123456 100 123456 all', /requires loaded terrain/)
    await expectCommand(admin, '/execute if blocks ~ 100 ~ ~64 100 ~ ~ 100 ~ all', /limited to 64 cells/)
    await expectCommand(admin, '/execute if blocks ~ 100 ~1 ~ 100 ~ 29999999 100 29999999 all', /outside the world border/)
    await expectCommand(admin, blocksPrefix + 'all run list', /Expected if\/unless blocks/)
    const biomePrefix = '/execute if biome ~ 100 ~ '
    await complete(admin, biomePrefix + 'dese', biomePrefix.length, 4, ['desert'])
    await complete(guest, biomePrefix + 'dese', biomePrefix.length, 4, [])
    await expectCommand(guest, biomePrefix + 'desert', /command.unknown.command/)
    await expectCommand(admin, '/minecraft:execute if biome ~ 100 ~ minecraft:desert', /commands.execute.conditional.pass/)
    await expectCommand(admin, biomePrefix + 'plains', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless biome ~ 100 ~ plains', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute unless biome ~ 100 ~ desert', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless biome 123456 100 123456 desert', /requires loaded terrain/)
    await expectCommand(admin, '/execute unless biome ~ 2000 ~ desert', /requires loaded terrain/)
    await expectCommand(admin, '/execute unless biome 30000000 100 0 desert', /outside the world or invalid/)
    await expectCommand(admin, biomePrefix + '#minecraft:is_overworld', /Expected a known biome id/)
    await expectCommand(admin, biomePrefix + 'desert run list', /Expected if\/unless biome/)
    const dimensionPrefix = '/execute if dimension '
    await complete(admin, dimensionPrefix + 'minecraft:the_', dimensionPrefix.length, 14,
      ['minecraft:the_end', 'minecraft:the_nether'])
    await complete(guest, dimensionPrefix + 'minecraft:the_', dimensionPrefix.length, 14, [])
    await expectCommand(guest, dimensionPrefix + 'overworld', /command.unknown.command/)
    await expectCommand(admin, dimensionPrefix + 'foreign:overworld', /Expected if\/unless dimension/)
    await expectCommand(admin, dimensionPrefix + 'overworld run list', /Expected if\/unless dimension/)
    await expectCommand(admin, '/team add OwnTeam', /Team updated/)
    await expectCommand(guest, '/team join OwnTeam', /command.unknown.command/)
    await expectCommand(admin, '/team join OwnTeam @a', /not a selector/)
    await expectCommand(admin, '/team list OwnTeam', /has no members/)
    await expectCommand(admin, '/team join OwnTeam', /Team updated/)
    const ownTeam = await expectCommand(admin, '/team list OwnTeam', /members/)
    assert(ownTeam.includes(admin.username) && !ownTeam.includes(guest.username), ownTeam)
    await expectCommand(admin, '/team leave @s', /Team updated/)
    await expectCommand(admin, '/team join OwnTeam @s', /Team updated/)
    await expectCommand(admin, '/team leave', /Team updated/)
    await expectCommand(admin, '/team list OwnTeam', /has no members/)
    await expectCommand(admin, '/team remove OwnTeam', /Team updated/)
    const nametagPrefix = '/team modify Fixture nametagVisibility '
    await complete(admin, nametagPrefix + 'hide', nametagPrefix.length, 4,
      ['hideForOtherTeams', 'hideForOwnTeam'])
    await complete(guest, nametagPrefix + 'hide', nametagPrefix.length, 4, [])
    const invisiblePrefix = '/team modify Fixture seeFriendlyInvisibles '
    await complete(admin, invisiblePrefix + 't', invisiblePrefix.length, 1, ['true'])
    await complete(guest, invisiblePrefix + 't', invisiblePrefix.length, 1, [])
    const numberFormat = '/scoreboard objectives modify Fixture numberformat '
    await complete(admin, numberFormat + 'b', numberFormat.length, 1, ['blank'])
    await complete(guest, numberFormat + 'b', numberFormat.length, 1, [])
    await complete(admin, numberFormat + 'f', numberFormat.length, 1, ['fixed'])
    const selfScore = 'selfScoreQuery'
    await expectCommand(admin, `/scoreboard objectives add ${selfScore} dummy`, /not displayed/)
    await expectCommand(admin, `/scoreboard players set ${admin.username} ${selfScore} 17`, /Scoreboard updated/)
    await expectCommand(admin, `/scoreboard players set ${guest.username} ${selfScore} 99`, /Scoreboard updated/)
    for (const action of ['get', 'list']) {
      const prefix = '/scoreboard players ' + action + ' '
      await complete(admin, prefix + '@', prefix.length, 1, ['@s'])
      await complete(guest, prefix + '@', prefix.length, 1, [])
    }
    await expectCommand(admin, `/scoreboard players get @s ${selfScore}`, /Scoreboard score: 17/)
    await expectCommand(admin, '/scoreboard players list @s', new RegExp(selfScore + '=17'))
    await expectCommand(admin, `/scoreboard players get @a ${selfScore}`, /not a selector/)
    await expectCommand(admin, `/scoreboard players set @s ${selfScore} 55`, /not a selector/)
    await expectCommand(admin, `/scoreboard players get @s ${selfScore}`, /Scoreboard score: 17/)
    await expectCommand(guest, `/scoreboard players get @s ${selfScore}`, /command.unknown.command/)
    await expectCommand(admin, `/scoreboard objectives remove ${selfScore}`, /Scoreboard updated/)
    const trigger = 'hintTrigger'
    await complete(guest, '/trigger hin', 9, 3, [])
    await expectCommand(admin, `/scoreboard objectives add ${trigger} trigger`, /not displayed/)
    await expectCommand(admin, `/scoreboard players enable ${guest.username} ${trigger}`, /Scoreboard updated/)
    await complete(guest, '/trigger hin', 9, 3, [trigger])
    await complete(admin, '/trigger hin', 9, 3, [])
    const triggerMode = '/trigger ' + trigger + ' '
    await complete(guest, triggerMode + 's', triggerMode.length, 1, ['set'])
    await expectCommand(guest, `/trigger ${trigger}`, /commands.trigger.simple.success/)
    await complete(guest, '/trigger hin', 9, 3, [])
    await expectCommand(admin, `/scoreboard objectives remove ${trigger}`, /Scoreboard updated/)
    const rowFormat = '/scoreboard players numberformat Holder Fixture '
    await complete(admin, rowFormat + 'b', rowFormat.length, 1, ['blank'])
    await complete(guest, rowFormat + 'b', rowFormat.length, 1, [])
    await complete(admin, rowFormat + 'f', rowFormat.length, 1, ['fixed'])
    await complete(admin, numberFormat + 's', numberFormat.length, 1, ['styled'])
    await complete(admin, rowFormat + 's', rowFormat.length, 1, ['styled'])
    await complete(guest, rowFormat + 's', rowFormat.length, 1, [])
    const rowDisplay = '/scoreboard players display '
    await complete(admin, rowDisplay + 'n', rowDisplay.length, 1, ['name'])
    await complete(guest, rowDisplay + 'n', rowDisplay.length, 1, [])
    const colorSlot = '/scoreboard objectives setdisplay sidebar.team.dark_'
    const colorSlotStart = '/scoreboard objectives setdisplay '.length
    await complete(admin, colorSlot, colorSlotStart, colorSlot.length - colorSlotStart,
      ['sidebar.team.dark_aqua', 'sidebar.team.dark_blue', 'sidebar.team.dark_gray',
        'sidebar.team.dark_green', 'sidebar.team.dark_purple', 'sidebar.team.dark_red'])
    await complete(guest, colorSlot, colorSlotStart, colorSlot.length - colorSlotStart, [])
    const dataBranch = '/execute if '
    await complete(admin, dataBranch + 'da', dataBranch.length, 2, ['data'])
    await complete(guest, dataBranch + 'da', dataBranch.length, 2, [])
    const dataMode = dataBranch + 'data '
    await complete(admin, dataMode, dataMode.length, 0, ['block', 'entity'])
    const entityData = 'data entity ' + guest.username + ' '
    const dataPath = dataBranch + entityData
    await complete(admin, dataPath + 'Ta', dataPath.length, 2, ['Tags', 'Tags[]'])
    await expectCommand(guest, dataPath + 'Health', /command.unknown.command/)
    const positionMatches = await expectCommand(admin, dataPath + 'Pos[]', /commands.execute.conditional.pass_count/)
    assert.ok(positionMatches.replaceAll('\\', '').includes('"3"'), positionMatches)
    const rotationMatches = await expectCommand(admin, '/minecraft:execute if data entity @s Rotation[]',
      /commands.execute.conditional.pass_count/)
    assert.ok(rotationMatches.replaceAll('\\', '').includes('"2"'), rotationMatches)
    await expectCommand(admin, dataPath + 'Pos[3]', /commands.execute.conditional.fail\b/)
    await expectCommand(admin, '/execute unless ' + entityData + 'Pos[3]', /commands.execute.conditional.pass\b/)
    await expectCommand(admin, '/execute unless ' + entityData + 'Rotation[-1]', /commands.execute.conditional.fail_count/)
    await expectCommand(admin, '/execute unless ' + entityData + 'Inventory[]', /Unsupported player data condition path/)
    await expectCommand(admin, '/execute unless data entity NobodyHere Health', /Expected one online player/)
    await expectCommand(admin, '/execute if data entity @a Health', /Expected one online player/)
    await expectCommand(admin, dataPath + 'Health run list', /Expected if\/unless data/)
    await expectCommand(admin, '/execute unless ' + entityData + 'Tags', /commands.execute.conditional.pass\b/)
    await expectCommand(admin, '/tag ' + guest.username + ' add query_probeA', /Tag added/)
    await expectCommand(admin, '/tag ' + guest.username + ' add query_probeB', /Tag added/)
    const tagMatches = await expectCommand(admin, dataPath + 'Tags[]', /commands.execute.conditional.pass_count/)
    assert.ok(tagMatches.replaceAll('\\', '').includes('"2"'), tagMatches)
    await expectCommand(admin, dataPath + 'Tags[-1]', /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/tag ' + guest.username + ' remove query_probeA', /Tag removed/)
    await expectCommand(admin, '/tag ' + guest.username + ' remove query_probeB', /Tag removed/)
    const itemsModes = '/execute if items '
    await complete(admin, itemsModes, itemsModes.length, 0, ['block', 'entity'])
    const chestSlotPrefix = itemsModes + 'block ~ ~ ~ '
    await complete(admin, chestSlotPrefix + 'container.26', chestSlotPrefix.length, 12, ['container.26'])
    await complete(guest, chestSlotPrefix + 'container.26', chestSlotPrefix.length, 12, [])
    await expectCommand(guest, chestSlotPrefix + 'container.0 stone', /command.unknown.command/)
    const itemsPrefix = '/execute if items entity '
    const itemsEquipment = itemsPrefix + '@s weapon.'
    await complete(admin, itemsEquipment, itemsPrefix.length + 3, 7, ['weapon.mainhand', 'weapon.offhand'])
    await complete(guest, itemsEquipment, itemsPrefix.length + 3, 7, [])
    await expectCommand(guest, itemsPrefix + '@s weapon.mainhand stone', /command.unknown.command/)
    await expectCommand(admin, '/minecraft:execute if items entity @s weapon.offhand minecraft:stone', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless items entity @s armor.chest stone', /commands.execute.conditional.pass/)
    await expectCommand(admin, itemsPrefix + '@a weapon.mainhand stone', /Expected an exact player name/)
    await expectCommand(admin, itemsPrefix + '@s weapon.* stone', /Expected one exact/)
    await expectCommand(admin, itemsPrefix + '@s weapon.mainhand stone[foo]', /Expected a known item id/)
    await expectCommand(admin, itemsPrefix + 'Absent weapon.mainhand stone', /argument.entity.notfound.player/)
    await expectCommand(admin, '/give @s stone 7', /commands.give.success.single/)
    await expectCommand(admin, '/minecraft:execute if items entity @s weapon.mainhand minecraft:stone', /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/execute unless items entity @s weapon.mainhand stone', /commands.execute.conditional.fail_count/)
    await expectCommand(admin, '/clear @s stone 7', /commands.clear.success.single/)
    await expectCommand(admin, '/execute unless items entity @s weapon.mainhand stone', /commands.execute.conditional.pass/)
    await expectCommand(guest, '/clear @s stone', /command.unknown.command/)
    await expectCommand(admin, '/give @s stone 64', /commands.give.success.single/)
    await expectCommand(admin, '/give @s stone 7', /commands.give.success.single/)
    await expectCommand(admin, '/give @s stick 3', /commands.give.success.single/)
    const plainCount = await expectCommand(admin, '/clear @s stone 0', /commands.clear.test.single/)
    assert.ok(plainCount.includes('71'), plainCount)
    const cleared = await expectCommand(admin, '/clear @s stone', /commands.clear.success.single/)
    assert.ok(cleared.includes('71'), cleared)
    const emptyCount = await expectCommand(admin, '/clear @s stone 0', /commands.clear.test.single/)
    assert.ok(emptyCount.replaceAll('\\', '').includes('"0"'), emptyCount)
    await expectCommand(admin, '/clear @s stone', /Not enough matching items/)
    const untouchedCount = await expectCommand(admin, '/clear @s stick 0', /commands.clear.test.single/)
    assert.ok(untouchedCount.replaceAll('\\', '').includes('"3"'), untouchedCount)
    await expectCommand(admin, '/clear @s stick 3', /commands.clear.success.single/)
    console.log(`PASS ${version}: omitted-count clear removes all matching plain stacks and preserves other items.`)
    await complete(admin, '/execute if lo', 12, 2, ['loaded'])
    await expectCommand(guest, '/execute if loaded ~ 100 ~', /command.unknown.command/)
    await expectCommand(admin, '/minecraft:execute if loaded ~ 2000 ~', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute unless loaded ~ 100 ~', /commands.execute.conditional.fail/)
    for (let probe = 0; probe < 2; probe++) {
      await expectCommand(admin, '/execute if loaded 123456 100 123456', /commands.execute.conditional.fail/)
      await expectCommand(admin, '/execute unless loaded 123456 100 123456', /commands.execute.conditional.pass/)
    }
    await expectCommand(admin, '/execute unless block 123456 100 123456 air', /requires loaded terrain/)
    await expectCommand(admin, '/execute unless loaded 30000000 100 0', /Expected if\/unless loaded/)
    await expectCommand(admin, '/execute if loaded ~ 100 ~ run list', /Expected if\/unless loaded/)
    await complete(admin, '/execute if entity Gu', 19, 2, ['Guest0', 'Guest1', 'Guest2'])
    await complete(admin, '/execute if entity @', 19, 1, ['@a', '@a[tag=', '@s', '@s[tag='])
    await complete(guest, '/execute if entity Gu', 19, 2, [])
    await expectCommand(guest, '/execute if entity @s', /command.unknown.command/)
    await expectCommand(admin, `/execute if entity ${guest.username}`, /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/minecraft:execute if entity @s', /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/execute if entity Absent', /commands.execute.conditional.fail[^_]/)
    await expectCommand(admin, '/execute unless entity Absent', /commands.execute.conditional.pass[^_]/)
    await expectCommand(admin, `/execute unless entity ${guest.username}`, /commands.execute.conditional.fail_count/)
    await expectCommand(admin, '/execute unless entity @a', /commands.execute.conditional.fail_count/)
    await expectCommand(guest, '/execute if entity @a[tag=condition]', /command.unknown.command/)
    await expectCommand(admin, '/execute unless entity @e[tag=condition]', /Expected an exact player name/)
    await expectCommand(admin, '/execute unless entity @a[tag=condition,tag=second]', /Expected an exact player name/)
    await expectCommand(admin, '/execute if entity @a[tag=condition]', /commands.execute.conditional.fail[^_]/)
    await expectCommand(admin, `/tag ${guest.username} add condition`, /Tag added: condition/)
    await expectCommand(admin, '/minecraft:execute if entity @a[tag=condition]', /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/execute if entity @a[tag=!condition]', /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/execute if entity @s[tag=condition]', /commands.execute.conditional.fail[^_]/)
    await expectCommand(admin, '/tag @s add condition', /Tag added: condition/)
    await expectCommand(admin, '/execute if entity @s[tag=condition]', /commands.execute.conditional.pass_count/)
    await expectCommand(admin, '/execute unless entity @s[tag=!condition]', /commands.execute.conditional.pass[^_]/)
    await expectCommand(admin, '/tag @s remove condition', /Tag removed: condition/)
    await expectCommand(admin, `/tag ${guest.username} remove condition`, /Tag removed: condition/)
    await expectCommand(admin, '/execute unless entity @a[tag=condition]', /commands.execute.conditional.pass[^_]/)
    await expectCommand(admin, '/execute if entity @s run list', /Expected if\/unless entity/)
    await expectCommand(guest, '/execute if score Probe condition matches 0', /command.unknown.command/)
    await expectCommand(admin, '/scoreboard objectives add condition dummy', /not displayed/)
    await expectCommand(admin, '/scoreboard players set Probe condition -7', /Scoreboard updated/)
    await expectCommand(admin, '/execute if score Probe condition matches -7', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if score Probe condition matches -7..0', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if score Probe condition matches ..-8', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless score Probe condition matches -6..', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute unless score Probe condition matches -7..', /commands.execute.conditional.fail/)
    await expectCommand(admin, '/execute unless score Untouched condition matches 0', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/scoreboard players get Untouched condition', /No such scoreboard score/)
    await expectCommand(admin, '/execute unless score Probe missing matches 0', /No such scoreboard objective/)
    await expectCommand(admin, '/execute unless score @a condition matches 0', /not a selector/)
    await expectCommand(admin, '/execute unless score Probe condition matches 2..1', /Expected an ordered signed/)
    await expectCommand(admin, `/scoreboard players set ${admin.username} condition -7`, /Scoreboard updated/)
    await expectCommand(admin, '/execute if score @s condition matches -7..0', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if score @s condition = Probe condition', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute if score Probe condition = @s condition', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute unless score @s condition matches -7', /commands.execute.conditional.fail/)
    await expectCommand(guest, '/execute if score @s condition matches -7', /command.unknown.command/)
    const cmpPrefix = '/execute if score Probe condition '
    await complete(admin, cmpPrefix, cmpPrefix.length, 0, ['<', '<=', '=', '>', '>=', 'matches'])
    await expectCommand(admin, '/scoreboard objectives add comparison dummy', /not displayed/)
    await expectCommand(admin, '/scoreboard players set Other comparison 9', /Scoreboard updated/)
    for (const [operator, passes] of [['<', true], ['<=', true], ['=', false], ['>', false], ['>=', false]]) {
      const expected = passes ? /commands.execute.conditional.pass/ : /commands.execute.conditional.fail/
      await expectCommand(admin, `/execute if score Probe condition ${operator} Other comparison`, expected)
    }
    await expectCommand(admin, '/execute if score Probe condition = Probe condition', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute unless score Probe condition > Other comparison', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/execute unless score Probe condition = Absent comparison', /commands.execute.conditional.pass/)
    await expectCommand(admin, '/scoreboard players get Absent comparison', /No such scoreboard score/)
    await expectCommand(admin, '/execute unless score Absent condition = Other missing', /No such scoreboard objective/)
    await expectCommand(admin, '/execute unless score Probe condition = @a comparison', /not a selector/)
    await expectCommand(admin, '/execute if score Probe condition != Other comparison', /Expected matches/)
    await expectCommand(admin, '/scoreboard objectives remove comparison', /Scoreboard updated/)
    await expectCommand(admin, '/scoreboard objectives remove condition', /Scoreboard updated/)
    await complete(admin, '/help se', 6, 2, ['seed', 'setblock', 'setworldspawn'])
    await complete(guest, '/help te', 6, 2, ['teammsg', 'tell'])
    await expectCommand(guest, '/help tell', /msg <player> <message>/)
    await expectCommand(guest, '/help seed', /commands.help.failed/)
    await expectCommand(admin, '/help minecraft:SeEd', /\/seed/)
    assert.match(JSON.stringify(admin.tree), /"seed"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"seed"/)
    await complete(guest, '/seed', 1, 4, [])
    await complete(admin, '/seed', 1, 4, ['seed'])
    await complete(admin, '/seed ', 6, 0, [])
    assert.doesNotMatch(await expectCommand(guest, '/seed', /command.unknown.command/), /commands.seed.success/)
    const seedReply = await expectCommand(admin, '/seed', volatile ? /World seed is not available/ : /commands.seed.success/)
    if (!volatile) assert.match(seedReply.replaceAll('\\', ''), /"0"/)
    assert.doesNotMatch(seedReply, /777/, 'Unused level-seed property is not a generator seed')
    assert.match(JSON.stringify(admin.tree), /"difficulty"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"difficulty"/)
    await complete(guest, '/diffic', 1, 6, [])
    await complete(admin, '/diffic', 1, 6, ['difficulty'])
    await complete(admin, '/difficulty ', 12, 0, ['easy', 'hard', 'normal', 'peaceful'])
    assert.match(JSON.stringify(admin.tree), /"tellraw"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"tellraw"/)
    await complete(guest, '/tellraw ', 9, 0, [])
    await complete(admin, '/tellraw @', 9, 1, ['@a', '@s'])
    await complete(admin, '/tellraw Gu', 9, 2, ['Guest0', 'Guest1', 'Guest2'])
    assert.match(JSON.stringify(admin.tree), /"particle"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"particle"/)
    await complete(guest, '/particle s', 10, 1, [])
    await complete(admin, '/particle s', 10, 1, ['smoke'])
    const preParticles = new Map(clients.map(c => [c, c.particles.length]))
    await expectCommand(admin, '/particle minecraft:smoke 1 ~ -1', /commands.particle.success/)
    await until(() => clients.every(c => c.particles.length === preParticles.get(c) + 1), 'Nearby clients did not receive normal particles')
    const nativeParticle = guest.particles.at(-1)
    assert.deepEqual([nativeParticle.x, nativeParticle.z, nativeParticle.longDistance], [1.5, -0.5, false])
    assert.equal(nativeParticle.particles ?? nativeParticle.amount, 0)
    if (version === '1.16.5') {
      assert.equal(nativeParticle.particleId, 44)
    } else {
      assert.equal(nativeParticle.particle.type, 'smoke')
      assert.equal(nativeParticle.alwaysShow, false)
    }
    await expectCommand(guest, '/particle smoke', /command.unknown.command/)
    await expectCommand(admin, '/particle dust', /Expected a supported plain particle/)
    await expectCommand(admin, '/particle smoke ^ ^ ^', /Expected three absolute or ~ coordinates/)
    await expectCommand(admin, '/particle smoke 1024 ~ 1024', /commands.particle.failed/)
    assert.ok(clients.every(c => c.particles.length === preParticles.get(c) + 1))
    await expectCommand(admin, '/particle smoke 1 ~ -1 -1 .25 4 1.5 3', /commands.particle.success/)
    await until(() => clients.every(c => c.particles.length === preParticles.get(c) + 2), 'Nearby clients did not receive bounded scatter')
    const scatter = guest.particles.at(-1)
    assert.deepEqual([scatter.offsetX, scatter.offsetY, scatter.offsetZ, scatter.particleData ?? scatter.velocityOffset, scatter.particles ?? scatter.amount],
      [-1, 0.25, 4, 1.5, 3])
    await expectCommand(admin, '/particle smoke 1 ~ -1 0 0 0 0 33', /count 0..32/)
    await expectCommand(admin, '/particle smoke 1 ~ -1 0 0 0 0 1 invalid', /count 0..32/)
    assert.ok(clients.every(c => c.particles.length === preParticles.get(c) + 2))
    const particleNormal = '/particle smoke 1 ~ -1 0 0 0 0 0 normal'
    const particlePrompt = particleNormal + ' @'
    await complete(guest, particlePrompt, particlePrompt.length - 1, 1, [])
    await complete(admin, particlePrompt, particlePrompt.length - 1, 1, ['@a', '@s'])
    await expectCommand(admin, `${particleNormal} ${guest.username}`, /commands.particle.success/)
    await until(() => guest.particles.length === preParticles.get(guest) + 3, 'Named viewer did not receive normal particle')
    assert.ok(clients.filter(c => c !== guest).every(c => c.particles.length === preParticles.get(c) + 2))
    await expectCommand(admin, `${particleNormal} @s`, /commands.particle.success/)
    await until(() => admin.particles.length === preParticles.get(admin) + 3, 'Self viewer did not receive normal particle')
    await expectCommand(admin, `${particleNormal} @a[limit=1]`, /argument.entity.notfound.player/)
    await expectCommand(admin, `/particle smoke 1024 ~ 1024 0 0 0 0 0 normal ${guest.username}`, /commands.particle.failed/)
    assert.equal(guest.particles.length, preParticles.get(guest) + 3)
    assert.equal(admin.particles.length, preParticles.get(admin) + 3)
    assert.ok(clients.filter(c => c !== admin && c !== guest).every(c => c.particles.length === preParticles.get(c) + 2))
    const distant = '/particle smoke 128 ~ -1 0 0 0 0 0 '
    await complete(admin, distant + 'f', distant.length, 1, ['force'])
    await complete(guest, distant + 'f', distant.length, 1, [])
    const forcePrompt = distant + 'force @'
    await complete(admin, forcePrompt, forcePrompt.length - 1, 1, ['@a', '@s'])
    await expectCommand(guest, distant + 'force @s', /command.unknown.command/)
    const beforeForce = new Map(clients.map(c => [c, c.particles.length]))
    await expectCommand(admin, distant + 'normal ' + guest.username, /commands.particle.failed/)
    await expectCommand(admin, '/particle smoke 1024 ~ 1024 0 0 0 0 0 force @a', /commands.particle.failed/)
    await expectCommand(admin, distant + 'force @a[limit=1]', /argument.entity.notfound.player/)
    await expectCommand(admin, distant + 'force ' + guest.username, /commands.particle.success/)
    await until(() => guest.particles.length === beforeForce.get(guest) + 1, 'Force did not reach named viewer beyond 32 blocks')
    assert.deepEqual([guest.particles.at(-1).x, guest.particles.at(-1).longDistance], [128.5, true])
    if (version !== '1.16.5') assert.equal(guest.particles.at(-1).alwaysShow, false)
    assert.ok(clients.filter(c => c !== guest).every(c => c.particles.length === beforeForce.get(c)))
    assert.match(JSON.stringify(admin.tree), /"playsound"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"playsound"/)
    await complete(admin, '/playsound block.note_block.harp music @', 39, 1, ['@a', '@s'])
    const prePlays = new Map(clients.map(c => [c, c.playsound.length]))
    admin.client.chat(`/playsound minecraft:block.note_block.harp music ${guest.username}`)
    await until(() => guest.playsound.length === prePlays.get(guest) + 1, 'PlaySound native targeted packet missing')
    const audio = guest.playsound.at(-1)
    assert.equal(audio.soundCategory, version === '1.16.5' ? 1 : 'music')
    assert.deepEqual([audio.volume, audio.pitch], [1, 1])
    await expectCommand(guest, '/playsound block.note_block.harp music @a', /command.unknown.command/)
    await expectCommand(admin, '/playsound missing.synth.sound music @a', /Expected a sound/)
    const rotations = []
    const captureRotation = packet => rotations.push([packet.yaw, packet.pitch])
    admin.client.on('position', captureRotation)
    await expectCommand(guest, '/tp ~ ~ ~ 90 10', /command.unknown.command/)
    await expectCommand(admin, '/minecraft:teleport ~ ~ ~ 375 -30', /commands.teleport.success.location.single/)
    await until(() => rotations.some(([yaw, pitch]) => yaw === 15 && pitch === -30), 'Absolute teleport angles missing')
    await expectCommand(admin, '/tp ~ ~ ~ ~25 ~5', /commands.teleport.success.location.single/)
    await until(() => rotations.some(([yaw, pitch]) => yaw === 40 && pitch === -25), 'Relative teleport angles missing')
    const beforeInvalid = rotations.length
    await expectCommand(admin, '/tp ~ ~ ~ NaN 0', /Invalid yaw or pitch/)
    await expectCommand(admin, '/tp ~ ~ ~ 20', /Usage: \/tp/)
    assert.equal(rotations.length, beforeInvalid, 'Invalid angles should not teleport')
    admin.client.off('position', captureRotation)
    await expectCommand(admin, '/tp 32 ~ ~', /commands.teleport.success.location.single/)
    await until(() => admin.x === 32, 'PlaySound source did not teleport away')
    await expectCommand(admin, `/playsound block.note_block.harp music ${guest.username}`, /commands.playsound.failed/)
    admin.client.chat(`/playsound block.note_block.harp music ${guest.username} ~ ~ ~ 1 .75 .25`)
    await until(() => guest.playsound.length === prePlays.get(guest) + 2, 'Minimum-volume sound did not reach far target')
    const minimum = guest.playsound.at(-1)
    assert.deepEqual([minimum.x, minimum.volume, minimum.pitch], [Math.trunc((guest.x + 2) * 8), 0.25, 0.75])
    admin.client.chat(`/playsound block.note_block.harp music ${guest.username} ~ ~ ~ 2 1.25 .25`)
    await until(() => guest.playsound.length === prePlays.get(guest) + 3, 'Expanded radius did not reach target')
    const enlarged = guest.playsound.at(-1)
    assert.deepEqual([enlarged.x, enlarged.volume, enlarged.pitch], [256, 2, 1.25])
    await expectCommand(admin, `/playsound block.note_block.harp music ${guest.username} ~ ~ ~ 4.01`, /Expected absolute or ~ coordinates/)
    await expectCommand(admin, `/tp ${guest.username}`, /commands.teleport.success.entity.single/)
    assert.equal(guest.playsound.length, prePlays.get(guest) + 3)
    assert.ok(clients.filter(c => c !== guest).every(c => c.playsound.length === prePlays.get(c)))
    if (testSoundFeedback) {
      console.log(`CONTROL ${version}: sound-feedback scope=playsound; prior radius, loss and audio-only checks passed.`)
      const initial = clients.map(c => c.playsound.length)
      const single = await expectCommand(admin, `/playsound block.note_block.harp music ${guest.username}`, /commands.playsound.success.single/)
      assert.ok(single.includes('minecraft:block.note_block.harp') && single.includes(guest.username), single)
      await until(() => guest.playsound.length === initial[i * 2 + 1] + 1, 'Targeted success did not deliver an audio packet')
      assert.deepEqual(clients.map(c => c.playsound.length),
        initial.map((n, j) => n + Number(j === i * 2 + 1)))
      // Earlier version legs leave live tag-reconnect fixtures connected.
      const audience = [...clients, ...reconnectClients].filter(c => !c.ended)
      const delivered = new Map(audience.map(c => [c, 0]))
      const listeners = new Map(audience.map(c => [c, (data, meta) => {
        if (['sound_effect', 'named_sound_effect'].includes(meta.name) &&
            JSON.stringify(data).includes('block.note_block.harp')) {
          delivered.set(c, delivered.get(c) + 1)
        }
      }]))
      for (const [c, listener] of listeners) c.client.on('packet', listener)
      try {
        const plural = await expectCommand(admin, '/playsound block.note_block.harp music @a ~ ~ ~ 1 1 .25', /commands.playsound.success.multiple/)
        assert.ok(plural.includes('minecraft:block.note_block.harp') &&
          plural.replaceAll('\\', '').includes(`"${audience.length}"`), plural)
        assert.ok(audience.every(c => !plural.includes(c.username)), plural)
        await until(() => audience.every(c => delivered.get(c) === 1), 'Feedback count did not match delivered audio')
      } finally {
        for (const [c, listener] of listeners) c.client.off('packet', listener)
      }
      console.log(`PASS ${version}: sound-feedback scope=playsound; actual single listener or exact delivered count.`)
    }
    assert.match(JSON.stringify(admin.tree), /"stopsound"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"stopsound"/)
    await complete(guest, '/stopsound @', 11, 1, [])
    await complete(admin, '/stopsound @', 11, 1, ['@a', '@s'])
    const preStops = new Map(clients.map(c => [c, c.stopsound.length]))
    for (const suffix of ['', ' music', ' * block.note_block.harp', ' player minecraft:block.note_block.harp']) {
      admin.client.chat(`/stopsound ${guest.username}${suffix}`)
    }
    await until(() => guest.stopsound.length === preStops.get(guest) + 4, 'StopSound fixture missing targeted packets')
    const sent = guest.stopsound.slice(preStops.get(guest))
    assert.deepEqual(sent.map(p => p.flags), [0, 1, 2, 3])
    assert.equal(sent[1].source, 1)
    assert.equal(sent[2].sound, 'minecraft:block.note_block.harp')
    assert.equal(sent[3].source, 7)
    assert.equal(sent[3].sound, 'minecraft:block.note_block.harp')
    await expectCommand(guest, '/stopsound @a', /command.unknown.command/)
    await expectCommand(admin, '/stopsound @a ui', /Expected a sound category/)
    await expectCommand(admin, '/stopsound @a[limit=1]', /argument.entity.notfound.player/)
    assert.ok(clients.filter(c => c !== guest).every(c => c.stopsound.length === preStops.get(c)))
    assert.equal(guest.stopsound.length, preStops.get(guest) + 4)
    if (testStopSoundFeedback) {
      console.log(`CONTROL ${version}: stop-sound-feedback scope=packet; prior four wire flag controls passed.`)
      const initial = clients.map(c => c.stopsound.length)
      for (const [suffix, expected, args] of [
        ['', 'sourceless.any', []],
        [' music', 'source.any', ['music']],
        [' * block.note_block.harp', 'sourceless.sound', ['minecraft:block.note_block.harp']],
        [' player minecraft:block.note_block.harp', 'source.sound', ['minecraft:block.note_block.harp', 'player']]
      ]) {
        const response = await expectCommand(admin, `/stopsound ${guest.username}${suffix}`, new RegExp('commands[.]stopsound[.]success[.]' + expected.replace('.', '[.]')))
        const body = response.replaceAll('\\', '')
        let order = body.indexOf(`commands.stopsound.success.${expected}`)
        for (const arg of args) {
          const index = body.indexOf(`"${arg}"`, order + 1)
          assert.ok(index > order, body)
          order = index
        }
      }
      await until(() => guest.stopsound.length === initial[i * 2 + 1] + 4, 'Feedback fixture missed targeted stop packets')
      assert.deepEqual(guest.stopsound.slice(initial[i * 2 + 1]).map(p => p.flags), [0, 1, 2, 3])
      assert.deepEqual(clients.map(c => c.stopsound.length),
        initial.map((n, j) => n + (j === i * 2 + 1 ? 4 : 0)))
      const before = clients.map(c => c.stopsound.length)
      await expectCommand(admin, '/stopsound @a', /commands.stopsound.success.sourceless.any/)
      await until(() => clients.every((c, j) => c.stopsound.length === before[j] + 1), 'Broadcast did not deliver exact stop packets')
      assert.ok(clients.every(c => c.stopsound.at(-1).flags === 0))
      console.log(`PASS ${version}: stop-sound-feedback scope=packet; four message variants and broadcast delivery.`)
    }
    assert.match(JSON.stringify(admin.tree), /"title"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"title"/)
    await complete(guest, '/title ', 7, 0, [])
    await complete(admin, '/title @', 7, 1, ['@a', '@s'])
    const barProbe = `actionbar-probe-${i}`
    admin.client.chat(`/title ${guest.username} actionbar {"text":"${barProbe}","color":"gold"}`)
    await until(() => guest.actionbars.some(p => p.includes(barProbe)), 'Named action bar did not reach target')
    assert.ok(guest.actionbars.find(p => p.includes(barProbe)).includes('gold'))
    await expectCommand(guest, '/title @a actionbar "actionbar-denied"', /command.unknown.command/)
    assert.ok(clients.filter(c => c !== guest).every(c => !c.actionbars.some(p => p.includes(barProbe))))
    assert.ok(clients.every(c => !c.actionbars.some(p => p.includes('actionbar-denied'))))
    const tProbe = `title-probe-${i}`
    admin.client.chat(`/title ${guest.username} times 3t 2s .0005625d`)
    admin.client.chat(`/title ${guest.username} subtitle "sub-${tProbe}"`)
    admin.client.chat(`/title ${guest.username} title "${tProbe}"`)
    admin.client.chat(`/title ${guest.username} clear`)
    admin.client.chat(`/title ${guest.username} reset`)
    await until(() => guest.title.some(([name, data]) =>
      (name === 'title' && data.action === 5) || (name === 'clear_titles' && data.reset === true)), 'Title reset missing')
    const nativeTitle = (modern, action) => guest.title.find(([name, data]) =>
      name === modern || (name === 'title' && data.action === action))?.[1]
    assert.ok(JSON.stringify(nativeTitle('set_title_text', 0)).includes(tProbe))
    assert.ok(JSON.stringify(nativeTitle('set_title_subtitle', 1)).includes(`sub-${tProbe}`))
    const times = nativeTitle('set_title_time', 3)
    assert.deepEqual([times.fadeIn, times.stay, times.fadeOut], [3, 40, 14])
    console.log(`PASS ${version}: title phase rounds a decimal half tick exactly.`)
    assert.ok(guest.title.some(([name, data]) =>
      (name === 'title' && data.action === 4) || (name === 'clear_titles' && data.reset === false)))
    assert.ok(clients.filter(c => c !== guest).every(c => !JSON.stringify(c.title).includes(tProbe)))
    const namedProbe = `tellraw-probe-named-${i}`
    admin.client.chat(`/tellraw ${guest.username} {"text":"${namedProbe}","color":"gold","bold":true,"font":"alt"}`)
    await until(() => guest.tellraw.some(p => p.includes(namedProbe)), 'Named tellraw did not reach target')
    assert.ok(guest.tellraw.find(p => p.includes(namedProbe)).includes('gold'))
    assert.ok(guest.tellraw.find(p => p.includes(namedProbe)).includes('minecraft:alt'))
    await expectCommand(admin, '/tellraw @a {"text":"tellraw-probe-denied-font","font":"minecraft:"}', /Expected a supported JSON text component/)
    console.log(`PASS ${version}: bounded tellraw font is sent only to its target; invalid font refused.`)
    const arrayProbe = `tellraw-probe-array-${i}`
    admin.client.chat(`/tellraw ${guest.username} [{"text":"${arrayProbe}","color":"gold","extra":[" first-child"]},[" nested"," suffix"],{"text":" final-child","color":"red"}]`)
    await until(() => guest.tellraw.some(p => p.includes(arrayProbe)), 'Tellraw array did not reach target')
    const arrayWire = guest.tellraw.find(p => p.includes(arrayProbe))
    for (const token of ['gold', 'red', 'first-child', 'nested', 'suffix', 'final-child']) {
      assert.ok(arrayWire.includes(token), `Tellraw array lost ${token}`)
    }
    const arrayOrder = ['first-child', 'nested', 'suffix', 'final-child'].map(token => arrayWire.indexOf(token))
    assert.ok(arrayOrder.every((pos, j) => j === 0 || pos > arrayOrder[j - 1]))
    assert.ok(clients.filter(c => c !== guest).every(c => !c.tellraw.some(p => p.includes(arrayProbe))))
    await expectCommand(admin, '/tellraw @a ["tellraw-probe-denied",{"selector":"@a"}]', /Expected a supported JSON text component/)
    await expectCommand(admin, '/tellraw @a []', /Expected a supported JSON text component/)
    const selfProbe = `tellraw-probe-self-${i}`
    admin.client.chat(`/tellraw @s "${selfProbe}"`)
    await until(() => admin.tellraw.some(p => p.includes(selfProbe)), 'Self tellraw did not reach sender')
    const allProbe = `tellraw-probe-all-${i}`
    server.stdin.write(`tellraw @a "${allProbe}"\n`)
    await until(() => clients.every(c => c.tellraw.some(p => p.includes(allProbe))), 'Console all-target tellraw did not reach every connection')
    assert.ok(clients.filter(c => c !== guest).every(c => !c.tellraw.some(p => p.includes(namedProbe))))
    assert.ok(clients.filter(c => c !== admin).every(c => !c.tellraw.some(p => p.includes(selfProbe))))
    assert.ok(clients.every(c => c.tellraw.filter(p => p.includes(allProbe)).length === 1))
    await expectCommand(guest, '/tellraw @a "tellraw-probe-denied"', /command.unknown.command/)
    await expectCommand(admin, '/tellraw @a {"text":"tellraw-probe-denied","clickEvent":{}}', /Expected a supported JSON text component/)
    await expectCommand(admin, '/tellraw @a[limit=1] "tellraw-probe-denied"', /argument.entity.notfound.player/)
    assert.ok(clients.every(c => !c.tellraw.some(p => p.includes('tellraw-probe-denied'))))
    await expectCommand(guest, '/xp query @s points', /command.unknown.command/)
    const xpPath = '/experience query '
    await complete(admin, xpPath + '@', xpPath.length, 1, ['@s'])
    const xpKind = xpPath + '@s '
    await complete(admin, xpKind, xpKind.length, 0, ['levels', 'points'])
    const xpPoints = await expectCommand(admin, xpKind + 'points', /commands.experience.query.points/)
    assert.ok(xpPoints.includes(admin.username))
    assert.ok(xpPoints.replaceAll('\\', '').includes('"0"'), xpPoints)
    const xpLevels = await expectCommand(admin, `/minecraft:xp query ${guest.username} levels`, /commands.experience.query.levels/)
    assert.ok(xpLevels.includes(guest.username))
    assert.ok(xpLevels.replaceAll('\\', '').includes('"0"'), xpLevels)
    await expectCommand(admin, '/xp query @a points', /argument.entity.notfound.player/)
    await expectCommand(admin, '/xp query Missing_XP points', /argument.entity.notfound.player/)
    const xpEvents = clients.map(() => [])
    const xpHandlers = xpEvents.map((list, j) => {
      const read = packet => list.push(packet)
      clients[j].client.on('experience', read)
      return read
    })
    await expectCommand(guest, '/xp add @s 7 points', /command.unknown.command/)
    await expectCommand(guest, '/xp add @s 2 levels', /command.unknown.command/)
    if (volatile) {
      await expectCommand(admin, '/xp add @a 9 points', /argument.entity.notfound.player/)
      await expectCommand(admin, '/xp add @s 65 points', /Expected 1–64 experience points/)
      assert.ok(xpEvents.every(list => list.length === 0))
      const addReply = await expectCommand(admin, `/minecraft:experience add ${guest.username} 9 points`, /commands.experience.add.points.success.single/)
      assert.ok(addReply.includes(guest.username) && addReply.replaceAll('\\', '').includes('"9"'))
      await until(() => xpEvents[i * 2 + 1].length === 1, 'Target did not receive authoritative experience bar')
      const gained = xpEvents[i * 2 + 1][0]
      assert.deepEqual([gained.experienceBar, gained.level, gained.totalExperience],
        [0.2222222089767456, 1, 9], version)
      await complete(admin, dataTarget + 'Xp', dataTarget.length, 2, ['XpLevel', 'XpP', 'XpTotal'])
      await complete(guest, dataTarget + 'Xp', dataTarget.length, 2, [])
      await expectCommand(guest, '/data get entity @s XpTotal', /command.unknown.command/)
      for (const [field, expected] of [['XpLevel', '1'], ['XpP', '0.22222221f'], ['XpTotal', '9']]) {
        const reply = await expectCommand(admin, dataTarget + field, /commands.data.entity.query/)
        assert.ok(reply.includes(guest.username) && reply.replaceAll('\\', '').includes(JSON.stringify(expected)), reply)
      }
      const xpScaled = await expectCommand(admin, dataTarget + 'XpP 100', /commands.data.entity.get/)
      assert.ok(xpScaled.replaceAll('\\', '').includes('"22"'), xpScaled)
      const now = await expectCommand(admin, `/experience query ${guest.username} points`, /commands.experience.query.points/)
      assert.ok(now.replaceAll('\\', '').includes('"1"'), now)
      await expectCommand(admin, '/xp add @s 7', /commands.experience.add.points.success.single/)
      await until(() => xpEvents[i * 2].length === 1, 'Issuer as @s did not receive experience')
      const exact = xpEvents[i * 2][0]
      assert.deepEqual([exact.experienceBar, exact.level, exact.totalExperience], [0, 1, 7], version)
      await sleep(100)
      assert.deepEqual(xpEvents.map(list => list.length),
        clients.map((_, j) => (j === i * 2 || j === i * 2 + 1) ? 1 : 0))
      const xpAwardKind = '/experience add @s 2 '
      await complete(admin, xpAwardKind, xpAwardKind.length, 0, ['levels', 'points'])
      await expectCommand(admin, '/xp add @a 2 levels', /argument.entity.notfound.player/)
      await expectCommand(admin, '/xp add @s 65 levels', /Expected 1–64 experience levels/)
      await expectCommand(admin, `/xp add ${guest.username} 2 levels`, /commands.experience.add.levels.success.single/)
      await until(() => xpEvents[i * 2 + 1].length === 2, 'Target did not receive the level update')
      const raised = xpEvents[i * 2 + 1][1]
      assert.deepEqual([raised.experienceBar, raised.level, raised.totalExperience],
        [gained.experienceBar, 3, 9], version)
      const queried = await expectCommand(admin, `/xp query ${guest.username} points`, /commands.experience.query.points/)
      assert.ok(queried.replaceAll('\\', '').includes('"2"'), queried)
      await sleep(100)
      assert.deepEqual(xpEvents.map(list => list.length),
        clients.map((_, j) => j === i * 2 ? 1 : j === i * 2 + 1 ? 2 : 0))
      await expectCommand(admin, '/xp add @s -65 points', /Expected 1–64 experience points/)
      await expectCommand(admin, '/xp add @s -65 levels', /Expected 1–64 experience levels/)
      await expectCommand(guest, '/xp add @s -1 levels', /command.unknown.command/)
      await expectCommand(admin, `/xp add ${guest.username} -3 levels`, /commands.experience.add.levels.success.single/)
      await until(() => xpEvents[i * 2 + 1].length === 3, 'Target did not receive exact-zero level update')
      const atZero = xpEvents[i * 2 + 1][2]
      assert.deepEqual([atZero.experienceBar, atZero.level, atZero.totalExperience],
        [gained.experienceBar, 0, 9], version)
      await expectCommand(admin, `/xp add ${guest.username} -1 levels`, /commands.experience.add.levels.success.single/)
      await until(() => xpEvents[i * 2 + 1].length === 4, 'Target did not receive XP underflow reset')
      const reset = xpEvents[i * 2 + 1][3]
      assert.deepEqual([reset.experienceBar, reset.level, reset.totalExperience], [0, 0, 0], version)
      await sleep(100)
      assert.deepEqual(xpEvents.map(list => list.length),
        clients.map((_, j) => j === i * 2 ? 1 : j === i * 2 + 1 ? 4 : 0))
      console.log(`CONTROL ${version}: xp-set mode=volatile; existing award and underflow controls passed.`)
      await expectCommand(guest, '/xp set @s 1 levels', /command.unknown.command/)
      await expectCommand(admin, `/xp set ${guest.username} 4 points`, /commands.experience.set.points.success.single/)
      await until(() => xpEvents[i * 2 + 1].length === 5, 'Target did not receive set-points update')
      const pointsSet = xpEvents[i * 2 + 1][4]
      assert.deepEqual([pointsSet.experienceBar, pointsSet.level, pointsSet.totalExperience],
        [Math.fround(4 / 7), 0, 0], version)
      await expectCommand(admin, `/xp set ${guest.username} 7 points`, /less than the cost/)
      await expectCommand(admin, `/xp set ${guest.username} 1025 levels`, /from 0 to 1024/)
      await expectCommand(admin, '/xp set @a 1 levels', /argument.entity.notfound.player/)
      await expectCommand(admin, `/xp set ${guest.username} 8 levels`, /commands.experience.set.levels.success.single/)
      await until(() => xpEvents[i * 2 + 1].length === 6, 'Target did not receive set-level update')
      const levelSet = xpEvents[i * 2 + 1][5]
      assert.deepEqual([levelSet.experienceBar, levelSet.level, levelSet.totalExperience],
        [pointsSet.experienceBar, 8, 0], version)
      const xpSetKind = '/experience set @s 0 '
      await complete(admin, xpSetKind, xpSetKind.length, 0, ['levels', 'points'])
      await sleep(100)
      assert.deepEqual(xpEvents.map(list => list.length),
        clients.map((_, j) => j === i * 2 ? 1 : j === i * 2 + 1 ? 6 : 0))
      console.log(`PASS ${version}: xp-set mode=volatile; exact fields and recipient-only packets.`)
      await expectCommand(guest, '/xp add @s -1 points', /command.unknown.command/)
      await expectCommand(admin, '/xp add @s -1 points', /commands.experience.add.points.success.single/)
      await until(() => xpEvents[i * 2].length === 2, 'Negative point award did not reach the issuer')
      const lower = xpEvents[i * 2][1]
      const signedCarry = Math.fround(Math.fround(-1 / 9) * 9)
      assert.deepEqual([lower.experienceBar, lower.level, lower.totalExperience],
        [Math.fround(1 + Math.fround(signedCarry / 7)), 0, 6], version)
      await expectCommand(admin, '/xp add @s -64 points', /commands.experience.add.points.success.single/)
      await until(() => xpEvents[i * 2].length === 3, 'Negative point underflow did not reach the issuer')
      const cleared = xpEvents[i * 2][2]
      assert.deepEqual([cleared.experienceBar, cleared.level, cleared.totalExperience], [0, 0, 0], version)
      await sleep(100)
      assert.deepEqual(xpEvents.map(list => list.length),
        clients.map((_, j) => j === i * 2 ? 3 : j === i * 2 + 1 ? 6 : 0))
      console.log(`PASS ${version}: signed point debit crosses one level and clamps underflow; recipient only.`)
    } else {
      await expectCommand(admin, '/xp set @s 1 levels', /require a volatile world/)
      await expectCommand(admin, '/xp set @s 1 points', /require a volatile world/)
      console.log(`PASS ${version}: xp-set mode=managed; both setters refused without a packet.`)
      await expectCommand(admin, '/xp add @s -1 levels', /require a volatile world/)
      await expectCommand(admin, '/xp add @s 2 levels', /require a volatile world/)
      await expectCommand(admin, '/xp add @s 7 points', /require a volatile world/)
      await expectCommand(admin, '/xp add @s -1 points', /require a volatile world/)
      assert.ok(xpEvents.every(list => list.length === 0))
    }
    console.log(`PASS ${version}: bounded level award ${volatile ? 'preserves fraction and total and reaches only its recipient' : 'refuses a managed world'}.`)
    console.log(`PASS ${version}: signed experience levels ${volatile ? 'preserve exact zero and clear only on underflow' : 'remain disabled in a managed world'}.`)
    xpHandlers.forEach((handler, j) => clients[j].client.off('experience', handler))
    console.log(`PASS ${version}: bounded experience award ${volatile ? 'uses native float progress, recipient-only HUD and exact query' : 'refuses a managed world'}.`)
    await expectCommand(guest, '/difficulty', /command.unknown.command/)
    const difficultyReply = await expectCommand(admin, '/difficulty', /commands.difficulty.query/)
    assert.ok(difficultyReply.includes(`options.difficulty.${admin.difficulty}`))
    await expectCommand(guest, '/difficulty normal', /command.unknown.command/)
    const beforeDifficulty = clients.map(c => c.difficultyEvents.length)
    if (volatile && i === 0) {
      await expectCommand(admin, '/difficulty normal', /commands.difficulty.success/)
      await until(() => clients.every(c => c.difficulty === 'normal'), 'New difficulty did not propagate')
      for (const [j, c] of clients.entries()) {
        assert.equal(c.difficultyEvents.length, beforeDifficulty[j] + 1)
        assert.equal(c.difficultyEvents.at(-1).difficultyLocked, false)
      }
    } else if (volatile) {
      await expectCommand(admin, '/difficulty normal', /commands.difficulty.failure/)
      assert.deepEqual(clients.map(c => c.difficultyEvents.length), beforeDifficulty)
    } else {
      await expectCommand(admin, '/difficulty normal', /volatil/)
      assert.deepEqual(clients.map(c => c.difficultyEvents.length), beforeDifficulty)
    }
    const currentDifficulty = await expectCommand(admin, '/difficulty', /commands.difficulty.query/)
    assert.ok(currentDifficulty.includes(`options.difficulty.${volatile ? 'normal' : difficulty}`))
    await expectCommand(guest, '/tag @s list', /command.unknown.command/)
    await expectCommand(admin, `/tag ${guest.username} add zeta`, /Tag added: zeta/)
    await expectCommand(admin, `/tag ${guest.username.toLowerCase()} add Alpha-1.+`, /Tag added: Alpha-1/)
    await expectCommand(admin, `/tag ${guest.username} add zeta`, /already present/)
    await expectCommand(admin, `/tag ${guest.username} add bad\/name`, /Invalid tag/)
    await expectCommand(admin, '/tag @a list', /Expected one online player or @s/)
    await expectCommand(admin, `/tag ${guest.username} list`, /Tags: Alpha-1\.\+, zeta/)
    await expectCommand(admin, '/tag @s list', /No tags/)
    await expectCommand(admin, `/tag ${guest.username} remove ZETA`, /not present/)
    await expectCommand(admin, `/tag ${guest.username} remove zeta`, /Tag removed: zeta/)
    const tagsLeft = await expectCommand(admin, `/tag ${guest.username} list`, /Tags: Alpha-1/)
    assert.doesNotMatch(tagsLeft, /zeta/)
    assert.match(JSON.stringify(admin.tree), /"worldborder"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"worldborder"/)
    assert.equal(admin.diameter, 59_999_968, 'Unexpected initialized diameter')
    assert.equal(guest.diameter, admin.diameter)
    await complete(guest, '/worldborder g', 13, 1, [])
    await complete(admin, '/worldborder g', 13, 1, ['get'])
    await complete(admin, '/worldborder s', 13, 1, [])
    await expectCommand(guest, '/worldborder get', /command.unknown.command/)
    const borderReply = await expectCommand(admin, '/worldborder get', /commands.worldborder.get/)
    assert.match(borderReply.replaceAll('\\', ''), new RegExp(`"${admin.diameter}"`))
    await expectCommand(admin, '/worldborder set 100', /Usage: \/worldborder get/)
    const unchangedBorder = await expectCommand(admin, '/worldborder get', /commands.worldborder.get/)
    assert.equal(unchangedBorder, borderReply, 'Unsupported set changed the border query')
    assert.deepEqual(admin.borderSnapshot, [5, 15])
    assert.deepEqual(guest.borderSnapshot, [5, 15])
    await complete(admin, '/worldborder w', 13, 1, ['warning'])
    await complete(admin, '/worldborder warning ', 21, 0, ['distance', 'time'])
    await expectCommand(guest, '/worldborder warning time 3', /command.unknown.command/)
    await expectCommand(guest, '/worldborder warning', /command.unknown.command/)
    const currentDistance = volatile && i > 0 ? 19 + i : 5
    const currentTime = volatile && i > 0 ? 29 + i : 15
    const beforeQuery = clients.map(c => c.borderUpdates.length)
    await expectCommand(admin, '/worldborder warning',
      new RegExp(`Border warnings: distance ${currentDistance} blocks, time ${currentTime} seconds`))
    await expectCommand(admin, '/worldborder warning distance',
      new RegExp(`Border warning distance: ${currentDistance} blocks`))
    await expectCommand(admin, '/minecraft:worldborder warning time',
      new RegExp(`Border warning time: ${currentTime} seconds`))
    await expectCommand(admin, '/worldborder warning height', /Expected warning distance or time/)
    assert.deepEqual(clients.map(c => c.borderUpdates.length), beforeQuery, 'Read-only inquiry emitted a border packet')
    const handles = clients.map(c => c.borderUpdates.length)
    if (volatile) {
      await expectCommand(admin, '/worldborder warning distance -1', /Expected warning distance/)
      await expectCommand(admin, '/worldborder warning time 86401', /Expected warning distance/)
      assert.deepEqual(clients.map(c => c.borderUpdates.length), handles)
      const blocks = 20 + i
      const seconds = 30 + i
      const warningReply = await expectCommand(admin, `/worldborder warning distance ${blocks}`, /commands.worldborder.warning.distance.success/)
      assert.ok(warningReply.includes(String(blocks)))
      await expectCommand(admin, `/worldborder warning distance ${blocks}`, /commands.worldborder.warning.distance.failed/)
      await expectCommand(admin, `/worldborder warning time ${seconds}`, /Border warning updated/)
      await until(() => clients.every((c, j) => c.borderUpdates.length >= handles[j] + 2),
        'Warning updates did not reach all Overworld clients')
      for (const [j, c] of clients.entries()) {
        assert.deepEqual(c.borderUpdates.slice(handles[j]), [['distance', blocks], ['time', seconds]])
        assert.equal(c.diameter, 59_999_968, 'Warning update changed border geometry')
      }
      await expectCommand(admin, `/worldborder warning time ${seconds}`, /Border warning unchanged/)
      await expectCommand(admin, '/worldborder warning',
        new RegExp(`Border warnings: distance ${blocks} blocks, time ${seconds} seconds`))
      assert.deepEqual(clients.map(c => c.borderUpdates.length), handles.map(n => n + 2))
    } else {
      await expectCommand(admin, '/worldborder warning time 4', /only in volatile worlds/)
      assert.deepEqual(clients.map(c => c.borderUpdates.length), handles)
    }
    await complete(guest, '/ban', 1, 3, [])
    await complete(guest, '/ban A', 5, 1, [])
    for (const c of [admin, guest]) {
      assert.doesNotMatch(JSON.stringify(c.tree), /AllowedOffline|DeniedOffline|ExpiredOffline|private fixture reason|198\.51\.100\.20/)
    }
    assert.doesNotMatch(JSON.stringify(guest.tree), /"(whitelist|ban|banlist|pardon|pardon-ip)"/)
    await complete(guest, '/whitelist remove a', 18, 1, [])
    await complete(guest, '/pardon D', 8, 1, [])
    await complete(guest, '/banlist ', 9, 0, [])
    await complete(admin, '/whitelist r', 11, 1, ['reload', 'remove'])
    await complete(admin, '/whitelist remove a', 18, 1, ['AllowedOffline'])
    await complete(admin, '/whitelist add G', 15, 1, ['Guest0', 'Guest1', 'Guest2'])
    await complete(admin, '/pardon D', 8, 1, ['DeniedOffline'])
    await complete(admin, '/pardon E', 8, 1, [])
    await complete(admin, '/pardon-ip 198', 11, 3, [])
    await complete(admin, '/banlist ', 9, 0, ['ips', 'players'])
    await complete(admin, '/BAN', 1, 3, ['ban', 'ban-ip', 'banlist'])
    await complete(admin, 'minecraft:ban', 0, 13, ['minecraft:ban', 'minecraft:ban-ip', 'minecraft:banlist'])
    await complete(admin, '/gamemode cR', 10, 2, ['creative'])
    await complete(admin, '/gamemode creative @', 19, 1, ['@s'])
    await complete(guest, '/gamemode creative @', 19, 1, [])
    await expectCommand(guest, '/gamemode creative @s', /command.unknown.command/)
    await expectCommand(admin, '/minecraft:gamemode creative @s', /commands.gamemode.success.self/)
    await expectCommand(admin, '/gamemode survival @s extra', /Usage: \/gamemode/)
    await expectCommand(admin, '/gamemode survival @a', /argument.entity.notfound.player/)
    await expectCommand(admin, '/gamemode survival @s', /commands.gamemode.success.self/)
    console.log(`PASS ${version}: gamemode supports operator self-target and rejects trailing arguments.`)
    await complete(guest, '/msg gU', 5, 2, ['Guest0', 'Guest1', 'Guest2'])
    await complete(guest, '/msg 😀', 5, 2, [])
    await complete(admin, '/time set n', 10, 1, ['night', 'noon'])
    assert.match(JSON.stringify(admin.tree), /"query"/)
    assert.doesNotMatch(JSON.stringify(guest.tree), /"time"/)
    await complete(guest, '/time query ', 12, 0, [])
    await complete(admin, '/time q', 6, 1, ['query'])
    await complete(admin, '/time query da', 12, 2, ['day', 'daytime'])
    await complete(admin, '/time query g', 12, 1, ['gametime'])
    await expectCommand(guest, '/time query day', /command.unknown.command/)
    const query = async kind => {
      const result = await expectCommand(admin, `/time query ${kind}`, /commands.time.query/)
      const integer = result.replaceAll('\\', '').match(/"(-?\d+)"/)
      assert.ok(integer, `missing integer in time query reply: ${result}`)
      return Number(integer[1])
    }
    assert.equal(await query('day'), 2)
    const daylight = await query('daytime')
    const age = await query('gametime')
    assert.ok(daylight >= 12000 && daylight < 13000, `wrong daylight clock: ${daylight}`)
    assert.ok(age > 0 && age < daylight, `wrong age clock: ${age}`)
    await expectCommand(guest, '/time set 0.125s', /command.unknown.command/)
    const setClock = async (command, ticks) => {
      const result = await expectCommand(admin, command, /commands.time.set/)
      const integer = result.replaceAll('\\', '').match(/"(-?\d+)"/)
      assert.equal(Number(integer?.[1]), ticks, command + ': ' + result)
    }
    await setClock('/minecraft:time set 0.125s', 3)
    await setClock('/time set .25d', 6000)
    await setClock('/time set 18000t', 18000)
    for (const bad of ['-2s', '1e2s', '2h', '9223372036854775807d']) {
      await expectCommand(admin, '/time add ' + bad, /nonnegative duration/)
    }
    await setClock('/time set midnight', 18000)
    for (const preset of ['day', 'noon', 'night', 'midnight']) {
      await expectCommand(admin, '/minecraft:time add ' + preset, /nonnegative duration/)
    }
    const afterRejectedPresets = await query('daytime')
    assert.ok(afterRejectedPresets >= 18000 && afterRejectedPresets < 18100,
      'Rejected named additions changed the daylight clock')
    console.log(`PASS ${version}: time set accepts named presets but time add rejects them without changing the clock.`)
    await setClock('/time set 60000', 12000)

    assert.equal(await query('day'), 2, 'Read-only time queries unexpectedly changed the day')
    const dayRule = version === '1.21.11' ? 'minecraft:advance_time' : 'doDaylightCycle'
    await expectCommand(guest, `/gamerule ${dayRule} false`, /command.unknown.command/)
    await expectCommand(admin, `/gamerule ${dayRule}`, /Time advancement: true/)
    await expectCommand(admin, '/gamerule keepInventory', /Only day-cycle and weather-cycle rules/)
    if (!volatile) await expectCommand(admin, `/gamerule ${dayRule} false`, /requires volatile worlds/)
    await expectCommand(guest, '/gamerule doWeatherCycle false', /command.unknown.command/)
    await expectCommand(admin, '/gamerule doWeatherCycle false', /Experimental weather is disabled/)
    const weatherRule = '/gamerule minecraft:advance_weather '
    await complete(admin, weatherRule + 't', weatherRule.length, 1, ['true'])
    await complete(admin, '/tp 12 ', 7, 0, [])
    await complete(admin, '/wrong a', 7, 1, [])
    const senderX = admin.x
    const targetX = guest.x
    await expectCommand(guest, `/tp ${admin.username} 8 ~ ~`, /command.unknown.command/)
    await expectCommand(admin, '/tp @a 8 ~ ~', /one online player/)
    await expectCommand(admin, '/tp Absent 8 ~ ~', /argument.entity.notfound.player/)
    await expectCommand(admin, `/tp ${guest.username} 30000000 ~ ~`, /Coordinates outside the world/)
    assert.equal(guest.x, targetX, 'Rejected coordinate teleport changed the target')
    await expectCommand(admin, `/minecraft:teleport ${guest.username} 8 ~ ~`, /commands.teleport.success.location.single/)
    await until(() => guest.x === 8, 'Named coordinate teleport did not reach target')
    await expectCommand(admin, `/tp ${guest.username} ~2 ~ ~`, /commands.teleport.success.location.single/)
    await until(() => guest.x === senderX + 2, 'Relative coordinate teleport was not anchored to the command source')
    assert.equal(admin.x, senderX, 'Named coordinate teleport moved its sender')
    await expectCommand(admin, '/tp ~ ~ ~ 40 -25', /commands.teleport.success.location.single/)
    const namedAngles = []
    const captureNamedAngles = packet => namedAngles.push([packet.yaw, packet.pitch])
    guest.client.on('position', captureNamedAngles)
    await expectCommand(guest, `/tp ${admin.username} 8 ~ ~ 375 -30`, /command.unknown.command/)
    await expectCommand(admin, `/tp ${guest.username} 8 ~ ~ 375 -30`, /commands.teleport.success.location.single/)
    await until(() => guest.x === 8 && namedAngles.some(([yaw, pitch]) => yaw === 15 && pitch === -30),
      'Named absolute rotation missing')
    for (const [path, expected] of [['Pos[0]', '8.0d'], ['Rotation[-1]', '-30.0f']]) {
      const reading = await expectCommand(admin, dataTarget + path, /commands.data.entity.query/)
      assert(reading.includes(expected), `Authoritative value for ${path} did not match teleport: ${reading}`)
    }
    await expectCommand(admin, `/tp ${guest.username} ~2 ~ ~ ~10 ~5`, /commands.teleport.success.location.single/)
    await until(() => guest.x === senderX + 2 && namedAngles.some(([yaw, pitch]) => yaw === 50 && pitch === -20),
      'Named relative rotation was not anchored to the command source')
    const beforeNamedInvalid = namedAngles.length
    await expectCommand(admin, `/tp ${guest.username} 8 ~ ~ NaN 0`, /Invalid yaw or pitch/)
    assert.equal(namedAngles.length, beforeNamedInvalid, 'Invalid named rotation teleported the target')
    assert.equal(admin.x, senderX, 'Named teleport with rotation moved its sender')
    if (testLocalTp) {
      const poses = []
      const trackPose = p => poses.push([p.x, p.y, p.z, p.yaw, p.pitch])
      guest.client.on('position', trackPose)
      const sourceBefore = [admin.x, admin.y, admin.z]
      console.log(`CONTROL ${version}: local-tp scope=coordinate; prior absolute and tilde controls passed.`)
      await expectCommand(admin, '/tp 11.5 64 5.5 90 0', /commands.teleport.success.location.single/)
      await until(() => admin.x === 11.5 && admin.y === 64 && admin.z === 5.5, 'Source was not positioned for local teleport')
      await expectCommand(admin, `/tp ${guest.username} ^2 ^3 ^4`, /commands.teleport.success.location.single/)
      await until(() => poses.some(([x, y, z, yaw, pitch]) =>
        x === 7.5 && y === 67 && z === 7.5 && yaw === 50 && pitch === -20),
        'Local teleport did not follow source axes or changed target rotation')
      assert.deepEqual([admin.x, admin.y, admin.z], [11.5, 64, 5.5])
      const count = poses.length
      await expectCommand(admin, `/tp ${guest.username} ^2 ~ ^4`, /without mixing coordinate types/)
      await expectCommand(admin, `/tp ${guest.username} ^ ^ ^30000100`, /Coordinates outside the world/)
      await sleep(100)
      assert.equal(poses.length, count, 'Rejected local teleport sent a position update')
      await expectCommand(admin, `/tp ${guest.username} ^2 ^3 ^4 facing ^2 ^7 ^8`,
        /commands.teleport.success.location.single/)
      await until(() => poses.slice(count).some(([x, y, z, yaw, pitch]) =>
        x === 7.5 && y === 67 && z === 7.5 && yaw === 90 && pitch === -45),
        'Local teleport facing did not resolve both triples at the source and aim from arrival')
      const facingCount = poses.length
      await expectCommand(admin, `/tp ${guest.username} ^ ^ ^ facing ^ ~ ^`, /without mixing coordinate types/)
      await sleep(100)
      assert.equal(poses.length, facingCount, 'Rejected local facing sent a position update')
      await expectCommand(guest, '/tp ^ ^ ^1', /command.unknown.command/)
      await expectCommand(admin, `/tp ${sourceBefore.join(' ')} 40 -25`, /commands.teleport.success.location.single/)
      await until(() => admin.x === senderX, 'Source restore did not reach its original position')
      guest.client.off('position', trackPose)
      console.log(`PASS ${version}: local-tp scope=coordinate; source axes, unchanged target rotation, and mixed-input refusal.`)
    }
    const facePrompt = `/tp ${guest.username} ~2 ~ ~ `
    await complete(admin, facePrompt + 'f', facePrompt.length, 1, ['facing'])
    await complete(guest, facePrompt + 'f', facePrompt.length, 1, [])
    await expectCommand(guest, `/tp ${admin.username} ~2 ~ ~ facing ~ ~ ~`, /command.unknown.command/)
    const beforeInvalidFace = namedAngles.length
    await expectCommand(admin, facePrompt + 'facing NaN ~ ~', /Invalid facing coordinates/)
    await expectCommand(admin, '/tp @a ~2 ~ ~ facing ~ ~ ~', /one online player/)
    assert.equal(namedAngles.length, beforeInvalidFace, 'Invalid facing changed the target')
    await expectCommand(admin, facePrompt + 'facing ~ ~2 ~', /commands.teleport.success.location.single/)
    await until(() => guest.x === senderX + 2 && namedAngles.slice(beforeInvalidFace)
      .some(([yaw, pitch]) => yaw === 90 && pitch === -45), 'Relative facing must resolve at source and face from destination')
    assert.equal(admin.x, senderX, 'Named facing teleport moved its sender')
    await expectCommand(admin, `/minecraft:teleport ${guest.username} 8 64 4 facing 10 64 4`,
      /commands.teleport.success.location.single/)
    await until(() => guest.x === 8.5 && guest.y === 64 && guest.z === 4.5 &&
      namedAngles.some(([yaw, pitch]) => yaw === -90 && pitch === 0), 'Absolute facing did not center whole X/Z')
    const entityPrompt = facePrompt + 'facing entity '
    const eyesPrompt = entityPrompt + admin.username + ' '
    await complete(admin, facePrompt + 'facing e', (facePrompt + 'facing ').length, 1, ['entity'])
    await complete(admin, entityPrompt + '@', entityPrompt.length, 1, ['@s'])
    await complete(admin, eyesPrompt + 'e', eyesPrompt.length, 1, ['eyes'])
    await complete(guest, eyesPrompt + 'e', eyesPrompt.length, 1, [])
    await expectCommand(guest, `/tp ${admin.username} ~2 ~ ~ facing entity @s eyes`, /command.unknown.command/)
    const beforeInvalidEntity = namedAngles.length
    await expectCommand(admin, entityPrompt + '@a', /Expected one online player or @s to face/)
    await expectCommand(admin, entityPrompt + 'Absent', /Expected one online player or @s to face/)
    await expectCommand(admin, eyesPrompt + 'head', /Expected facing entity anchor feet or eyes/)
    assert.equal(namedAngles.length, beforeInvalidEntity, 'Invalid look entity changed the target')
    await expectCommand(admin, entityPrompt + '@s', /commands.teleport.success.location.single/)
    await until(() => guest.x === senderX + 2 && namedAngles.slice(beforeInvalidEntity)
      .some(([yaw, pitch]) => yaw === 90 && pitch === 0), 'Default feet aim did not use the watched operator')
    const beforeEyes = namedAngles.length
    const eyePitch = -Math.atan2(1.62, 2) * 180 / Math.PI
    await expectCommand(admin, eyesPrompt + 'eyes', /commands.teleport.success.location.single/)
    await until(() => namedAngles.slice(beforeEyes)
      .some(([yaw, pitch]) => yaw === 90 && Math.abs(pitch - eyePitch) < 0.001), 'Standing eye aim used the wrong anchor')
    await expectCommand(guest, '/me tp-entity-confirmed', /tp-entity-confirmed/)
    const beforeOwnEyes = namedAngles.length
    await expectCommand(admin, `/tp ${guest.username} ~3 ~ ~ facing entity ${guest.username} eyes`,
      /commands.teleport.success.location.single/)
    await until(() => guest.x === senderX + 3 && namedAngles.slice(beforeOwnEyes)
      .some(([, pitch]) => pitch === -90), 'Self-facing must use the moved player’s new eye position')
    assert.equal(admin.x, senderX, 'Entity-facing teleport moved its sender')
    guest.client.off('position', captureNamedAngles)
    await expectCommand(admin, `/tp ${guest.username} ${admin.username}`, /commands.teleport.success.entity.single/)
    await until(() => guest.x === senderX, 'Old named destination form failed')
    await complete(admin, '/tp @', 4, 1, ['@s'])
    const selfDestination = `/tp ${guest.username} @`
    await complete(admin, selfDestination, selfDestination.length - 1, 1, ['@s'])
    await complete(guest, selfDestination, selfDestination.length - 1, 1, [])
    const sourcePos = [admin.x, admin.y, admin.z]
    await expectCommand(admin, `/tp ${guest.username} ~2 ~ ~ 40 -25`, /commands.teleport.success.location.single/)
    await until(() => guest.x === senderX + 2, 'Self selector fixture target did not move')
    const invalidPackets = []
    const invalidPosition = p => invalidPackets.push(p)
    admin.client.on('position', invalidPosition)
    guest.client.on('position', invalidPosition)
    await expectCommand(guest, '/tp @s ' + admin.username, /command.unknown.command/)
    await expectCommand(admin, `/tp @a ${guest.username}`, /argument.entity.notfound.player/)
    await expectCommand(admin, `/tp ${guest.username} @p`, /argument.entity.notfound.player/)
    await expectCommand(guest, '/list', /commands.list.players/)
    assert.equal(invalidPackets.length, 0)
    admin.client.off('position', invalidPosition)
    guest.client.off('position', invalidPosition)
    await expectCommand(admin, `/tp ${guest.username} @s`, /commands.teleport.success.entity.single/)
    await until(() => guest.x === senderX, 'Self destination did not resolve to the command issuer')
    await expectCommand(admin, `/tp ${guest.username} ~2 ~ ~ 40 -25`, /commands.teleport.success.location.single/)
    await until(() => guest.x === senderX + 2, 'Second self selector fixture target did not move')
    await expectCommand(admin, `/minecraft:teleport @s ${guest.username}`, /commands.teleport.success.entity.single/)
    await until(() => admin.x === senderX + 2, 'Self mover did not resolve to the command issuer')
    await expectCommand(admin, `/tp ${sourcePos.join(' ')} 40 -25`, /commands.teleport.success.location.single/)
    await until(() => admin.x === senderX, 'Could not restore sender after self selector test')
    await expectCommand(admin, `/tp ${guest.username} @s`, /commands.teleport.success.entity.single/)
    await until(() => guest.x === senderX, 'Could not restore target after self selector test')
    console.log(`PASS ${version}: exact entity teleport supports self in both roles without admitting plural selectors.`)
    await expectCommand(guest, `/rotate ${admin.username} 20 10`, /command.unknown.command/)
    await expectCommand(admin, '/rotate @a 20 10', /Expected one online player or @s/)
    await expectCommand(admin, `/rotate ${guest.username} NaN 10`, /Invalid yaw or pitch/)
    const rotatePrefix = '/rotate '
    await complete(admin, rotatePrefix + '@', rotatePrefix.length, 1, ['@s'])
    const localAnglePackets = []
    const localPositions = []
    const observedHeads = []
    const onLocalAngle = packet => localAnglePackets.push(packet)
    const onLocalPosition = packet => localPositions.push(packet)
    const onHeadAngle = packet => {
      if (packet.entityId === guest.entityId) observedHeads.push(packet.headYaw)
    }
    guest.client.on('player_rotation', onLocalAngle)
    guest.client.on('position', onLocalPosition)
    admin.client.on('entity_head_rotation', onHeadAngle)
    const rotateAnchor = [guest.x, guest.z]
    if (version === '1.16.5') {
      await expectCommand(admin, `/rotate ${guest.username} 90 12`, /Camera-only rotation requires a modern target/)
    } else {
      await expectCommand(admin, `/minecraft:rotate ${guest.username} 450 12`, /commands.rotate.success/)
      await until(() => localAnglePackets.some(p => p.yaw === 90 && p.pitch === 12), 'Absolute camera rotation missing')
      await until(() => observedHeads.includes(64), 'Other player did not see rotated head')
      await expectCommand(admin, `/rotate ${guest.username} ~15 ~5`, /commands.rotate.success/)
      await until(() => localAnglePackets.some(p => p.yaw === 55 && p.pitch === -20),
        'Camera rotation was not anchored to the command source')
      assert.equal(localAnglePackets.length, 2)
      if (version === '1.21.11') {
        assert(localAnglePackets.every(p => p.relativeYaw === false && p.relativePitch === false))
      }
      const selfAngles = []
      const onSelfAngle = packet => selfAngles.push(packet)
      admin.client.on('player_rotation', onSelfAngle)
      await expectCommand(admin, '/rotate @s ~ ~', /commands.rotate.success/)
      await until(() => selfAngles.some(p => p.yaw === 40 && p.pitch === -25), 'Self camera rotation missing')
      admin.client.off('player_rotation', onSelfAngle)
    }
    assert.deepEqual([guest.x, guest.z], rotateAnchor, 'Camera rotation moved the target')
    assert.equal(localPositions.length, 0, 'Camera rotation used position synchronization')
    guest.client.off('player_rotation', onLocalAngle)
    guest.client.off('position', onLocalPosition)
    admin.client.off('entity_head_rotation', onHeadAngle)
    const facingOrigins = [admin, guest].map(c => [c.x, c.y, c.z])
    const facingPrefix = `/rotate ${guest.username} `
    await complete(admin, facingPrefix + 'f', facingPrefix.length, 1, ['facing'])
    if (version === '1.16.5') {
      await expectCommand(admin, facingPrefix + 'facing 0 64 4', /Camera-only rotation requires a modern target/)
      await expectCommand(admin, facingPrefix + 'facing ^4 ^4 ^4', /Camera-only rotation requires a modern target/)
      console.log(`PASS ${version}: local-facing rotation refused for legacy camera`)
    } else {
      await expectCommand(admin, '/tp 0.5 64 0.5 0 0', /commands.teleport.success.location.single/)
      await until(() => admin.x === 0.5 && admin.z === 0.5, 'Facing issuer not at the precise origin')
      await expectCommand(admin, `/tp ${guest.username} 4.5 64 0.5`, /commands.teleport.success.location.single/)
      await until(() => guest.x === 4.5 && guest.z === 0.5, 'Facing target not at the precise origin')
      const facingPackets = []
      const facingTeleports = []
      const onFacingAngle = packet => facingPackets.push(packet)
      const onFacingPosition = packet => facingTeleports.push(packet)
      guest.client.on('player_rotation', onFacingAngle)
      guest.client.on('position', onFacingPosition)
      await expectCommand(guest, `/rotate ${admin.username} facing 0 64 4`, /command.unknown.command/)
      await expectCommand(admin, facingPrefix + 'facing ^ ~ ^1', /without mixing coordinate types/)
      await expectCommand(admin, facingPrefix + 'facing 30000000 64 4', /Coordinates outside the world/)
      await expectCommand(admin, facingPrefix + 'facing 4 64 4', /commands.rotate.success/)
      await until(() => facingPackets.some(p => p.yaw === 0 && p.pitch === 0),
        'Integer X/Z were not centered or target feet did not set pitch')
      await expectCommand(admin, facingPrefix + 'facing ~ ~4 ~', /commands.rotate.success/)
      await until(() => facingPackets.some(p => p.yaw === 90 && p.pitch === -45),
        'Relative facing used the wrong origin or aim anchor')
      await expectCommand(admin, facingPrefix + 'facing ^4 ^4 ^4', /commands.rotate.success/)
      await until(() => facingPackets.some(p => p.yaw === 0 && p.pitch === -45),
        'Local facing used the wrong source axes or target anchor')
      assert.equal(facingPackets.length, 3)
      assert.deepEqual([guest.x, guest.z], [4.5, 0.5])
      assert.equal(facingTeleports.length, 0, 'Facing rotation synchronized position')
      console.log(`PASS ${version}: local-facing source axes, target feet, mixed refusal, no position packet`)
      const faceEntity = facingPrefix + 'facing entity '
      const faceAnchor = faceEntity + admin.username + ' '
      await complete(admin, facingPrefix + 'facing e', (facingPrefix + 'facing ').length, 1, ['entity'])
      await complete(admin, faceEntity + '@', faceEntity.length, 1, ['@s'])
      await complete(admin, faceAnchor + 'e', faceAnchor.length, 1, ['eyes'])
      const lookPackets = []
      const onLook = packet => lookPackets.push(packet)
      guest.client.on('face_player', onLook)
      await expectCommand(admin, faceEntity + '@a', /Expected one online player or @s to face/)
      await expectCommand(admin, faceEntity + 'Absent', /Expected one online player or @s to face/)
      await expectCommand(admin, faceAnchor + 'head', /Expected facing entity anchor feet or eyes/)
      await expectCommand(admin, faceEntity + '@s', /commands.rotate.success/)
      await until(() => lookPackets.length === 1, 'Default feet look-at packet did not arrive')
      await expectCommand(admin, faceAnchor + 'eyes', /commands.rotate.success/)
      await until(() => lookPackets.length === 2, 'Standing eyes look-at packet did not arrive')
      admin.client.write('player_input', { inputs: { shift: true } })
      await expectCommand(admin, faceAnchor + 'eyes', /commands.rotate.success/)
      await until(() => lookPackets.length === 3, 'Crouching eyes look-at packet did not arrive')
      admin.client.write('player_input', { inputs: { shift: false } })
      for (const [j, packet] of lookPackets.entries()) {
        assert.deepEqual([packet.feet_eyes, packet.x, packet.z, packet.isEntity, packet.entityId,
          packet.entity_feet_eyes], [0, 0.5, 0.5, true, admin.entityId, j === 0 ? 0 : 1])
        assert(Math.abs(packet.y - [64, 65.62, 65.27][j]) < 0.001, 'Wrong feet/eyes fallback')
      }
      assert.equal(facingPackets.length, 3, 'Entity facing used numeric rotation instead of native look-at')
      guest.client.off('player_rotation', onFacingAngle)
      assert.equal(facingTeleports.length, 0, 'Entity facing synchronized position')
      assert.deepEqual([guest.x, guest.z], [4.5, 0.5])
      guest.client.off('face_player', onLook)
      guest.client.off('position', onFacingPosition)
    }

    if (version !== '1.16.5') {
      // Later cases require every version's clients to remain in range of a single particle/sound.
      for (const [j, client] of [admin, guest].entries()) {
        const [x, y, z] = facingOrigins[j]
        await expectCommand(admin, `/tp ${client.username} ${x} ${y} ${z}`, /commands.teleport.success.location.single/)
        await until(() => client.x === x && client.y === y && client.z === z, 'Facing fixture did not restore position')
      }
    }

    await complete(guest, '/kick @', 6, 1, [])
    await expectCommand(guest, '/kick @s not-allowed', /command.unknown.command/)
    await expectCommand(admin, '/kick @a not-supported', /argument.entity.notfound.player/)
    const kickSelf = openClient(port, version, `KickSelf${i}`)
    reconnectClients.push(kickSelf)
    await until(() => kickSelf.centerChunkReady, `${version}: self-kick fixture not ready`)
    await complete(kickSelf, '/kick @', 6, 1, ['@s'])
    kickSelf.client.chat('/minecraft:kick @s exact-self-kick-reason')
    await until(() => kickSelf.ended, `${version}: self-kick fixture was not disconnected`)
    assert.match(kickSelf.error ?? '', /exact-self-kick-reason/)
    assert.equal(admin.ended, false)
    assert.equal(guest.ended, false)
    console.log(`PASS ${version}: operator kick @s disconnects only self with the specified reason.`)

    const sessionName = `TagSession${i}`
    const enterTagSession = async () => {
      const session = openClient(port, version, sessionName)
      reconnectClients.push(session)
      await until(() => session.centerChunkReady, `${version}: tag fixture session not ready`)
      return session
    }
    const original = await enterTagSession()
    await expectCommand(admin, `/tag ${sessionName} add before-reconnect`, /Tag added: before-reconnect/)
    original.client.end('tag fixture reconnect')
    await until(() => logs.some(line => line.includes(`${sessionName} left the game`)), 'Original tag session still online')
    await enterTagSession()
    await expectCommand(admin, `/tag ${sessionName} list`, /No tags/)
    await complete(admin, '/defaultgamemode ', 17, 0, ['adventure', 'creative', 'spectator', 'survival'])
    await complete(guest, '/defaultgamemode ', 17, 0, [])
    await expectCommand(guest, '/defaultgamemode adventure', /command.unknown.command/)
    await expectCommand(admin, '/defaultgamemode 2', /\/defaultgamemode/)
    if (!volatile) {
      await expectCommand(admin, '/defaultgamemode adventure', /requires a volatile non-hardcore world/)
    } else {
      const modeEvents = []
      const track = packet => { if (packet.reason === 'change_game_mode') modeEvents.push(packet.gameMode) }
      guest.client.on('game_state_change', track)
      const modeAtNextJoin = async (label, expected) => {
        const session = openClient(port, version, `Mode${label}${i}`)
        reconnectClients.push(session)
        const [packet] = await once(session.client, 'login', { signal: AbortSignal.timeout(6000) })
        assert.equal(version === '1.16.5' ? packet.gameMode : packet.worldState.gamemode,
          version === '1.16.5' ? { adventure: 2, survival: 0 }[expected] : expected)
        await until(() => session.centerChunkReady, 'Default gamemode fixture had no spawn chunk')
        session.client.end('default gamemode fixture')
        await until(() => logs.some(line => line.includes(`${session.username} left the game`)),
          'Default gamemode fixture client is still online')
      }
      await expectCommand(admin, '/minecraft:defaultgamemode adventure', /commands.defaultgamemode.success/)
      await modeAtNextJoin('New', 'adventure')
      await expectCommand(admin, '/defaultgamemode survival', /commands.defaultgamemode.success/)
      await modeAtNextJoin('Reset', 'survival')
      guest.client.off('game_state_change', track)
      assert.deepEqual(modeEvents, [], 'Default changes must not change existing players')
    }
    admin.client.write('held_item_slot', { slotId: 7 })
    const heldReply = await expectCommand(admin, '/data get entity @s SelectedItemSlot', /commands.data.entity.query/)
    assert(/(?:^|[^0-9])7(?:[^0-9]|$)/.test(heldReply), 'Live selected hotbar slot was not reported')
    admin.client.write('held_item_slot', { slotId: 0 })
    server.stdin.write(`deop ${admin.username}\n`)
    await until(() => !/"(whitelist|ban|banlist|pardon|pardon-ip)"/.test(JSON.stringify(admin.tree)), 'Removed operator still sees ACL commands')
    await complete(admin, '/pardon D', 8, 1, [])
    await complete(admin, '/whitelist remove a', 18, 1, [])
    await complete(admin, '/worldborder g', 13, 1, [])
    await complete(admin, '/help se', 6, 2, [])
    await expectCommand(admin, '/help seed', /commands.help.failed/)
    await complete(admin, '/particle s', 10, 1, [])
    await complete(admin, '/playsound block.note_block.harp music @', 39, 1, [])
    await complete(admin, '/stopsound @', 11, 1, [])
    await complete(admin, '/title @', 7, 1, [])
    await complete(admin, '/tellraw @', 9, 1, [])
    await complete(admin, '/diffic', 1, 6, [])
    await expectCommand(admin, '/difficulty', /command.unknown.command/)
    console.log(`PASS ${version}: ACL literals, operator-only offline targets, expiry, privilege revocation, world border, time and difficulty queries, bounded tellraw, online names, UTF-16 ranges, and empty replies.`)
  }
  if (volatile) {
    server.stdin.write('gamerule minecraft:advance_time false\ntime set 6000\n')
    await until(() => clients.every(c => c.times.filter(t => t.daytime === 6000 && !t.ticking).length >= 2),
      'Frozen time did not reach all clients twice')
    for (const client of clients) {
      const positiveAge = client.times.filter(t => t.daytime === 6000 && !t.ticking).slice(-2)
      assert.ok(positiveAge[1].age > positiveAge[0].age, 'Freezing daytime must not stop world age')
    }
    const rejoined = versions.map((version, i) => {
      const client = openClient(port, version, `LateDifficulty${i}`)
      clients.push(client)
      timeEvents(client)
      borderEvents(client)
      client.client.on('difficulty', packet => { client.difficultyAtJoin = packet })
      return client
    })
    await until(() => rejoined.every(c => c.difficultyAtJoin), 'Late joiners did not receive current difficulty')
    for (const client of rejoined) {
      assert.deepEqual(client.difficultyAtJoin, { difficulty: 'normal', difficultyLocked: false })
    }
    console.log('PASS 1.16.5/1.21.4/1.21.11: live difficulty and late join agree.')
    await until(() => rejoined.every(c => c.borderSnapshot), 'Late joiners did not receive current border warnings')
    for (const client of rejoined) {
      assert.deepEqual(client.borderSnapshot, [22, 32])
      assert.equal(client.diameter, 59_999_968)
      assert.deepEqual(client.borderUpdates, [])
    }
    console.log('PASS 1.16.5/1.21.4/1.21.11: dedicated border warning updates and exact late-join snapshot.')
    await until(() => rejoined.every(c => c.times.some(t => t.daytime === 6000 && !t.ticking)),
      'Late joiners did not see frozen daytime')
    const afterDuration = clients.map(c => c.times.length)
    server.stdin.write('time add 3s\n')
    await until(() => clients.every((c, i) => c.times.slice(afterDuration[i]).some(t => t.daytime === 6060 && !t.ticking)),
      'Adding 3 seconds to paused time did not advance exactly 60 ticks')
    const afterThird = clients.map(c => c.times.length)
    server.stdin.write('time add 0.125s\n')
    await until(() => clients.every((c, i) => c.times.slice(afterThird[i]).some(t => t.daytime === 6063 && !t.ticking)),
      'Fractional day-time addition did not round half up')
    console.log('PASS 1.16.5/1.21.4/1.21.11: clock command duration units, exact paused additions, and signed range validation.')
    server.stdin.write('gamerule doDaylightCycle true\n')
    await until(() => clients.every(c => c.times.some(t => t.ticking && t.daytime > 6000 && t.daytime < 6300)),
      'Daytime did not resume after changing the rule')
    console.log('PASS 1.16.5/1.21.4/1.21.11: day-cycle aliases, age growth, manual set, paused join and resume.')
  }
  if (stopSyntax) {
    const stopped = once(server, 'exit', { signal: AbortSignal.timeout(10000) })
    server.stdin.write('stop  \n')
    const [code, signal] = await stopped
    assert.deepEqual([code, signal], [0, null], 'Legitimate stop should exit cleanly')
    assert.ok(logs.some(line => line.includes('commands.stop.stopping')), 'Legitimate stop did not report shutdown')
    console.log('PASS stop-syntax mode=console; exact stop with trailing whitespace exits cleanly.')
  }
} finally {
  for (const c of [...clients, ...reconnectClients]) if (!c.ended) c.client.end('tab test finished')
  if (server?.pid && server.exitCode === null && server.signalCode === null) {
    await new Promise(done => {
      server.once('exit', done)
      server.kill()
    })
  }
  await rm(dir, { recursive: true, force: true })
}
