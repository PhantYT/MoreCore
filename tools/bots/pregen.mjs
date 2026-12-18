// Exercise MoreCore's persisted pregeneration command in isolated loopback fixtures.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { createHash } from 'node:crypto'
import nbt from 'prismarine-nbt'
import { gunzipSync, inflateSync } from 'node:zlib'
import { openClient } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-pregen-'))
const binary = process.env.MC_PREGEN_BINARY
  ? resolve(process.env.MC_PREGEN_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const world = 'morecore-world'
const overlap = process.env.MC_PREGEN_OVERLAP === '1'
const dimensionalCancel = process.env.MC_PREGEN_DIMENSIONAL_CANCEL === '1'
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

async function start (cwd) {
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
      const port = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && port) server.port = Number(port[1])
      if (line.includes('Done (')) server.ready = true
    })
  }
  await until(() => server.port && server.ready, 'Pregen fixture did not bind', () => serverError(server))
  return server
}

function serverError (server) {
  return server.error ?? (server.done ? new Error('Pregen fixture stopped unexpectedly') : undefined)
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

async function fixture (label, persistent = true) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n' + (persistent ? '[world]\npersistent = true\n' : ''))
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2', ''
  ].join('\n'))
  return cwd
}

function command (server, text) {
  const index = server.lines.length
  server.proc.stdin.write(`${text}\n`)
  return index
}

async function lineAfter (server, index, wanted) {
  let found
  try {
    await until(() => (found = server.lines.slice(index).find(line => wanted.test(line))),
      `No response matching ${wanted}`, () => serverError(server))
    return found
  } catch (error) {
    throw new Error(`${error.message}; recent logs: ${server.lines.slice(-15).join(' | ')}`, { cause: error })
  }
}

function hash (bytes) {
  return createHash('sha256').update(bytes).digest('hex')
}

async function terrain (cwd, inspect, path = join(world, 'region')) {
  const regionDir = join(cwd, path)
  let files
  try { files = await readdir(regionDir) } catch (error) {
    if (error.code === 'ENOENT') return { digest: {}, positions: [] }
    throw error
  }
  const positions = []
  const digest = {}
  for (const name of files.sort()) {
    const file = /^r\.(-?\d+)\.(-?\d+)\.mca$/.exec(name)
    if (!file) continue
    const bytes = await readFile(join(regionDir, name))
    digest[name] = hash(bytes)
    assert.ok(bytes.length >= 8192, `${name}: Anvil header truncated`)
    for (let i = 0; i < 1024; i++) {
      const location = bytes.readUInt32BE(i * 4)
      if (!location) continue
      const offset = (location >>> 8) * 4096
      const size = (location & 255) * 4096
      assert.ok(offset >= 8192 && size >= 4096 && offset + size <= bytes.length, `${name}: invalid sectors`)
      const len = bytes.readUInt32BE(offset)
      assert.ok(len > 1 && len + 4 <= size, `${name}: invalid chunk length`)
      const marker = bytes[offset + 4]
      const raw = bytes.subarray(offset + 5, offset + 4 + len)
      const payload = marker === 1 ? gunzipSync(raw) : marker === 2 ? inflateSync(raw) : raw
      assert.ok([1, 2, 3].includes(marker), `${name}: unknown compression scheme`)
      const chunk = nbt.simplify(nbt.parseUncompressed(payload))
      const x = Number(file[1]) * 32 + (i % 32)
      const z = Number(file[2]) * 32 + Math.floor(i / 32)
      assert.equal(chunk.xPos, x)
      assert.equal(chunk.zPos, z)
      assert.match(chunk.Status, /^(minecraft:)?full$/)
      assert.ok(chunk.sections.length > 0, 'Generated flat chunk is empty')
      positions.push(`${x},${z}`)
      inspect?.({
        x, z, chunk, location,
        timestamp: bytes.readUInt32BE(4096 + i * 4),
        recordHash: hash(bytes.subarray(offset, offset + 4 + len))
      })
    }
  }
  return { digest, positions: positions.sort() }
}

function totals (line, created, existing, skipped) {
  for (const [label, expected] of Object.entries({ created, existing, skipped })) {
    assert.match(line, new RegExp(`\\b${label}\\s*[:=]?\\s*${expected}\\b`, 'i'))
  }
}

