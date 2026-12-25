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
import { destinationGroupCounts, dispatchSpreadWaves, spreadWaveSize, spreadWaves, summarizeSpreadWaves, parseSelfTeleportTiming, createDriverDelay, createDriverStalls, classifyHoldWindow } from './load-report.mjs'

const count = Number(process.env.MC_BENCH_PLAYERS ?? 500)
// The larger single-run fixture is deliberately opt-in. The server and all
// clients below remain hard-bound to an owned, ephemeral loopback process.
const localScale = process.env.MC_BENCH_LOCAL_SCALE === '1'
const maxClients = localScale ? 1000 : 500
const hold = Number(process.env.MC_BENCH_HOLD_SECONDS ?? 65)
const topology = process.env.MC_BENCH_TOPOLOGY ?? 'clustered'
const mode = process.env.MC_BENCH_THREAD_MODE ?? 'regions'
const tickWorkers = Number(process.env.MC_BENCH_THREADS ?? 4)
const splitTiming = process.env.MC_BENCH_SPLIT_TICKS === '1'
const slowTiming = process.env.MC_BENCH_SLOW_TICKS === '1'
const selfTpTiming = process.env.MORECORE_TIMING_SELF_TP === '1'
const waveSize = spreadWaveSize(process.env.MC_BENCH_SPREAD_WAVE_SIZE)
const churn = process.env.MC_BENCH_REGION_CHURN === '1'
if (churn && (topology !== 'spread' || count < 16 || count > 128 || waveSize < 1 || waveSize > 32)) {
  throw new Error('Region churn requires spread, 16–128 clients and waves of 1–32')
}
if (splitTiming && slowTiming) throw new Error('Choose either slow or ownership-split tick timing')
if (!Number.isInteger(count) || count < 1 || count > maxClients ||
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
let observedPhase = 'startup'
const timingTicks = []
const slowTickFields = [
  'tick', 'total_us', 'resume_us', 'dequeue_us', 'player_io_clock_us', 'ownership_before_us',
  'prepare_terrain_us', 'regions_us', 'collect_tasks_us', 'global_tasks_us', 'ownership_after_us',
  'portal_lighting_us', 'checkpoint_us', 'flush_us', 'regions', 'region_max_us', 'region_sum_us',
  'ownership_calls', 'ownership_total_us', 'global_tasks'
]
// Optional for compatibility with the first slow-tick diagnostics binary.
const resolverTimingFields = [
  'ownership_wanted', 'ownership_merges', 'ownership_checks', 'ownership_splits',
  'ownership_assignment_us', 'ownership_merge_us', 'ownership_absorb_us',
  'ownership_connectivity_us', 'ownership_split_us', 'ownership_split_contents_us',
  'ownership_split_chunks_us', 'ownership_split_players_us', 'ownership_split_aux_us',
  'ownership_split_indexes_us', 'ownership_split_viewers_us', 'ownership_split_item_viewers_us',
  'ownership_split_moved_chunks', 'ownership_split_moved_players', 'ownership_split_kept_players',
  'ownership_split_viewer_removals',
  'ownership_split_plan_empty', 'ownership_split_plan_all', 'ownership_split_plan_one',
  'ownership_split_plan_two', 'ownership_split_plan_fallback',
  'ownership_split_drain_tail_values', 'ownership_split_fallback_inputs',
  'ownership_index_us'
]
const sleepUntil = async (test, timeout) => {
  const end = performance.now() + timeout
  while (!test()) {
    if (done || performance.now() >= end) throw new Error(`Fixture or clients did not reach expected state: ${lastLines.slice(-6).join(' | ')}`)
    await sleep(50)
  }
}
function latencyMs (values) {
  if (values.length === 0) return null
  values.sort((a, b) => a - b)
  const rounded = value => Math.round(value * 100) / 100
  const p = rank => rounded(values[Math.ceil(rank * values.length / 100) - 1])
  return { p50: p(50), p95: p(95), p99: p(99), max: rounded(values.at(-1)) }
}
try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), `online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nmax-players=${count + 1}\nview-distance=2\nsimulation-distance=2\nlevel-type=minecraft:flat\nplayer-idle-timeout=0\n`)
  await writeFile(join(dir, 'morecore.toml'), `[threading]\nmode = "${mode}"\ntick-threads = ${tickWorkers}\n`)
  if (topology === 'spread') await writeFile(join(dir, 'ops.json'), JSON.stringify(Array.from({ length: count }, (_, n) => entry(n))))
  const bin = process.env.MC_BENCH_BINARY ? resolve(process.env.MC_BENCH_BINARY)
    : fileURLToPath(new URL('../../target/release/morecore', import.meta.url))
  server = spawn(bin, [], {
    cwd: dir,
    stdio: ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1', MORECORE_TIMING_SLOW_TICKS: slowTiming ? '1' : '0',
      MORECORE_TIMING_OWNERSHIP_SPLITS: splitTiming ? '1' : '0' }
  })
  server.on('error', e => { lastLines.push(e.message); done = true })
  server.on('exit', () => { done = true })
  for (const stream of [server.stdout, server.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      lastLines.push(line)
      if (lastLines.length > 24) lastLines.shift()
      if (selfTpTiming) {
        const timing = parseSelfTeleportTiming(line)
        if (timing) console.log(JSON.stringify({ serverSelfTeleportTiming: timing }))
      }
      const marker = splitTiming ? 'Ownership split tick timing' : 'Slow tick timing'
      if ((slowTiming || splitTiming) && timingTicks.length < 16 && line.includes(marker)) {
        const sample = Object.fromEntries([...line.matchAll(/([a-z_]+)=(\d+)/g)]
          .filter(([, key]) => slowTickFields.includes(key) || resolverTimingFields.includes(key))
          .map(([, key, value]) => [key, Number(value)]))
        if (slowTickFields.every(key => Number.isSafeInteger(sample[key])) &&
            (splitTiming ? sample.ownership_splits > 0 : sample.total_us >= 50_000)) {
          const timing = { observedPhase, ...sample }
          timingTicks.push(timing)
          console.log(JSON.stringify({ [splitTiming ? 'serverSplitTick' : 'serverSlowTick']: timing }))
        }
      }
      const port = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && port) endpoint = Number(port[1])
      const tps = line.match(/TPS: ([\d.]+), MSPT: ([\d.]+) ms average, ([\d.]+) ms max.*players: (\d+), chunks: (\d+).*regions: (\d+), tick workers: (\d+)/)
      if (tps) {
        const percentiles = line.match(/p50: ([\d.]+) ms, p95: ([\d.]+) ms, p99: ([\d.]+) ms/)
        status = { tps: +tps[1], meanMspt: +tps[2], maxMspt: +tps[3], players: +tps[4], chunks: +tps[5], regions: +tps[6], workers: +tps[7] }
        if (percentiles) Object.assign(status, { p50: +percentiles[1], p95: +percentiles[2], p99: +percentiles[3] })
        const window = line.match(/completed ticks: (\d+), MSPT samples: (\d+)/)
        if (window) Object.assign(status, { completedTicks: +window[1], msptSamples: +window[2] })
      }
    })
  }
  const samplePhase = async (phase, elapsedSec, details = {}) => {
    status = undefined
    server.stdin.write('tps\n')
    await sleepUntil(() => status?.players === count, 10_000)
    if (!Number.isFinite(status.p99)) throw new Error('This MoreCore binary does not report MSPT percentiles')
    const proc = await readFile(`/proc/${server.pid}/status`, 'utf8').catch(() => '')
    const rssKiB = Number(proc.match(/^VmRSS:\s+(\d+)/m)?.[1]) || null
    const sample = { phase, ...status, rssKiB, elapsedSec: Math.round(elapsedSec * 1000) / 1000, ...details }
    console.log(JSON.stringify(sample))
    return sample
  }
  await sleepUntil(() => Number.isInteger(endpoint) && endpoint > 0, 10_000)
  observedPhase = 'arrivals'
  const arrivalsStart = performance.now()
  for (let n = 0; n < count; n++) {
    clients.push(openClient(endpoint, versions[n % versions.length], `load_${n}`))
    if (n % 15 === 14) await sleep(80)
  }
  await sleepUntil(() => clients.every(c => c.joined && c.chunks > 0 || c.ended), 75_000)
  if (clients.some(c => c.ended)) throw new Error(`Login failures: ${JSON.stringify(clients.filter(c => c.ended).slice(0, 8).map(c => [c.version, c.error]))}`)
  console.log(`Joined ${clients.length} local clients on ${versions.join(', ')}`)
  const arrivals = await samplePhase('arrivals', (performance.now() - arrivalsStart) / 1000)
  let regionChurn = null
  if (churn) {
    // All but the first client move to non-adjacent sections. Keeping one
    // observer at the origin prevents a transient abandoned origin region.
    const away = clients.slice(1).map((c, i) => ({ c, x: (i + 1) * 1024 + 0.5 }))
    const move = async (phase, positions) => {
      observedPhase = phase
      const start = performance.now()
      const deadline = start + 180_000
      const arrived = ({ c, x }) => !c.ended && c.x === x && c.z === 0.5 && c.centerChunkReady
      const waves = spreadWaves(positions, waveSize)
      const dispatchMs = await dispatchSpreadWaves(waves, ({ c, x }) => {
        if (c.ended) throw new Error('Client disconnected during region churn')
        c.client.chat(`/tp ${x} 4 0.5`)
      }, wave => sleepUntil(() => wave.every(arrived), deadline - performance.now()))
      await sleepUntil(() => positions.every(arrived), deadline - performance.now())
      if (clients.some(c => c.ended)) throw new Error('Client disconnected during region churn')
      return { movedClients: positions.length, elapsedSec: (performance.now() - start) / 1000, dispatchMs }
    }
    const { elapsedSec: outwardSec, ...outward } = await move('churn-spread', away)
    const peak = await samplePhase('churn-peak', outwardSec, outward)
    const expectedPeak = mode === 'regions' ? count : 1
    if (peak.regions !== expectedPeak) throw new Error(`Expected ${expectedPeak} regions after churn spread, got ${peak.regions}`)
    const returned = await move('churn-return', away.map(({ c }) => ({ c, x: 0.5 })))
    // Returning clients is not enough: old loaded chunks retain region
    // refs for 600 ticks. Observe the actual topology before spreading again.
    observedPhase = 'churn-retire'
    const retireStart = performance.now()
    const retireDeadline = retireStart + 90_000
    let retired
    do {
      retired = await samplePhase('churn-retire', (performance.now() - retireStart) / 1000)
      if (clients.some(c => c.ended)) throw new Error('Client disconnected while retiring regions')
      // With radius two the overlapping clients occupy exactly a 7×7 view.
      if (retired.regions === 1 && retired.chunks === 49) break
      if (performance.now() >= retireDeadline) throw new Error('Old chunk holders did not retire')
      await sleep(1000)
    } while (true)
    regionChurn = { peak, returned, retired, minimumPeakSlots: peak.regions }
  }
  let redistribution = null
  if (topology === 'spread') {
    observedPhase = 'redistribution'
    const destinationX = n => 1024 * (n % 8) + 0.5
    // First position and first ready centre chunk, both observed by the client.
    const probes = []
    for (let n = 0; n < clients.length; n++) {
      if (n % 8 === 0) continue
      const c = clients[n]
      const x = destinationX(n)
      const probe = { c, x }
      const observe = () => {
        if (c.x !== x) return
        probe.positionAt ??= performance.now()
        if (c.centerChunkReady) probe.readyAt ??= performance.now()
      }
      probe.observe = observe
      probes.push(probe)
      // openClient registers its state update listeners before these.
      c.client.on('position', observe)
      c.client.on('map_chunk', observe)
    }
    const driverMonitor = createDriverDelay(process.env.MC_BENCH_DRIVER_DELAY === '1')
    const driverStallMonitor = createDriverStalls(process.env.MC_BENCH_DRIVER_STALLS === '1')
    let driverDelay, driverStalls
    const spreadStart = performance.now()
    const waves = spreadWaves(probes, waveSize)
    const atDestination = (c, i) => c.x === destinationX(i) && c.centerChunkReady
    let dispatchedMs = 0
    // A single burst keeps the previous deadline. Sequential waves use one
    // bounded overall deadline, not a fresh timeout for every wave.
    const spreadDeadline = spreadStart + (waves.length > 1 ? 180_000 : 45_000)
    try {
      driverMonitor?.start()
      driverStallMonitor?.start()
      dispatchedMs = await dispatchSpreadWaves(waves, probe => {
        probe.sentAt = performance.now()
        probe.c.client.chat(`/tp ${probe.x} 4 0.5`)
      }, wave => sleepUntil(() => wave.every(p => Number.isFinite(p.readyAt)), spreadDeadline - performance.now()))
      await sleepUntil(() => clients.every(atDestination) &&
        probes.every(p => Number.isFinite(p.readyAt)), spreadDeadline - performance.now())
    } catch (e) {
      console.error(clients.filter((c, i) => !atDestination(c, i)).slice(0, 8).map(c => [c.username, c.x, c.chunks, c.centerChunkReady, c.error]))
      throw e
    } finally {
      driverStalls = driverStallMonitor?.finish()
      driverDelay = driverMonitor?.finish()
      for (const { c, observe } of probes) {
        c.client.off('position', observe)
        c.client.off('map_chunk', observe)
      }
    }
    const elapsedSec = (performance.now() - spreadStart) / 1000
    redistribution = await samplePhase('redistribution', elapsedSec, {
      movedClients: probes.length,
      ...(driverDelay ? { driverDelay } : {}),
      ...(driverStalls ? { driverStalls: {
        ...driverStalls,
        windows: driverStalls.windows.map(w => ({
          startOffsetMs: Math.round((w.start - spreadStart) * 100) / 100,
          endOffsetMs: Math.round((w.end - spreadStart) * 100) / 100,
          endedByTimerWake: w.endedByTimerWake
        }))
      } } : {}),
      dispatchMs: Math.round(dispatchedMs * 100) / 100,
      waveSizes: waves.map(wave => wave.length),
      ...(waveSize > 0 ? { waveDiagnostics: summarizeSpreadWaves(waves, spreadStart, driverStalls?.windows) } : {}),
      destinationGroupCounts: destinationGroupCounts(count),
      commandToPositionMs: latencyMs(probes.map(p => p.positionAt - p.sentAt)),
      positionToCenterChunkMs: latencyMs(probes.map(p => p.readyAt - p.positionAt)),
      commandToCenterChunkMs: latencyMs(probes.map(p => p.readyAt - p.sentAt))
    })

  }
  observedPhase = 'hold'
  const start = performance.now()
  let result
  do {
    await sleep(Math.min(5000, Math.max(100, start + hold * 1000 - performance.now())))
    if (clients.some(c => c.ended)) throw new Error('A client disconnected during the hold')
    result = await samplePhase('hold', (performance.now() - start) / 1000)
    result.holdWindow = classifyHoldWindow(redistribution ?? arrivals, result)
  } while (performance.now() - start < hold * 1000)
  const expectedRegions = topology === 'spread' && mode === 'regions' ? Math.min(count, 8) : 1
  const expectedWorkers = mode === 'regions' ? tickWorkers : 1
  if (result.regions !== expectedRegions || result.workers !== expectedWorkers) {
    throw new Error(`Expected ${expectedRegions} regions / ${expectedWorkers} workers, got ${result.regions} / ${result.workers}`)
  }
  console.log(JSON.stringify({ result, arrivals, redistribution, ...(regionChurn ? { regionChurn } : {}), topology, mode, count, hold, tickWorkers, spreadWaveSize: waveSize, rollingMeanUnder5: result.meanMspt < 5, targetMeanUnder5: result.holdWindow.kind === 'post-boundary' ? result.meanMspt < 5 : null, ...(splitTiming ? { splitTicks: timingTicks } : slowTiming ? { slowTicks: timingTicks } : {}) }))
} finally {
  for (const { client } of clients) client.end()
  if (server && !done) {
    server.stdin.end('stop\n')
    for (let i = 0; i < 30 && !done; i++) await sleep(100)
    if (!done) server.kill()
  }
  await rm(dir, { recursive: true, force: true })
}
