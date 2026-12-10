// End-to-end initial chunk delivery benchmark against a private, persistent MoreCore fixture.
//   MC_CHUNK_BINARY=/absolute/path/to/morecore node tools/bots/chunk-latency.mjs
// Optional: MC_CHUNK_SAMPLES (default 5), MC_CHUNK_VIEW (default 2, max 16),
// MC_CHUNK_ACK (modern chunks/tick, default 8), MC_CHUNK_TIMEOUT_MS (default 30000).
// Calibration example (pre-generated restart + warm only, one 1.16.5 no-ACK control):
//   MC_CHUNK_VIEW=10 MC_CHUNK_SAMPLES=3 MC_CHUNK_ACK_SWEEP=8,16,32,64 node tools/bots/chunk-latency.mjs
// Each protocol/sample: empty persistent world in a new process; pre-generated disk in a
// separate restarted process; warm reconnect to that process. The OS page cache is not flushed.
// Metrics include server tick scheduling, loopback and parser overhead, not pure storage I/O.

import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { connect } from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mc from 'minecraft-protocol'
import { versions } from './local-client.mjs'

const env = process.env
function bounded (key, fallback, min, max) {
  const value = Number(env[key] ?? fallback)
  if (!Number.isInteger(value) || value < min || value > max) throw new Error(`${key} must be an integer ${min}..=${max}`)
  return value
}
const samples = bounded('MC_CHUNK_SAMPLES', 5, 1, 100)
const radius = bounded('MC_CHUNK_VIEW', 2, 2, 16)
const ack = bounded('MC_CHUNK_ACK', 8, 1, 64)
const sweep = env.MC_CHUNK_ACK_SWEEP?.split(',').map(Number)
if (sweep && (sweep.length < 2 || sweep.length > 8 || new Set(sweep).size !== sweep.length ||
  sweep.some(value => !Number.isInteger(value) || value < 1 || value > 64))) {
  throw new Error('MC_CHUNK_ACK_SWEEP needs 2–8 distinct integer rates in 1..=64')
}
const timeout = bounded('MC_CHUNK_TIMEOUT_MS', 30_000, 1000, 120_000)
const binary = env.MC_CHUNK_BINARY
  ? resolve(env.MC_CHUNK_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')

const key = (x, z) => `${x},${z}`
function expectedView (radius, cx = 0, cz = 0) {
  const view = new Set()
  for (let dz = -radius - 2; dz <= radius + 2; dz++) {
    for (let dx = -radius - 2; dx <= radius + 2; dx++) {
      if (Math.max(0, Math.abs(dx) - 2) ** 2 + Math.max(0, Math.abs(dz) - 2) ** 2 < radius ** 2) {
        view.add(key(cx + dx, cz + dz))
      }
    }
  }
  return view
}

const expected = expectedView(radius)
const root = await mkdtemp(join(tmpdir(), 'mc-chunk-latency-'))
const clients = new Set()
let running

async function setup (label) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n') // Same isolated MoreCore fixture as other bot tests.
  await writeFile(join(cwd, 'server.properties'), [
    'server-ip=127.0.0.1', 'server-port=0', 'online-mode=false',
    `view-distance=${radius}`, 'simulation-distance=2', 'gamemode=creative', ''
  ].join('\n'))
  await writeFile(join(cwd, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n[world]\npersistent = true\n')
  return cwd
}

function launch (cwd) {
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...env, RUST_LOG: 'info', NO_COLOR: '1' }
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
      if (server.lines.length > 200) server.lines.shift()
      const port = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && port) server.port = Number(port[1])
      if (line.includes('Done (')) server.ready = true
    })
  }
  return server
}

async function until (server, pred, name, duration) {
  const deadline = performance.now() + duration
  while (performance.now() <= deadline && !server.done && !server.error) {
    const result = pred()
    if (result) return result
    await sleep(20)
  }
  throw new Error(`${name}: ${server.error?.message ?? 'not observed'}; ${server.lines.slice(-15).join(' | ')}`)
}

async function start (cwd) {
  const server = launch(cwd)
  await until(server, () => server.port && server.ready, 'Fixture startup', 15_000)
  return server
}

async function stop (server, graceful) {
  if (!server.done && !server.error) {
    if (graceful) server.proc.stdin.end('stop\n')
    else server.proc.kill()
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const exit = await server.closed
    if (running === server) running = undefined
    if (graceful) assert.deepEqual(exit, { code: 0, signal: null }, server.lines.slice(-15).join(' | '))
  } finally {
    clearTimeout(timer)
  }
}