// Read the exact block index using Java's unsigned least-significant-first
// section palette packing. Minecraft 1.21.11 entries never straddle a long.
function blockFromRecord (chunk, x, y, z) {
  const section = chunk.sections.find(entry => entry.Y === Math.floor(y / 16))
  const states = section?.block_states
  assert.ok(states?.palette.length, 'Block section has no palette')
  if (states.palette.length === 1) return states.palette[0].Name
  const bits = Math.max(4, Math.ceil(Math.log2(states.palette.length)))
  const valuesPerLong = Math.floor(64 / bits)
  const cell = ((y & 15) << 8) | ((z & 15) << 4) | (x & 15)
  const raw = states.data[Math.floor(cell / valuesPerLong)]
  const word = typeof raw === 'bigint'
    ? BigInt.asUintN(64, raw)
    : (BigInt(raw[0] >>> 0) << 32n) | BigInt(raw[1] >>> 0)
  const index = Number((word >> BigInt((cell % valuesPerLong) * bits)) & ((1n << BigInt(bits)) - 1n))
  assert.ok(index < states.palette.length, 'Block palette index is out of bounds')
  return states.palette[index].Name
}

async function verifyAudit () {
  const cwd = await fixture('audit')
  const s = await start(cwd)
  await lineAfter(s, command(s, 'morecore pregen at -32 63 1'), /Pregen complete/i)
  const before = await terrain(cwd)
  assert.equal(before.positions.length, 9)
  const line = await lineAfter(s, command(s, 'morecore pregen audit at -31 63 1'), /Pregen audit complete/i)
  assert.match(line, /missing 3, existing 6, pending 0, selected 9\/9/)
  await lineAfter(s, command(s, 'morecore pregen status'), /Pregen audit complete/i)
  await stop(s)
  assert.deepEqual(await terrain(cwd), before)
  console.log('PASS pregen audit: exact saved and missing counts without writing terrain.')
}

async function verifyExplicitCenter () {
  const cwd = await fixture('explicit-center')
  let s = await start(cwd)
  await lineAfter(s, command(s, 'morecore pregen at 1874999 0 1'), /Pregen square would cross/)
  assert.deepEqual(await terrain(cwd), { positions: [], digest: {} })
  const completed = await lineAfter(s, command(s, 'morecore pregen at -32 63 1'), /Pregen complete/i)
  totals(completed, 9, 0, 0)
  await stop(s)
  const expected = [-33, -32, -31].flatMap(x => [62, 63, 64].map(z => `${x},${z}`)).sort()
  const before = await terrain(cwd)
  assert.deepEqual(before.positions, expected)
  s = await start(cwd)
  const repeated = await lineAfter(s, command(s, 'morecore pregen at -32 63 1'), /Pregen complete/i)
  totals(repeated, 0, 9, 0)
  await stop(s)
  assert.deepEqual(await terrain(cwd), before)
  console.log('PASS explicit pregen center: nine selected Anvil slots, repeat unchanged, out-of-range refused.')
}

