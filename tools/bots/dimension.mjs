// Join Nether and End server fixtures using actual clients on all supported protocols.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import mcData from 'minecraft-data'
import nbt from 'prismarine-nbt'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-dimension-'))
const binary = process.env.MC_DIMENSION_BINARY
  ? resolve(process.env.MC_DIMENSION_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const cases = [
  { config: 'nether', id: 'minecraft:the_nether', ground: 'netherrack', biome: 'nether_wastes' },
  { config: 'end', id: 'minecraft:the_end', ground: 'end_stone', biome: 'the_end' }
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

function launch (cwd) {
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
  return server
}

async function start (cwd) {
  const server = launch(cwd)
  await until(() => server.port && server.ready, 'Dimension fixture did not bind', () => serverError(server))
  return server
}

function serverError (server) {
  return server.error ?? (server.done ? new Error('Dimension fixture stopped unexpectedly') : undefined)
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

function at (record, point) {
  if (!record) return undefined
  // All tested dimension types have minimum Y=0, plus the single padding light layer.
  const layer = Math.floor(point.y / 16) + 1
  if (bit(record.empty, layer)) return 0
  if (!bit(record.block, layer)) return undefined
  const arrayIndex = bitCount(record.block & ((1n << BigInt(layer)) - 1n))
  const bytes = record.arrays[arrayIndex]
  const n = ((point.y & 15) << 8) | ((point.z & 15) << 4) | (point.x & 15)
  return (bytes[n >> 1] >>> ((n & 1) * 4)) & 15
}

async function fixture (label, dimension, persistent = false) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'morecore.toml'),
    `[threading]\ntick-threads = 2\n[world]\ndimension = "${dimension}"\npersistent = ${persistent}\n`)
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  return cwd
}

function keyAt (p) { return `${Math.floor(p.x / 16)},${Math.floor(p.z / 16)}` }

