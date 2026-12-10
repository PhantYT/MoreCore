// Exercise paired voxel faces (horizontal light) and vertical slab orientation (skylight)
// using generated terrain and actual wire nibbles on all supported clients.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import nbt from 'prismarine-nbt'
import { deflateSync } from 'node:zlib'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const cwd = await mkdtemp(join(tmpdir(), 'mc-local-face-light-'))
const binary = process.env.MC_FACE_LIGHT_BINARY
  ? resolve(process.env.MC_FACE_LIGHT_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const shafts = [
  { x: 4, z: 4, type: 'bottom', expected: [15, 15, 0] },
  { x: 11, z: 4, type: 'top', expected: [15, 0, 0] }
]
const corridors = [
  { z: 9, type: 'bottom', expected: [14, 13, 12, 11, 10] },
  { z: 13, type: 'top', expected: [14, 13, 12, 0, 0] }
]
const clients = new Set()
let running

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
  await until(() => server.port && server.ready, 'Face light fixture did not bind', () => serverError(server))
  return server
}

function serverError (server) {
  return server.error ?? (server.done ? new Error('Face light fixture stopped unexpectedly') : undefined)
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
  const skyArrays = Array.from({ length: bitCount(sky) }, layer)
  const blockArrays = Array.from({ length: bitCount(block) }, layer)
  assert.equal(cursor, bytes.length, 'unexpected bytes after legacy light arrays')
  return [skyArrays, blockArrays]
}

function unpack (p, legacy) {
  const sky = maskBigInt(p.skyLightMask)
  const block = maskBigInt(p.blockLightMask)
  const arrays = legacy ? oldLayers(p.data, sky, block) : [p.skyLight, p.blockLight]
  return [sky, block].map((mask, i) => {
    const empty = maskBigInt(i === 0 ? p.emptySkyLightMask : p.emptyBlockLightMask)
    assert.equal(mask & empty, 0n, 'light bits cannot be both present and empty')
    assert.equal(arrays[i].length, bitCount(mask), 'array count does not match mask')
    assert.ok(arrays[i].every(layer => layer.length === 2048), 'light layer has incorrect length')
    return { mask, empty, arrays: arrays[i] }
  })
}

function at (record, point, legacy) {
  if (!record) return undefined
  // Minecraft sends a padding section below the world; existing 1.16.5 support is clipped to y>=0.
  const layer = Math.floor(point.y / 16) + (legacy ? 1 : 5)
  if (bit(record.empty, layer)) return 0
  if (!bit(record.mask, layer)) return undefined
  const arrayIndex = bitCount(record.mask & ((1n << BigInt(layer)) - 1n))
  const bytes = record.arrays[arrayIndex]
  const n = ((point.y & 15) << 8) | ((point.z & 15) << 4) | (point.x & 15)
  return (bytes[n >> 1] >>> ((n & 1) * 4)) & 15
}

// Two open vertical chimneys, plus two separately sealed one-cell-wide torch corridors.
async function seedTerrain () {
  const blockAt = new Uint8Array(4096)
  blockAt.fill(1, 3 * 256, 4 * 256)
  const set = (x, y, z, value) => { blockAt[y * 256 + z * 16 + x] = value }
  for (const [i, { x, z }] of shafts.entries()) {
    for (let dy = 4; dy <= 7; dy++) {
      for (let dz = -1; dz <= 1; dz++) {
        for (let dx = -1; dx <= 1; dx++) {
          if (dx !== 0 || dz !== 0) set(x + dx, dy, z + dz, 2)
        }
      }
    }
    set(x, 6, z, 3 + i)
  }
  for (const [i, { z }] of corridors.entries()) {
    for (let x = 2; x <= 8; x++) {
      for (let y = 4; y <= 6; y++) {
        for (let dz = -1; dz <= 1; dz++) {
          if (x === 2 || x === 8 || y !== 5 || dz !== 0) set(x, y, z + dz, 2)
        }
      }
    }
    set(3, 5, z, 5) // torch, emission 14
    set(5, 5, z, 3) // bottom slab in both
    set(6, 5, z, 3 + i) // bottom continues; complementary top seals the cross-section
  }
  const palette = [
    { Name: nbt.string('minecraft:air') },
    { Name: nbt.string('minecraft:grass_block'), Properties: nbt.comp({ snowy: nbt.string('false') }) },
    { Name: nbt.string('minecraft:stone') },
    ...['bottom', 'top'].map(type => ({
      Name: nbt.string('minecraft:oak_slab'),
      Properties: nbt.comp({ type: nbt.string(type), waterlogged: nbt.string('false') })
    })),
    { Name: nbt.string('minecraft:torch') }
  ]
  const words = []
  for (let i = 0; i < blockAt.length; i += 16) {
    // At four bits per index each 64-bit tag packs exactly 16 entries, least significant first.
    let hi = 0, lo = 0
    for (let j = 0; j < 8; j++) {
      lo |= blockAt[i + j] << (j * 4)
      hi |= blockAt[i + 8 + j] << (j * 4)
    }
    words.push([hi, lo])
  }
  const payload = deflateSync(nbt.writeUncompressed(nbt.comp({
    DataVersion: nbt.int(4671),
    xPos: nbt.int(0),
    yPos: nbt.int(-4),
    zPos: nbt.int(0),
    Status: nbt.string('minecraft:full'),
    sections: nbt.list(nbt.comp([{
      Y: nbt.byte(0),
      block_states: nbt.comp({ palette: nbt.list(nbt.comp(palette)), data: nbt.longArray(words) })
    }]))
  })))
  // Anvil region (0,0): one location entry at offset zero, header occupies two sectors.
  const sectors = Math.ceil((payload.length + 5) / 4096)
  const region = Buffer.alloc((2 + sectors) * 4096)
  region.writeUInt32BE((2 << 8) | sectors, 0)
  region.writeUInt32BE(payload.length + 1, 8192)
  region[8196] = 2 // zlib
  payload.copy(region, 8197)
  const path = join(cwd, 'morecore-world', 'region')
  await mkdir(path, { recursive: true })
  await writeFile(join(path, 'r.0.0.mca'), region, { flag: 'wx' })
}