async function verifyOverlap () {
  const cwd = await fixture('overlap')
  const s = await start(cwd)
  const response = await lineAfter(s, command(s, 'morecore pregen 1'), /Pregen complete/i)
  totals(response, 9, 0, 0)
  const observer = openClient(s.port, '1.21.11', 'PregenOverlap')
  clients.add(observer.client)
  await until(() => observer.centerChunkReady, 'Center chunk was not loaded before live edit',
    () => observer.error && new Error(observer.error))
  await lineAfter(s, command(s, 'setblock 4 6 4 glass'), /commands\.setblock\.success 4 6 4/)
  await lineAfter(s, command(s, 'save-all'), /Save checkpoint completed: level, player and chunk writes acknowledged/i)
  // Stop before looking at the stable checkpoint; the second run has no viewers.
  await stop(s)

  const before = new Map()
  const original = await terrain(cwd, ({ x, z, chunk, ...identity }) => {
    before.set(`${x},${z}`, identity)
    if (x === 0 && z === 0) {
      assert.equal(blockFromRecord(chunk, 4, 6, 4), 'minecraft:glass')
      assert.equal(blockFromRecord(chunk, 5, 6, 4), 'minecraft:air')
    }
  })
  const expected = radius => Array.from({ length: radius * 2 + 1 }, (_, x) => x - radius)
    .flatMap(x => Array.from({ length: radius * 2 + 1 }, (_, z) => `${x},${z - radius}`)).sort()
  assert.deepEqual(original.positions, expected(1), 'Operator edit must not write viewed but unchanged chunks')

  const second = await start(cwd)
  const expanded = await lineAfter(second, command(second, 'morecore pregen 2'), /Pregen complete/i)
  totals(expanded, 16, 9, 0)
  const checked = new Set()
  const written = await terrain(cwd, ({ x, z, chunk, ...identity }) => {
    const key = `${x},${z}`
    if (before.has(key)) {
      assert.deepEqual(identity, before.get(key), `Overlap changed saved slot ${key}: sector/timestamp/record bytes`)
      checked.add(key)
    }
    if (x === 0 && z === 0) {
      assert.equal(blockFromRecord(chunk, 4, 6, 4), 'minecraft:glass')
      assert.equal(blockFromRecord(chunk, 5, 6, 4), 'minecraft:air')
    }
    if (x === 2 && z === -2) assert.equal(blockFromRecord(chunk, 4, 6, 4), 'minecraft:air')
  })
  assert.equal(checked.size, 9)
  assert.deepEqual(written.positions, expected(2), 'Larger pregen wrote the wrong square')
  const replay = await lineAfter(second, command(second, 'morecore pregen 2'), /Pregen complete/i)
  totals(replay, 0, 25, 0)
  assert.deepEqual(await terrain(cwd), written, 'Repeating radius 2 changed physical region bytes')
  await stop(second)
  console.log('PASS checkpointed operator edit survives larger pregen after restart: 16 new, 9 unchanged Anvil slots, repeat byte-identical.')
}

async function verifyAlreadyViewed () {
  const cwd = await fixture('already-viewed')
  const s = await start(cwd)
  const viewer = openClient(s.port, '1.21.11', 'PregenViewed')
  clients.add(viewer.client)
  await until(() => viewer.centerChunkReady, 'Center chunk was not loaded before pregen',
    () => viewer.error && new Error(viewer.error))
  assert.deepEqual((await terrain(cwd)).positions, [], 'Merely viewing flat terrain must not save it')
  const done = await lineAfter(s, command(s, 'morecore pregen 1'), /Pregen complete/i)
  totals(done, 9, 0, 0)
  const baseline = await terrain(cwd)
  assert.deepEqual(baseline.positions, [-1, 0, 1].flatMap(x => [-1, 0, 1].map(z => `${x},${z}`)).sort())
  await lineAfter(s, command(s, 'setblock 4 6 4 glass'), /commands\.setblock\.success 4 6 4/)
  await lineAfter(s, command(s, 'save-all'), /Save checkpoint completed: level, player and chunk writes acknowledged/i)
  await stop(s)
  const written = await terrain(cwd, ({ x, z, chunk }) => {
    if (x === 0 && z === 0) assert.equal(blockFromRecord(chunk, 4, 6, 4), 'minecraft:glass')
  })
  assert.deepEqual(written.positions, baseline.positions)
  const opened = await start(cwd)
  const repeat = await lineAfter(opened, command(opened, 'morecore pregen 1'), /Pregen complete/i)
  totals(repeat, 0, 9, 0)
  await stop(opened)
  assert.deepEqual(await terrain(cwd), written, 'Repeating pregen changed saved terrain after restart')
  console.log('PASS explicit pregen saves already-viewed flat chunks, later edit adopts the saved baseline, repeat after restart is byte-identical.')
}

