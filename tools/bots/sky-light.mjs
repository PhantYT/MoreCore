// Confirm skylight gradient and update packets in a private loopback world, for every client protocol.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { lstat, mkdtemp, rm, unlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

// Optional M2 acceptance gate: save a cross-chunk roof with clients still online,
// kill only the fixture process, and verify restored terrain and initial lighting.
const restart = process.env.MC_SKY_LIGHT_RESTART === '1'

const cwd = await mkdtemp(join(tmpdir(), 'mc-local-sky-light-'))
const binary = process.env.MC_SKY_LIGHT_BINARY
  ? resolve(process.env.MC_SKY_LIGHT_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const roofCenter = new Vec3(15, 6, 3)
const roofGround = roofCenter.offset(0, -3, 0)
const points = [-2, -1, 0, 1, 2, 3].map(x => roofCenter.offset(x, -1, 0))
const openSky = [15, 15, 15, 15, 15, 15]
const loneBlock = [15, 15, 14, 15, 15, 15]
const fullRoof = [14, 13, 12, 13, 14, 15]
const openedRoof = [14, 14, 15, 14, 14, 15]
const relevantKeys = ['0,0', '1,0']
const clients = new Set()
let running

function offlineUuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

async function until (ready, message, fail = () => undefined, timeout = 20_000) {
  const end = performance.now() + timeout
  while (performance.now() <= end) {
    const error = fail()
    if (error) throw error
    if (await ready()) return
    await sleep(25)
  }
  throw new Error(message)
}

async function start () {
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
  running = server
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
  await until(() => server.port && server.ready, 'Skylight fixture did not bind', () => serverError(server))
  return server
}

function serverError (server) {
  return server.error ?? (server.done ? new Error('Skylight fixture stopped unexpectedly') : undefined)
}

async function stop (server, graceful = true, abrupt = false) {
  if (!server.done && !server.error) {
    if (graceful) server.proc.stdin.end('stop\n')
    else if (abrupt) assert.equal(server.proc.kill('SIGKILL'), true, 'Could not stop the fixture process')
    else server.proc.kill()
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const status = await server.closed
    if (running === server) running = undefined
    if (graceful) assert.deepEqual(status, { code: 0, signal: null })
    if (abrupt) assert.deepEqual(status, { code: null, signal: 'SIGKILL' })
  } finally {
    clearTimeout(timer)
  }
}

function maskBigInt (mask) {
  if (!Array.isArray(mask)) return BigInt(mask >>> 0) // legacy VarInt
  return mask.reduce((result, word, i) => {
    const n = Array.isArray(word)
      ? (BigInt(word[0]) << 32n) | BigInt(word[1] >>> 0)
      : BigInt(word)
    return result | (BigInt.asUintN(64, n) << BigInt(i * 64))
  }, 0n)
}

function bit (mask, n) {
  return (mask & (1n << BigInt(n))) !== 0n
}

function bitCount (mask) {
  let n = 0
  for (; mask; mask &= mask - 1n) n++
  return n
}

// Legacy encoder emits the chunk's sky layers then block layers, each length-prefixed.
// Decode independently: mineflayer currently ignores legacy empty masks, which can retain stale light.
function oldLayers (bytes, sky, block) {
  let cursor = 0
  const layer = () => {
    let len = 0, shift = 0
    for (;;) {
      assert.ok(shift <= 28 && cursor < bytes.length, 'invalid light array length')
      const b = bytes[cursor++]
      len |= (b & 127) << shift
      if (b < 128) break
      shift += 7
    }
    assert.equal(len, 2048, 'light array must contain 4096 nibbles')
    assert.ok(cursor + len <= bytes.length, 'truncated light array')
    const result = bytes.subarray(cursor, cursor + len)
    cursor += len
    return result
  }
  const values = Array.from({ length: bitCount(sky) }, layer)
  for (let i = 0; i < bitCount(block); i++) layer()
  assert.equal(cursor, bytes.length, 'unexpected bytes after legacy light arrays')
  return values
}

function unpack (p, legacy) {
  const sky = maskBigInt(p.skyLightMask)
  const block = maskBigInt(p.blockLightMask)
  const empty = maskBigInt(p.emptySkyLightMask)
  assert.equal(sky & empty, 0n, 'sky bits cannot be both present and empty')
  const arrays = legacy ? oldLayers(p.data, sky, block) : p.skyLight
  assert.equal(arrays.length, bitCount(sky), 'array count does not match sky mask')
  assert.ok(arrays.every(layer => layer.length === 2048), 'sky light layer has incorrect length')
  return { sky, empty, arrays }
}

function at (record, point, legacy) {
  if (!record) return undefined
  // Minecraft sends a padding section below the world; existing 1.16.5 support is clipped to y>=0.
  const layer = Math.floor(point.y / 16) + (legacy ? 1 : 5)
  if (bit(record.empty, layer)) return 0
  if (!bit(record.sky, layer)) return undefined
  const arrayIndex = bitCount(record.sky & ((1n << BigInt(layer)) - 1n))
  const bytes = record.arrays[arrayIndex]
  const n = ((point.y & 15) << 8) | ((point.z & 15) << 4) | (point.x & 15)
  return (bytes[n >> 1] >>> ((n & 1) * 4)) & 15
}

function keyAt (p) { return `${Math.floor(p.x / 16)},${Math.floor(p.z / 16)}` }
function latestValues (state, snapshot = state.light) {
  return points.map(p => at(snapshot.get(keyAt(p)), p, state.legacy))
}
function targetsEqual (state, expected) {
  return latestValues(state).every((n, i) => n === expected[i])
}

async function joinPlayer (server, version, name) {
  const state = {
    light: new Map(), initial: new Map(), chunks: new Set(), updates: new Map(), legacy: version === '1.16.5',
    error: undefined, ended: false, name, version
  }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.ended = true
    state.error ??= new Error(`${name}: ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked: ${JSON.stringify(reason)}`) })
  const read = (packet, key) => {
    if (!relevantKeys.includes(key)) return
    try {
      const light = unpack(packet, state.legacy)
      state.light.set(key, light)
      // Legacy chunk frames send a separate Update Light immediately before map_chunk.
      // Modern map_chunk supplies the initial lighting directly, even if an update also arrived.
      if ((state.legacy ? !state.chunks.has(key) : packet.x !== undefined) && !state.initial.has(key)) {
        state.initial.set(key, light)
      }
    } catch (error) {
      state.error ??= error
    }
  }
  bot._client.on('map_chunk', p => {
    const key = `${p.x},${p.z}`
    state.chunks.add(key)
    if (!state.legacy) read(p, key)
  })
  bot._client.on('update_light', p => {
    const key = `${p.chunkX},${p.chunkZ}`
    read(p, key)
    state.updates.set(key, (state.updates.get(key) ?? 0) + 1)
  })
  await until(() => state.bot.entity && relevantKeys.every(key => state.chunks.has(key) && state.initial.has(key)),
    `${version} ${name}: initial two chunks and lighting did not arrive`, () => state.error ?? serverError(server))
  return state
}