async function joinPlayer (server, test, version, i) {
  const legacy = version === '1.16.5'
  // End gained skylight with the 1.21.11 registry; legacy/1.21.4 End remains dark.
  const hasSky = test.config === 'end' && version === '1.21.11'
  const state = { version, hasSky, error: undefined, packets: [], dims: [], light: new Map(), chunks: new Map() }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: `Dimension${i}`, auth: 'offline',
    logErrors: false, hideErrors: true
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${version} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked: ${JSON.stringify(reason)}`) })
  bot._client.on('registry_data', p => {
    if (p.id === 'minecraft:dimension_type') state.dims = p.entries
  })
  bot._client.once('login', p => { state.login = p })
  function checkLight (p, key) {
    try {
      const sky = maskBigInt(p.skyLightMask)
      const block = maskBigInt(p.blockLightMask)
      const emptySky = maskBigInt(p.emptySkyLightMask)
      const emptyBlock = maskBigInt(p.emptyBlockLightMask)
      // Sixteen 16-block sections plus the two padding light layers.
      assert.equal((sky | block | emptySky | emptyBlock) >> 18n, 0n, `${version}: light bits outside 0..255 world`)
      assert.equal(sky !== 0n, hasSky, `${version}: unexpected skylight for dimension`)
      if (!hasSky) assert.equal(emptySky, 0n, `${version}: unexpected empty skylight mask`)
      if (!legacy) {
        assert.equal(p.skyLight.length, bitCount(sky), `${version}: unexpected raw sky payload`)
        if (hasSky) assert.ok(p.skyLight.some(layer => layer.includes(255)), 'End must emit full open sky')
      }
      state.light.set(key, unpack(p, legacy))
      state.packets.push(key)
    } catch (error) {
      state.error ??= error
    }
  }
  bot._client.on('map_chunk', p => {
    const key = `${p.x},${p.z}`
    state.chunks.set(key, p)
    if (!legacy) checkLight(p, key)
  })
  bot._client.on('update_light', p => checkLight(p, `${p.chunkX},${p.chunkZ}`))
  await until(() => {
    if (!state.login || !bot.entity) return false
    const spot = bot.entity.position.floored()
    // Both the spawn and the neighboring build spot must already have been delivered.
    const build = spot.offset(2, 0, 0)
    return [spot, build].every(p => state.light.has(keyAt(p)) && state.chunks.has(keyAt(p)) &&
      bot.blockAt(p.offset(0, -1, 0))?.name !== undefined)
  }, `${version}: login, terrain or lighting did not arrive`, () => state.error ?? serverError(server))

  assert.ok(state.login.worldNames.includes(test.id), `${version}: dimension name was not offered`)
  assert.equal(legacy ? state.login.worldName : state.login.worldState.name, test.id, `${version}: joined wrong world`)
  let dimension
  if (legacy) {
    dimension = nbt.simplify(state.login.dimension)
    assert.equal(dimension.effects, test.id, 'legacy dimension uses the wrong dimension effects')
  } else {
    const entry = state.dims[state.login.worldState.dimension]
    assert.equal(entry?.key, test.id, `${version}: wrong dimension type registry index`)
    dimension = nbt.simplify(entry.value)
  }
  assert.equal(dimension.min_y ?? (legacy ? 0 : undefined), 0, `${version}: minimum Y`)
  assert.equal(dimension.height ?? (legacy ? 256 : undefined), 256, `${version}: available world height`)
  assert.equal(Number(dimension.has_skylight), Number(hasSky), `${version}: wrong dimension skylight flag`)
  const spot = bot.entity.position.floored()
  const ground = bot.blockAt(spot.offset(0, -1, 0))
  assert.equal(ground.name, test.ground, `${version}: incorrect flat terrain at spawn`)
  const nativeBiome = mcData(version).biomesByName[test.biome].id
  if (legacy) {
    // Prismarine's block Biome object may not carry 1.16 named entries; check wire IDs.
    const wire = state.chunks.get(keyAt(spot)).biomes
    assert.ok(wire.length > 0)
    assert.deepEqual([...new Set(wire)], [nativeBiome], `${version}: incorrect biome IDs at spawn`)
  } else {
    const column = bot.world.getColumnAt(spot)
    const atGround = new Vec3(spot.x & 15, spot.y - 1, spot.z & 15)
    assert.equal(column.getBiome(atGround), nativeBiome, `${version}: incorrect biome ID at spawn`)
  }
  assert.equal(at(state.light.get(keyAt(spot)), spot), 0, `${version}: initial block light`)
  return state
}

async function check (test) {
  const cwd = await fixture(test.config, test.config)
  const server = await start(cwd)
  const states = await Promise.all(versions.map((v, i) => joinPlayer(server, test, v, i)))
  const builder = states.at(-1).bot
  const source = builder.entity.position.floored().offset(2, 0, 0)
  assert.equal(builder.blockAt(source)?.name, 'air')
  const item = prismarineItem(builder.registry)
  await builder.creative.setInventorySlot(36, new item(builder.registry.itemsByName.glowstone.id, 1))
  builder.setQuickBarSlot(0)
  const counts = states.map(s => s.packets.length)
  await builder.placeBlock(builder.blockAt(source.offset(0, -1, 0)), new Vec3(0, 1, 0))
  await until(() => states.every((s, i) => s.packets.length > counts[i] &&
    at(s.light.get(keyAt(source)), source) === 15), 'Glowstone did not light the dark dimension',
    () => states.map(s => s.error).find(Boolean) ?? serverError(server))
  await stop(server)
  for (const { version, hasSky } of states) {
    console.log(`PASS ${version} ${test.id}: correct world, 0..255, ${test.ground}/${test.biome}, ${hasSky ? 'actual skylight' : 'no skylight'}, dynamic glowstone light 15.`)
  }
}

async function rejectsPersistent (test) {
  const cwd = await fixture(`persistent-${test.config}`, test.config, true)
  const existing = join(cwd, 'morecore-world')
  const sentinel = Buffer.from('Existing unrelated world fixture; keep unchanged.\n')
  await mkdir(existing)
  await writeFile(join(existing, 'sentinel'), sentinel)
  const server = launch(cwd)
  await until(() => server.done, `${test.config} with persistent=true did not reject startup`, () => server.error)
  assert.notEqual((await server.closed).code, 0, 'Unsupported persistent dimension must fail startup')
  assert.equal(server.port, undefined, 'Invalid configuration must not start listening')
  assert.match(server.lines.join('\n'), /persistent|persistence/i)
  assert.match(server.lines.join('\n'), /overworld/i)
  assert.deepEqual(await readdir(existing), ['sentinel'])
  assert.deepEqual(await readFile(join(existing, 'sentinel')), sentinel)
  running = undefined
  console.log(`PASS persistent ${test.config} rejected without touching an existing world.`)
}

try {
  for (const test of cases) await check(test)
  for (const test of cases) await rejectsPersistent(test)
} catch (error) {
  if (running) console.error(running.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (running && !running.done) await stop(running, false)
  await rm(root, { recursive: true, force: true })
}