async function pregen (cwd) {
  const server = await start(cwd)
  const pregenRadius = radius + 2
  server.proc.stdin.write(`morecore pregen ${pregenRadius}\n`)
  const done = await until(server, () => server.lines.find(line => /Pregen complete/i.test(line)),
    'Persistent fixture pregeneration', 120_000)
  const created = new RegExp(`\\bcreated\\s*[:=]?\\s*${(2 * pregenRadius + 1) ** 2}\\b`, 'i')
  assert.match(done, created)
  await stop(server, true)
}

function probe (server, version, mode, n, requested) {
  const username = `Lat${version.replaceAll('.', '')}${n}${mode[0]}`.slice(0, 16)
  const begin = performance.now()
  return new Promise(resolve => {
    let client
    let completed = false
    const received = new Set()
    let duplicate = 0
    let outside = 0
    let batchSize
    let maxBatch
    let batches = 0
    let positionSeen = false
    let transportAt
    let joinAt
    let first
    let center
    let first441
    const timer = setTimeout(() => done('timeout waiting for initial view'), timeout)
    function done (error) {
      if (completed) return
      completed = true
      clearTimeout(timer)
      const now = performance.now()
      const complete = !error && positionSeen && received.size === expected.size
      const sinceConnect = at => at === undefined || transportAt === undefined ? undefined : at - transportAt
      const afterJoin = at => at === undefined || joinAt === undefined ? undefined : at - joinAt
      resolve({
        version, mode, n, requested, complete, error, elapsedMs: now - begin,
        maxBatch, batches: version === '1.16.5' ? undefined : batches,
        received: received.size, missing: expected.size - received.size, duplicate, outside,
        joinMs: sinceConnect(joinAt), firstMs: sinceConnect(first), centerMs: sinceConnect(center),
        fullMs: complete ? sinceConnect(now) : undefined,
        firstFromJoinMs: afterJoin(first), fullFromJoinMs: complete ? afterJoin(now) : undefined,
        first441Ms: sinceConnect(first441)
      })
      if (client) {
        clients.delete(client)
        client.end()
      }
    }
    function check () {
      if (positionSeen && received.size === expected.size) done()
    }
    try {
      client = mc.createClient({
        host: '127.0.0.1', port: server.port, version, username, auth: 'offline',
        clientSettings: { viewDistance: radius },
        connect: c => {
          const socket = connect({ host: '127.0.0.1', port: server.port })
          socket.once('connect', () => { transportAt = performance.now() })
          c.setSocket(socket)
        }
      })
    } catch (error) {
      done(error.message)
      return
    }
    clients.add(client)
    client.once('login', () => {
      joinAt = performance.now()
      if (version === '1.16.5') {
        client.write('settings', {
          locale: 'en_us', viewDistance: radius, chatFlags: 0, chatColors: true, skinParts: 127, mainHand: 1
        })
      }
    })
    client.on('position', p => {
      if (!Number.isFinite(p.x) || !Number.isFinite(p.z) || Math.floor(p.x / 16) !== 0 || Math.floor(p.z / 16) !== 0) {
        done(`unexpected initial spawn chunk: ${p.x},${p.z}`)
        return
      }
      client.write('teleport_confirm', { teleportId: p.teleportId })
      positionSeen = true
      check()
    })
    client.on('chunk_batch_start', () => {
      batchSize = 0
      batches++
    })
    client.on('map_chunk', ({ x, z }) => {
      if (batchSize !== undefined) {
        batchSize++
        maxBatch = Math.max(maxBatch ?? 0, batchSize)
      }
      const pos = key(x, z)
      if (!expected.has(pos)) {
        outside++
        return
      }
      if (received.has(pos)) {
        duplicate++
        return
      }
      const now = performance.now()
      received.add(pos)
      if (first === undefined) {
        first = now
        // This is a lightweight protocol client, not real terrain rendering.
        if (version === '1.21.11') client.write('player_loaded', {})
      }
      if (x === 0 && z === 0) center = now
      if (received.size === 441) first441 = now
      check()
    })
    client.on('chunk_batch_finished', () => {
      batchSize = undefined
      if (!completed) client.write('chunk_batch_received', { chunksPerTick: requested })
    })
    client.on('error', error => done(error.message))
    client.on('kick_disconnect', p => done(`kicked: ${JSON.stringify(p.reason)}`))
    client.on('disconnect', p => done(`disconnected: ${JSON.stringify(p.reason)}`))
    client.on('end', reason => done(`connection ended: ${reason}`))
  })
}

