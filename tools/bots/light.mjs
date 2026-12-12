// Confirm actual Block Light wire data in a private loopback world, for every client protocol.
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
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const cwd = await mkdtemp(join(tmpdir(), 'mc-local-light-'))
const binary = process.env.MC_LIGHT_BINARY
  ? resolve(process.env.MC_LIGHT_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const restart = process.env.MC_LIGHT_RESTART === '1'
const source = new Vec3(15, 4, 0)
const sourceGround = source.offset(0, -1, 0)
const points = [source.offset(-1, 0, 0), source, source.offset(1, 0, 0), source.offset(2, 0, 0)]
const expectedLevels = [14, 15, 14, 13]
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
  await until(() => server.port && server.ready, 'Light fixture did not bind', () => serverError(server))
  return server
}

function serverError (server) {
  return server.error ?? (server.done ? new Error('Light fixture stopped unexpectedly') : undefined)
}

async function stop (server, graceful = true) {
  if (!server.done && !server.error) {
    if (graceful) server.proc.stdin.end('stop\n')
    else server.proc.kill()
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const status = await server.closed
    if (running === server) running = undefined
    if (graceful) assert.deepEqual(status, { code: 0, signal: null })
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
  for (let i = 0; i < bitCount(sky); i++) layer()
  const values = Array.from({ length: bitCount(block) }, layer)
  assert.equal(cursor, bytes.length, 'unexpected bytes after legacy light arrays')
  return values
}

function unpack (p, legacy) {
  const sky = maskBigInt(p.skyLightMask)
  const block = maskBigInt(p.blockLightMask)
  const empty = maskBigInt(p.emptyBlockLightMask)
  assert.equal(block & empty, 0n, 'block bits cannot be both present and empty')
  const arrays = legacy ? oldLayers(p.data, sky, block) : p.blockLight
  assert.equal(arrays.length, bitCount(block), 'array count does not match block mask')
  assert.ok(arrays.every(layer => layer.length === 2048), 'block light layer has incorrect length')
  return { block, empty, arrays }
}

function at (record, point, legacy) {
  if (!record) return undefined
  // Minecraft sends a padding section below the world; existing 1.16.5 support is clipped to y>=0.
  const layer = Math.floor(point.y / 16) + (legacy ? 1 : 5)
  if (bit(record.empty, layer)) return 0
  if (!bit(record.block, layer)) return undefined
  const arrayIndex = bitCount(record.block & ((1n << BigInt(layer)) - 1n))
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

async function expectUpdates (server, states, before, expected) {
  try {
    await until(() => states.every((s, i) =>
      relevantKeys.every(key => (s.updates.get(key) ?? 0) > (before[i].get(key) ?? 0)) &&
      targetsEqual(s, expected)), 'Did not receive expected block light in both update packets',
    () => serverError(server) ?? states.map(s => s.error).find(Boolean))
  } catch (error) {
    const seen = states.map((s, i) => ({
      name: s.name, version: s.version, levels: latestValues(s),
      packets: relevantKeys.map(key => (s.updates.get(key) ?? 0) - (before[i].get(key) ?? 0))
    }))
    throw new Error(`${error.message}; expected ${expected}; saw ${JSON.stringify(seen)}`, { cause: error })
  }
  for (const s of states) {
    assert.deepEqual(latestValues(s), expected, `${s.version} block light values`)
  }
}

try {
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'morecore.toml'), '[threading]\ntick-threads = 2\n' + (restart ? '[world]\npersistent = true\n' : ''))
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify([{
    name: 'LightBuilder', uuid: offlineUuid('LightBuilder'), level: 4, bypassesPlayerLimit: false
  }]))
  let server = await start()
  let watchers = []
  for (const [i, version] of versions.entries()) {
    watchers.push(await joinPlayer(server, version, i === 2 ? 'LightBuilder' : `LightWatch${i}`))
  }
  for (const s of watchers) assert.deepEqual(latestValues(s, s.initial), [0, 0, 0, 0], `${s.version}: initial block light`)

  let builder = watchers.at(-1).bot
  builder.chat('/tp 15.5 4 -2.5')
  await until(() => builder.entity.position.distanceTo(new Vec3(15.5, 4, -2.5)) < 0.1 &&
    builder.blockAt(sourceGround)?.name === 'grass_block' && builder.blockAt(source)?.name === 'air',
  'Builder could not reach the block near the chunk boundary', () => watchers.at(-1).error)
  const before = baselines(watchers)
  const Item = prismarineItem(builder.registry)
  await builder.creative.setInventorySlot(36, new Item(builder.registry.itemsByName.glowstone.id, 1))
  builder.setQuickBarSlot(0)
  await builder.placeBlock(builder.blockAt(sourceGround), new Vec3(0, 1, 0))
  await expectUpdates(server, watchers, before, expectedLevels)

  if (restart) {
    // Reopen the real Anvil save; the original process, clients, and lighting cache are gone.
    await stop(server)
    server = await start()
    watchers = await Promise.all(versions.map((version, i) =>
      joinPlayer(server, version, i === 2 ? 'LightBuilder' : `LightWatch${i}`)))
    await until(() => watchers.every(s => s.bot.blockAt(source)?.name === 'glowstone' &&
      targetsEqual(s, expectedLevels)), 'Persisted emitter or neighboring block light did not recover',
    () => serverError(server) ?? watchers.map(s => s.error).find(Boolean))
    for (const s of watchers) {
      console.log(`PASS ${s.version} restart: initial [${latestValues(s, s.initial)}], converged [${latestValues(s)}].`)
    }
    builder = watchers.at(-1).bot
  }

  const late = []
  for (const [i, version] of versions.entries()) {
    const viewer = await joinPlayer(server, version, `LightLate${i}`)
    assert.deepEqual(latestValues(viewer, viewer.initial), expectedLevels, `${version}: initial lighting for a new viewer`)
    late.push(viewer)
  }

  const all = [...watchers, ...late]
  const lit = baselines(all)
  await builder.dig(builder.blockAt(source))
  await expectUpdates(server, all, lit, [0, 0, 0, 0])
  for (const version of versions) {
    console.log(`PASS ${version}: initial darkness, live 14/15/14/13 across two chunks, lit initial join and darkness after removal.`)
  }
  await stop(server)
  if (restart) {
    server = await start()
    const clean = await Promise.all(versions.map((version, i) => joinPlayer(server, version, `LightClean${i}`)))
    for (const s of clean) {
      assert.equal(s.bot.blockAt(source)?.name, 'air', 'Removed saved emitter returned')
      assert.deepEqual(latestValues(s, s.initial), [0, 0, 0, 0], 'Ghost light returned in initial packets')
    }
    await stop(server)
    console.log('PASS second restart: all three clients receive air and no ghost light on either side of the border.')
  }
} catch (error) {
  if (running) console.error(running.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) bot.quit()
  if (running && !running.done) await stop(running, false)
  await rm(cwd, { recursive: true, force: true })
}