async function verifyDimensionCancellation () {
  const cwd = await fixture('dimension-cancel')
  await writeFile(join(cwd, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n[world]\npersistent = true\nmultiworld = true\n')
  const s = await start(cwd)
  const group = 'morecore-multiworld'
  const overworld = join(group, world, 'region')
  const nether = join(group, 'morecore-world-nether', 'DIM-1', 'region')
  const end = join(group, 'morecore-world-end', 'DIM1', 'region')
  const consoleInitial = await lineAfter(s, command(s, 'morecore pregen 1'), /Pregen complete/i)
  totals(consoleInitial, 9, 0, 0)
  const overworldBefore = await terrain(cwd, undefined, overworld)

  const operator = openClient(s.port, '1.21.11', 'PregenDimension')
  clients.add(operator.client)
  const messages = []
  let currentWorld
  operator.client.on('system_chat', packet => messages.push(JSON.stringify(packet)))
  operator.client.on('respawn', packet => { currentWorld = (packet.worldState ?? packet).name })
  const fail = () => operator.error ? new Error(operator.error) : serverError(s)
  await until(() => operator.centerChunkReady, 'Pregen operator did not receive spawn terrain', fail)
  await lineAfter(s, command(s, 'op PregenDimension'), /commands\.op\.success PregenDimension/)
  command(s, 'morecore dimension nether PregenDimension')
  await until(() => currentWorld === 'minecraft:the_nether', 'Pregen operator did not enter the Nether', fail)

  const report = async (tail, wanted) => {
    const before = messages.length
    let response
    operator.client.chat('/morecore pregen ' + tail)
    await until(() => (response = messages.slice(before).find(line => wanted.test(line))),
      `No Nether pregen response for ${tail}`, fail)
    return response
  }
  await report('64', /Pregen started/i)
  await until(async () => /created [1-9]\d*/.test(await report('status', /Pregen (started|running)/i)),
    'Nether pregen did not write any records before cancellation', fail)
  await lineAfter(s, command(s, 'morecore pregen 5'), /Pregen (started|running)/i)
  const stopping = await report('cancel', /Pregen cancell?ing|Pregen cancelled/i)
  if (!stopping.includes('pending 0')) {
    await until(async () => /Pregen cancelled: .*pending 0/i.test(await report('status', /Pregen cancell/i)),
      'Nether cancellation did not drain its disk queue', fail)
  }
  const stopped = await terrain(cwd, ({ chunk }) => {
    assert.equal(blockFromRecord(chunk, 4, 63, 4), 'minecraft:netherrack')
  }, nether)
  assert.ok(stopped.positions.length > 0 && stopped.positions.length < 129 ** 2,
    'Wrong number of Nether records after cancellation')

  const completed = await lineAfter(s, command(s, 'morecore pregen status'), /Pregen complete: .*pending 0/i)
  assert.match(completed, /selected 121\/121/, 'Console did not report completed Overworld job')
  const after = await terrain(cwd, ({ chunk }) => {
    assert.equal(blockFromRecord(chunk, 4, 3, 4), 'minecraft:grass_block')
  }, overworld)
  assert.ok(after.positions.length > overworldBefore.positions.length &&
    overworldBefore.positions.every(p => after.positions.includes(p)), 'Overworld did not finish non-overlapping new writes')
  assert.deepEqual(await terrain(cwd, undefined, nether), stopped, 'Nether disk changed after cancellation acknowledgement')
  assert.deepEqual(await terrain(cwd, undefined, end), { positions: [], digest: {} }, 'Unselected End received pregen writes')
  await report('status', /Pregen cancelled: .*pending 0/i)
  await stop(s)
  console.log('PASS concurrent managed-world pregen: Nether cancels cleanly, Overworld finishes, no late Nether or unrelated End writes.')
}

try {
  const cwd = await fixture('persistent')
  const server = await start(cwd)
  await lineAfter(server, command(server, 'morecore storage'),
    /0 chunk holders; chunk I\/O outstanding 0\/96 \(load 0, portal 0, save 0, pregen 0\)/)
  const before = await terrain(cwd)
  assert.deepEqual(before.positions, [], 'Fresh server without clients wrote terrain unexpectedly')
  const done = await lineAfter(server, command(server, 'morecore pregen 1'), /Pregen complete/i)
  totals(done, 9, 0, 0)
  const expected = [-1, 0, 1].flatMap(x => [-1, 0, 1].map(z => `${x},${z}`)).sort()
  const original = await terrain(cwd)
  assert.deepEqual(original.positions, expected, 'Radius 1 must write a 3×3 square around spawn')
  const status = await lineAfter(server, command(server, 'morecore pregen status'), /Pregen complete/i)
  totals(status, 9, 0, 0)

  const repeat = await lineAfter(server, command(server, 'morecore pregen 1'), /Pregen complete/i)
  totals(repeat, 0, 9, 0)
  assert.deepEqual(await terrain(cwd), original, 'Repeating radius 1 must not change existing region bytes')

  await lineAfter(server, command(server, 'morecore pregen 0'), /Usage: \/morecore pregen/i)
  await lineAfter(server, command(server, 'morecore pregen 65'), /Usage: \/morecore pregen/i)
  await lineAfter(server, command(server, 'morecore pregen 64'), /Pregen (started|running)/i)
  const cancel = command(server, 'morecore pregen cancel')
  await lineAfter(server, cancel, /Pregen cancelled: .*pending 0/i)
  await lineAfter(server, command(server, 'morecore pregen status'), /Pregen cancelled: .*pending 0/i)
  const afterCancel = await terrain(cwd)
  // Already admitted records may finish; bounded admission must not exhaust the 129×129 job.
  assert.ok(afterCancel.positions.length >= 9 && afterCancel.positions.length < 129 ** 2)
  assert.ok(expected.every(pos => afterCancel.positions.includes(pos)))
  await sleep(250)
  assert.deepEqual(await terrain(cwd), afterCancel, 'Cancel must stop any further pregeneration writes')

  const guest = openClient(server.port, '1.16.5', 'PregenGuest')
  clients.add(guest.client)
  const chat = []
  guest.client.on('chat', p => chat.push(p.message))
  await until(() => guest.centerChunkReady, 'Guest could not enter test world',
    () => guest.error && new Error(guest.error))
  guest.client.write('chat', { message: '/morecore pregen 2' })
  await until(() => chat.some(message => /unknown|permission|not allow/i.test(message)),
    `Non-admin did not receive command denial: ${chat.join(' | ')}`, () => guest.error && new Error(guest.error))
  chat.length = 0
  guest.client.write('chat', { message: '/morecore storage' })
  await until(() => chat.some(message => /unknown|permission|not allow/i.test(message)),
    'Non-operator should not see the storage snapshot', () => guest.error && new Error(guest.error))
  assert.ok(chat.every(message => !message.includes('chunk holders')))
  await lineAfter(server, command(server, 'op PregenGuest'), /commands\.op\.success PregenGuest/)
  guest.client.write('chat', { message: '/morecore storage' })
  await until(() => chat.some(message => /[1-9]\d* chunk holders; chunk I\/O outstanding/.test(message)),
    'Operator should see loaded chunk holders and pending storage work', () => guest.error && new Error(guest.error))
  await lineAfter(server, command(server, 'morecore pregen status'), /Pregen cancel(l?ed)/i)
  await stop(server)
  console.log('PASS persisted radius 1, all nine actual Anvil records, byte-identical repeat, cancellation, and operator-only chunk I/O diagnostics.')

  const disabled = await fixture('disabled', false)
  const disabledServer = await start(disabled)
  await lineAfter(disabledServer, command(disabledServer, 'morecore storage'),
    /0 chunk holders; persistence disabled/)
  await lineAfter(disabledServer, command(disabledServer, 'morecore pregen 1'), /Pregen requires world\.persistent = true/i)
  assert.deepEqual(await terrain(disabled), { positions: [], digest: {} })
  await stop(disabledServer)
  console.log('PASS disabled persistence rejects pregeneration.')

  const corrupt = await fixture('corrupt')
  await stop(await start(corrupt))
  const regionDir = join(corrupt, world, 'region')
  await mkdir(regionDir, { recursive: true })
  // Radius-one scan begins at (-1,-1); all original bytes must survive an invalid header.
  const path = join(regionDir, 'r.-1.-1.mca')
  const invalid = Buffer.alloc(4096, 0xa5)
  await writeFile(path, invalid, { flag: 'wx' })
  const brokenServer = await start(corrupt)
  await lineAfter(brokenServer, command(brokenServer, 'morecore pregen 1'), /Pregen failed: .*pending 0/i)
  await lineAfter(brokenServer, command(brokenServer, 'morecore pregen status'), /Pregen failed: .*pending 0/i)
  assert.deepEqual(await readFile(path), invalid)
  await stop(brokenServer)
  console.log('PASS corrupt region stops pregeneration without rewriting its bytes.')
  if (process.env.MC_PREGEN_EXPLICIT_CENTER === '1') await verifyExplicitCenter()
  if (process.env.MC_PREGEN_AUDIT === '1') await verifyAudit()
  if (overlap) await verifyOverlap()
  if (process.env.MC_PREGEN_ALREADY_VIEWED === '1') await verifyAlreadyViewed()
  if (dimensionalCancel) await verifyDimensionCancellation()
} catch (error) {
  if (running) console.error(running.lines.slice(-20).join('\n'))
  throw error
} finally {
  for (const client of clients) if (!client.ended) client.end()
  if (running && !running.done) await stop(running, false)
  await rm(root, { recursive: true, force: true })
}
