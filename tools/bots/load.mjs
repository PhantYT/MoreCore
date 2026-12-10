// Local, isolated capacity check. The client load is bounded to the MoreCore process spawned here.
import { createHash } from 'node:crypto'
import { spawn } from 'node:child_process'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { resolve, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { tmpdir } from 'node:os'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const count = Number(process.env.MC_BENCH_PLAYERS ?? 500)
const hold = Number(process.env.MC_BENCH_HOLD_SECONDS ?? 65)
const topology = process.env.MC_BENCH_TOPOLOGY ?? 'clustered'
const mode = process.env.MC_BENCH_THREAD_MODE ?? 'regions'
const tickWorkers = Number(process.env.MC_BENCH_THREADS ?? 4)
if (!Number.isInteger(count) || count < 1 || count > 500 ||
    !Number.isInteger(hold) || hold < 5 || hold > 180 ||
    !Number.isInteger(tickWorkers) || tickWorkers < 1 || tickWorkers > 16 ||
    !['clustered', 'spread'].includes(topology) || !['single', 'regions'].includes(mode)) {
  throw new Error('Invalid local capacity-check settings')
}
const dir = await mkdtemp(join(tmpdir(), 'mc-local-capacity-'))
const clients = []
function entry (n) {
  const name = `load_${n}`
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return { name, uuid: `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`, level: 2, bypassesPlayerLimit: false }
}
let server
let done = false
let endpoint
let status
let lastLines = []
const sleepUntil = async (test, timeout) => {
  const end = performance.now() + timeout
  while (!test()) {
    if (done || performance.now() >= end) throw new Error(`Fixture or clients did not reach expected state: ${lastLines.slice(-6).join(' | ')}`)
    await sleep(50)
  }
}
try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), `online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nmax-players=${count + 1}\nview-distance=2\nsimulation-distance=2\nlevel-type=minecraft:flat\nplayer-idle-timeout=0\n`)
  await writeFile(join(dir, 'morecore.toml'), `[threading]\nmode = "${mode}"\ntick-threads = ${tickWorkers}\n`)
  if (topology === 'spread') await writeFile(join(dir, 'ops.json'), JSON.stringify(Array.from({ length: count }, (_, n) => entry(n))))
  const bin = process.env.MC_BENCH_BINARY ? resolve(process.env.MC_BENCH_BINARY)
    : fileURLToPath(new URL('../../target/release/morecore', import.meta.url))
  server = spawn(bin, [], { cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' } })
  server.on('error', e => { lastLines.push(e.message); done = true })
  server.on('exit', () => { done = true })
  for (const stream of [server.stdout, server.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      lastLines.push(line)
      if (lastLines.length > 24) lastLines.shift()
      const port = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && port) endpoint = Number(port[1])
      const tps = line.match(/TPS: ([\d.]+), MSPT: ([\d.]+) ms average, ([\d.]+) ms max.*players: (\d+), chunks: (\d+).*regions: (\d+), tick workers: (\d+)/)
      if (tps) {
        const percentiles = line.match(/p50: ([\d.]+) ms, p95: ([\d.]+) ms, p99: ([\d.]+) ms/)
        status = { tps: +tps[1], meanMspt: +tps[2], maxMspt: +tps[3], players: +tps[4], chunks: +tps[5], regions: +tps[6], workers: +tps[7] }
        if (percentiles) Object.assign(status, { p50: +percentiles[1], p95: +percentiles[2], p99: +percentiles[3] })
      }
    })
  }
  const samplePhase = async (phase, elapsedSec) => {
    status = undefined
    server.stdin.write('tps\n')
    await sleepUntil(() => status?.players === count, 10_000)
    if (!Number.isFinite(status.p99)) throw new Error('This MoreCore binary does not report MSPT percentiles')
    const proc = await readFile(`/proc/${server.pid}/status`, 'utf8').catch(() => '')
    const rssKiB = Number(proc.match(/^VmRSS:\s+(\d+)/m)?.[1]) || null
    const sample = { phase, ...status, rssKiB, elapsedSec: Math.round(elapsedSec * 1000) / 1000 }
    console.log(JSON.stringify(sample))
    return sample
  }
  await sleepUntil(() => Number.isInteger(endpoint) && endpoint > 0, 10_000)
  const arrivalsStart = performance.now()
  for (let n = 0; n < count; n++) {
    clients.push(openClient(endpoint, versions[n % versions.length], `load_${n}`))
    if (n % 15 === 14) await sleep(80)
  }
  await sleepUntil(() => clients.every(c => c.joined && c.chunks > 0 || c.ended), 75_000)
  if (clients.some(c => c.ended)) throw new Error(`Login failures: ${JSON.stringify(clients.filter(c => c.ended).slice(0, 8).map(c => [c.version, c.error]))}`)
  console.log(`Joined ${clients.length} local clients on ${versions.join(', ')}`)
  const arrivals = await samplePhase('arrivals', (performance.now() - arrivalsStart) / 1000)
  let redistribution = null
  if (topology === 'spread') {
    const spreadStart = performance.now()
    // Eight groups spaced far enough apart for independent regions. The benchmark remains on loopback.
    for (let n = 0; n < clients.length; n++) {
      const x = 1024 * (n % 8) + 0.5
      if (n % 8 !== 0) clients[n].client.chat(`/tp ${x} 4 0.5`)
    }
    const atDestination = (c, i) => c.x === 1024 * (i % 8) + 0.5 && c.centerChunkReady
    try {
      await sleepUntil(() => clients.every(atDestination), 45_000)
    } catch (e) {
      console.error(clients.filter((c, i) => !atDestination(c, i)).slice(0, 8).map(c => [c.username, c.x, c.chunks, c.centerChunkReady, c.error]))
      throw e
    }
    redistribution = await samplePhase('redistribution', (performance.now() - spreadStart) / 1000)
  }
  const start = performance.now()
  let result
  do {
    await sleep(Math.min(5000, Math.max(100, start + hold * 1000 - performance.now())))
    if (clients.some(c => c.ended)) throw new Error('A client disconnected during the hold')
    result = await samplePhase('hold', (performance.now() - start) / 1000)
  } while (performance.now() - start < hold * 1000)
  const expectedRegions = topology === 'spread' && mode === 'regions' ? Math.min(count, 8) : 1
  const expectedWorkers = mode === 'regions' ? tickWorkers : 1
  if (result.regions !== expectedRegions || result.workers !== expectedWorkers) {
    throw new Error(`Expected ${expectedRegions} regions / ${expectedWorkers} workers, got ${result.regions} / ${result.workers}`)
  }
  console.log(JSON.stringify({ result, arrivals, redistribution, topology, mode, count, hold, tickWorkers, targetMeanUnder5: result.meanMspt < 5 }))
} finally {
  for (const { client } of clients) client.end()
  if (server && !done) {
    server.stdin.end('stop\n')
    for (let i = 0; i < 30 && !done; i++) await sleep(100)
    if (!done) server.kill()
  }
  await rm(dir, { recursive: true, force: true })
}