async function check (server, version, i) {
  const legacy = version === '1.16.5'
  let lights, initial, gotChunk, failed
  const bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: `Faces${i}`, auth: 'offline',
    logErrors: false, hideErrors: true
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    failed ??= new Error(`${version} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { failed = error })
  bot.on('kicked', reason => { failed = new Error(`Kicked: ${JSON.stringify(reason)}`) })
  const read = (p, isInitial) => {
    try {
      lights = unpack(p, legacy)
      if (isInitial) initial = lights
    } catch (error) { failed ??= error }
  }
  bot._client.on('map_chunk', p => {
    if (p.x !== 0 || p.z !== 0) return
    gotChunk = true
    if (!legacy) read(p, true)
  })
  // In legacy the initial light arrives separately, immediately before map_chunk.
  bot._client.on('update_light', p => {
    if (p.chunkX === 0 && p.chunkZ === 0) read(p, legacy && !gotChunk)
  })
  await until(() => gotChunk && initial && bot.blockAt(new Vec3(4, 6, 4)),
    `${version}: missing fixture chunk or its initial lighting`, () => failed ?? serverError(server))
  const assertSlab = (x, y, z, type) => {
    const slab = bot.blockAt(new Vec3(x, y, z))
    assert.equal(slab.name, 'oak_slab', `${version}: loaded terrain fixture`)
    assert.equal(slab.getProperties().type, type, `${version}: exact slab type survived storage and protocol`)
  }
  for (const { x, z, type } of shafts) assertSlab(x, 6, z, type)
  for (const { z, type } of corridors) {
    assert.equal(bot.blockAt(new Vec3(3, 5, z)).name, 'torch')
    assertSlab(5, 5, z, 'bottom')
    assertSlab(6, 5, z, type)
  }

  const atShaft = (record, { x, z }) => [7, 6, 5].map(y => at(record[0], new Vec3(x, y, z), legacy))
  const atCorridor = (record, { z }) => [3, 4, 5, 6, 7].map(x => at(record[1], new Vec3(x, 5, z), legacy))
  const observe = () => ({
    sky: shafts.map(test => atShaft(lights, test)),
    torch: corridors.map(test => atCorridor(lights, test))
  })
  // No lateral opening below the roof. The direct result must already distinguish orientation.
  assert.deepEqual(shafts.map(test => atShaft(initial, test)), shafts.map(c => c.expected),
    `${version}: direct skylight in the two slab chimneys`)
  const expected = JSON.stringify({ sky: shafts.map(c => c.expected), torch: corridors.map(c => c.expected) })
  try {
    await until(() => JSON.stringify(observe()) === expected,
      `${version}: incorrect final skylight or block light`, () => failed ?? serverError(server))
  } catch (error) {
    throw new Error(`${error.message}; observed ${JSON.stringify(observe())}; expected ${expected}`, { cause: error })
  }
  return observe()
}

try {
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'morecore.toml'), '[threading]\ntick-threads = 2\n[world]\npersistent = true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2', ''
  ].join('\n'))
  // Initialize the ordinary ownership marker and level metadata with the real executable.
  await stop(await start())
  await seedTerrain()
  const server = await start()
  const results = await Promise.all(versions.map((version, i) => check(server, version, i)))
  for (const [i, version] of versions.entries()) {
    const { sky, torch } = results[i]
    console.log(`PASS ${version}: bottom/top shafts ${sky[0]} vs ${sky[1]}; matched/complementary corridors ${torch[0]} vs ${torch[1]}.`)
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