function baselines (states) {
  return states.map(state => new Map(state.updates))
}

async function expectUpdates (server, states, before, expected, requireUpdated = relevantKeys) {
  try {
    await until(() => states.every((s, i) =>
      requireUpdated.every(key => (s.updates.get(key) ?? 0) > (before[i].get(key) ?? 0)) &&
      targetsEqual(s, expected)), 'Did not receive expected skylight updates',
    () => serverError(server) ?? states.map(s => s.error).find(Boolean))
  } catch (error) {
    const seen = states.map((s, i) => ({
      name: s.name, version: s.version, levels: latestValues(s),
      packets: relevantKeys.map(key => (s.updates.get(key) ?? 0) - (before[i].get(key) ?? 0))
    }))
    throw new Error(`${error.message}; expected ${expected}; saw ${JSON.stringify(seen)}`, { cause: error })
  }
  for (const s of states) {
    assert.deepEqual(latestValues(s), expected, `${s.version} sky light values`)
  }
}

try {
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'morecore.toml'), '[threading]\ntick-threads = 2\n' +
    (restart ? '[world]\npersistent = true\nautosave-interval-seconds = 3600\n' : ''))
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify([{
    name: 'SkyBuilder', uuid: offlineUuid('SkyBuilder'), level: 4, bypassesPlayerLimit: false
  }]))
  let server = await start()
  let watchers = []
  for (const [i, version] of versions.entries()) {
    watchers.push(await joinPlayer(server, version, i === 2 ? 'SkyBuilder' : `SkyWatch${i}`))
  }
  for (const s of watchers) assert.deepEqual(latestValues(s, s.initial), openSky, `${s.version}: initial open sky`)

  let builder = watchers.at(-1).bot
  const stand = new Vec3(15.5, 4, 3.5)
  builder.chat('/tp 15.5 4 3.5')
  await until(() => builder.entity.position.distanceTo(stand) < 0.1 &&
    builder.blockAt(roofGround)?.name === 'grass_block' && builder.blockAt(roofCenter)?.name === 'air',
  'Builder could not reach the roof near the chunk boundary', () => watchers.at(-1).error)
  const Item = prismarineItem(builder.registry)
  await builder.creative.setInventorySlot(36, new Item(builder.registry.itemsByName.stone.id, 64))
  builder.setQuickBarSlot(0)

  async function place (support, face) {
    await builder.placeBlock(builder.blockAt(support), face)
  }

  // Set a roof block without leaving a pillar underneath it, using creative packets.
  // Build its support one block north of the sampling point where the builder is standing.
  const up = new Vec3(0, 1, 0)
  const pillar = roofGround.offset(0, 0, -1)
  await place(pillar, up)
  await place(pillar.offset(0, 1, 0), up)
  await place(pillar.offset(0, 2, 0), up)
  await place(roofCenter.offset(0, 0, -1), new Vec3(0, 0, 1))
  const before = baselines(watchers)
  for (const dy of [3, 2, 1]) {
    await builder.dig(builder.blockAt(pillar.offset(0, dy, 0)))
  }
  await expectUpdates(server, watchers, before, loneBlock, ['0,0'])

  // Extend the roof to five by five, first along x (across the seam at x=16),
  // then in rows to either side. The player's head at y=5.62 remains below it.
  const beforeWiden = baselines(watchers)
  for (const dx of [-1, 1]) {
    const side = new Vec3(dx, 0, 0)
    await place(roofCenter, side)
    await place(roofCenter.offset(dx, 0, 0), side)
  }
  for (const dz of [-1, 1]) {
    const side = new Vec3(0, 0, dz)
    for (let z = 0; z < 2; z++) {
      for (let x = -2; x <= 2; x++) {
        await place(roofCenter.offset(x, 0, z * dz), side)
      }
    }
  }
  await expectUpdates(server, watchers, beforeWiden, fullRoof)

  if (restart) {
    const seen = new Set()
    const checkpointLine = new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('save-all did not acknowledge the roof checkpoint')), 20_000)
      const inspect = line => {
        if (!/Save checkpoint completed: level, player and chunk writes acknowledged/i.test(line)) return
        clearTimeout(timer)
        resolve(line)
      }
      // Subscribe before issuing the command; the regular log ring can rotate
      // while asynchronous checkpoint results are being acknowledged.
      for (const stream of [server.proc.stdout, server.proc.stderr]) {
        const input = createInterface({ input: stream })
        seen.add(input)
        input.on('line', inspect)
      }
    })
    server.proc.stdin.write('save-all\n')
    try {
      await checkpointLine
    } finally {
      for (const input of seen) input.close()
    }
    await stop(server, false, true)
    // Only the dead child above owns this marker inside our private fixture.
    const staleLock = join(cwd, 'morecore-world', '.morecore-session.lock')
    assert.ok((await lstat(staleLock)).isFile())
    await unlink(staleLock)
    server = await start()
    watchers = []
    for (const [i, version] of versions.entries()) {
      watchers.push(await joinPlayer(server, version, i === 2 ? 'SkyBuilder' : `SkyWatch${i}`))
    }
    const restoredRoof = [-2, -1, 0, 1, 2].flatMap(x => [-2, -1, 0, 1, 2].map(z => roofCenter.offset(x, 0, z)))
    for (const state of watchers) {
      await until(() => restoredRoof.every(point => state.bot.blockAt(point)?.name === 'stone'),
        `${state.version}: checkpoint roof blocks were not restored across both chunks`,
        () => state.error ?? serverError(server))
      const initialSky = latestValues(state, state.initial)
      // Disk checkpoints intentionally omit stale light tables. The first
      // chunk packet can contain only the provisional vertical sky, followed
      // by the authoritative, asynchronously recomputed cross-chunk values.
      await until(() => targetsEqual(state, fullRoof),
        `${state.version}: skylight after checkpoint did not converge; initial=${initialSky} last=${latestValues(state)}`,
        () => state.error ?? serverError(server), 10_000)
      if (!initialSky.every((value, i) => value === fullRoof[i])) {
        assert.ok(relevantKeys.some(key => (state.updates.get(key) ?? 0) > 0),
          `${state.version}: provisional light never received a correction packet`)
      }
      console.log(`PASS ${state.version}: checkpoint roof survived SIGKILL; skylight renewed ${initialSky} → ${latestValues(state)}.`)
    }
    builder = watchers.at(-1).bot
    await until(() => builder.entity.position.distanceTo(stand) < 0.1,
      'Builder did not rejoin at the saved position', () => watchers.at(-1).error)
  }

  const late = []
  for (const [i, version] of versions.entries()) {
    const viewer = await joinPlayer(server, version, `SkyLate${i}`)
    assert.deepEqual(latestValues(viewer, viewer.initial), fullRoof, `${version}: initial roof shadow for a new viewer`)
    late.push(viewer)
  }

  const all = [...watchers, ...late]
  const shadow = baselines(all)
  await builder.dig(builder.blockAt(roofCenter))
  await expectUpdates(server, all, shadow, openedRoof)
  for (const version of versions) {
    console.log(`PASS ${version}: open sky, single-block shadow 14, 5×5 roof gradient across the seam, fresh viewer and reopening.`)
  }
  await stop(server)
} catch (error) {
  if (running) console.error(running.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) bot.quit()
  if (running && !running.done) await stop(running, false)
  await rm(cwd, { recursive: true, force: true })
}