function distribution (rows, field) {
  const values = rows.map(row => row[field]).filter(Number.isFinite).sort((a, b) => a - b)
  const percentile = p => values[Math.ceil(p * values.length) - 1]?.toFixed(1)
  return values.length ? [values.length, percentile(0.5), percentile(0.95), percentile(0.99)].join('/') : '0/-/-/-'
}

const rows = []
try {
  const persisted = await setup('preadmitted')
  await pregen(persisted)
  // Rotate sweep order between samples to avoid always giving one rate the warmest host.
  const ratesFor = version => version === '1.16.5' ? [undefined] : (sweep ?? [ack])
  for (const version of versions) {
    for (let n = 0; n < samples; n++) {
      if (!sweep) {
        const fresh = await setup(`fresh-${version}-${n}`)
        const server = await start(fresh)
        rows.push(await probe(server, version, 'generate', n, ratesFor(version)[0]))
        await stop(server, true)
      }
      const rates = ratesFor(version)
      for (let i = 0; i < rates.length; i++) {
        const requested = rates[(i + n) % rates.length]
        const server = await start(persisted)
        const cold = await probe(server, version, 'restart-disk', n, requested)
        rows.push(cold)
        if (cold.complete) rows.push(await probe(server, version, 'warm', n, requested))
        else rows.push({ version, mode: 'warm', n, requested, complete: false, skipped: true,
          error: 'warm sample skipped because the preceding restart did not complete' })
        await stop(server, true)
      }
    }
  }
  console.log(`Loopback, persistent flat world; view=${radius}, actual expected positions=${expected.size}; modern ack=${(sweep ?? [ack]).join(',')}/tick; samples=${samples} per cell.`)
  if (sweep) console.log('Calibration skips fresh generation; 1.16.5 is a no-ACK control (default legacy quota unchanged).')
  console.log('generate = fresh process + empty terrain; restart-disk = pre-generated Anvil + fresh process (OS cache uncontrolled); warm = reconnect to same process.')
  console.log('Times are TCP connect→decoded packet except explicit Join Game→packet columns. Client setup before TCP is excluded. Nearest-rank sets: n/p50/p95/p99 in milliseconds; failed full views excluded from full percentiles.')
  console.log('Version | Mode | ACK/tick | Full/Attempts | Failed / Skipped | Missing / Duplicate / Outside packets | Join | First | Spawn chunk | Full view | Join Game→First | Join Game→Full' +
    (expected.size >= 441 ? ' | 441 unique packets' : '') + ' | Max observed batch (chunks) | Batches started')
  const modes = sweep ? ['restart-disk', 'warm'] : ['generate', 'restart-disk', 'warm']
  for (const version of versions) {
    for (const mode of modes) {
      for (const requested of ratesFor(version)) {
        const cell = rows.filter(r => r.version === version && r.mode === mode && r.requested === requested)
        const complete = cell.filter(r => r.complete).length
        const skipped = cell.filter(r => r.skipped).length
        const attempts = cell.length - skipped
        const sum = name => cell.reduce((n, r) => n + (r[name] ?? 0), 0)
        const fields = ['joinMs', 'firstMs', 'centerMs', 'fullMs', 'firstFromJoinMs', 'fullFromJoinMs']
        if (expected.size >= 441) fields.push('first441Ms')
        fields.push('maxBatch', 'batches')
        console.log([version, mode, requested ?? 'n/a', `${complete}/${attempts}`, `${attempts - complete}/${skipped}`,
          [sum('missing'), sum('duplicate'), sum('outside')].join('/'),
          ...fields.map(field => distribution(cell, field))].join(' | '))
      }
    }
  }
  for (const row of rows.filter(r => !r.complete)) {
    const detail = row.skipped ? '' : `; missing=${row.missing}`
    console.error(`${row.skipped ? 'SKIP' : 'FAIL'} ${row.version} ${row.mode} ack=${row.requested ?? "n/a"} sample ${row.n + 1}: ${row.error}${detail}`)
  }
  console.log('TZ §4/M2: this measures protocol join/delivery, not the 8-core storage-throughput KPI, 100 Mbit/s WAN, Paper baseline or a rendering client.')
  if (rows.some(r => !r.complete)) process.exitCode = 1
} finally {
  for (const client of clients) client.end()
  if (running) await stop(running, false)
  await rm(root, { force: true, recursive: true })
}
