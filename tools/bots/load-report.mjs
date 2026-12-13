// Scheduling and reporting helpers for the bounded loopback load fixture.
import { monitorEventLoopDelay } from 'node:perf_hooks'

const RESOLUTION_MS = 10
const MIN_LATE_MS = 50
const RECORD_LIMIT = 64

// Records observed intervals when a measurement timer failed to wake on time;
// does NOT identify a CPU task, blocked socket, or individual delayed response.
export function createDriverStalls (enabled, clock = () => performance.now(), schedule = setTimeout, cancel = clearTimeout) {
  if (!enabled) return null
  let next
  let deadline
  let stopped = true
  const windows = []
  let wakes = 0
  let truncated = 0
  const classify = (now, endedByTimerWake) => {
    if (now - deadline < MIN_LATE_MS) return
    if (windows.length < RECORD_LIMIT) windows.push({ start: deadline, end: now, endedByTimerWake })
    else truncated++
  }
  const callback = () => {
    if (stopped) return
    const now = clock()
    wakes++
    classify(now, true)
    deadline = now + RESOLUTION_MS
    next = schedule(callback, RESOLUTION_MS)
  }
  return {
    start () {
      stopped = false
      deadline = clock() + RESOLUTION_MS
      next = schedule(callback, RESOLUTION_MS)
    },
    finish () {
      stopped = true
      cancel(next)
      classify(clock(), false)
      return { resolutionMs: RESOLUTION_MS, minimumLateMs: MIN_LATE_MS, wakes, truncated, windows }
    }
  }
}

export function overlapWithDriverStalls (windows, sentAt, positionAt, readyAt) {
  const overlap = (start, end) => windows.reduce((result, window) => {
    const ms = Math.max(0, Math.min(end, window.end) - Math.max(start, window.start))
    if (ms > 0) {
      result.windows++
      result.observedLateMs += ms
      if (!window.endedByTimerWake) result.clippedAtPhaseEnd = true
    }
    return result
  }, { windows: 0, observedLateMs: 0, clippedAtPhaseEnd: false })
  return {
    commandToPosition: overlap(sentAt, positionAt),
    positionToCenter: overlap(positionAt, readyAt)
  }
}

// Timers measure scheduling in the benchmark driver, not time spent handling
// any specific teleport or packet. Empty distributions stay null.
export function createDriverDelay (enabled, make = monitorEventLoopDelay) {
  if (!enabled) return null
  const resolutionMs = 10
  const histogram = make({ resolution: resolutionMs })
  const ms = ns => Math.round(ns / 10_000) / 100
  return {
    start () {
      histogram.reset()
      histogram.enable()
    },
    finish () {
      histogram.disable()
      const samples = histogram.count
      return {
        resolutionMs, samples,
        timerIntervalMs: samples
          ? { p50: ms(histogram.percentile(50)), p95: ms(histogram.percentile(95)), max: ms(histogram.max) }
          : null
      }
    }
  }
}

export function spreadWaveSize (setting = '0') {
  if (!/^(?:0|[1-9]\d*)$/.test(setting) || Number(setting) > 500) {
    throw new Error('MC_BENCH_SPREAD_WAVE_SIZE must be an integer from 0 to 500')
  }
  return Number(setting)
}

export function spreadWaves (items, size) {
  if (!Number.isInteger(size) || size < 0 || size > 500) throw new RangeError('Invalid spread wave size')
  if (items.length === 0) return []
  if (size === 0) return [items]
  const waves = []
  for (let i = 0; i < items.length; i += size) waves.push(items.slice(i, i + size))
  return waves
}

// Wait before opening the next wave. The caller separately verifies the last
// wave AND the clients that did not have to move, against one overall deadline.
export async function dispatchSpreadWaves (waves, dispatch, awaitWave, now = () => performance.now()) {
  let dispatchMs = 0
  for (const [index, wave] of waves.entries()) {
    const start = now()
    for (const item of wave) dispatch(item)
    dispatchMs += now() - start
    if (index + 1 < waves.length) await awaitWave(wave)
  }
  return dispatchMs
}

export function destinationGroupCounts (players) {
  return Array.from({ length: Math.min(players, 8) }, (_, n) => Math.floor((players + 7 - n) / 8))
}

const timingFields = [
  'total_us', 'global_tasks_us', 'ownership_total_us',
  'ownership_split_contents_us', 'ownership_split_players_us', 'ownership_split_viewers_us'
]
const countFields = [
  'global_tasks', 'ownership_calls', 'ownership_splits', 'ownership_split_viewer_removals'
]

function observedRedistribution (ticks) {
  const samples = ticks.filter(tick => tick.observedPhase === 'redistribution')
  const metrics = {}
  for (const key of [...timingFields, ...countFields]) {
    const values = samples.map(tick => tick[key])
    // Older builds omit nested resolver fields. Incomplete metrics cannot be treated as zero.
    if (values.length > 0 && values.every(value => Number.isSafeInteger(value) && value >= 0)) {
      metrics[key] = { sampledSum: values.reduce((total, value) => total + value, 0), sampledTickMax: Math.max(...values) }
    }
  }
  return {
    capturedTicksAllPhases: ticks.length,
    captureCapReached: ticks.length >= 16,
    observedRedistributionTicks: samples.length,
    globalTasksPerObservedTick: samples.every(tick => Number.isSafeInteger(tick.global_tasks) && tick.global_tasks >= 0)
      ? samples.map(tick => tick.global_tasks) : null,
    metrics
  }
}

function validDriverDelay (delay) {
  if (!delay || !Number.isInteger(delay.resolutionMs) || delay.resolutionMs <= 0 ||
      !Number.isSafeInteger(delay.samples) || delay.samples < 0) return false
  if (delay.samples === 0) return delay.timerIntervalMs === null
  const { p50, p95, max } = delay.timerIntervalMs ?? {}
  return [p50, p95, max].every(Number.isFinite) && p50 >= 0 && p50 <= p95 && p95 <= max
}

function validDriverStalls (report) {
  if (!report || report.resolutionMs !== RESOLUTION_MS || report.minimumLateMs !== MIN_LATE_MS ||
      !Number.isSafeInteger(report.wakes) || report.wakes < 0 ||
      !Number.isSafeInteger(report.truncated) || report.truncated < 0 ||
      !Array.isArray(report.windows) || report.windows.length > RECORD_LIMIT ||
      report.windows.length + report.truncated > report.wakes + 1) return false
  let last = 0
  return report.windows.every((window, i) => {
    const { startOffsetMs: start, endOffsetMs: end, endedByTimerWake } = window ?? {}
    if (!Number.isFinite(start) || !Number.isFinite(end) || start < last ||
        end + 0.01 < start + MIN_LATE_MS || typeof endedByTimerWake !== 'boolean' ||
        (!endedByTimerWake && i !== report.windows.length - 1)) return false
    last = end
    return true
  })
}

// A /tps response includes only ticks completed before the in-progress command tick.
// Exclude that entire boundary tick even if the driver receives the reply promptly.
export function classifyHoldWindow (boundary, sample) {
  const b = boundary?.completedTicks
  const t = sample?.completedTicks
  const n = sample?.msptSamples
  if (b === undefined && t === undefined && n === undefined) return { kind: 'unknown' }
  if (![b, t, n].every(Number.isSafeInteger) || b < 0 || t < b || n < 1 || n > Math.min(t, 1200)) {
    return { kind: 'invalid' }
  }
  return {
    kind: t - b > n ? 'post-boundary' : 'mixed',
    boundaryCompletedTicks: b,
    firstSampleTick: t - n + 1,
    lastSampleTick: t,
    retainedSamples: n
  }
}

export function summarizePair (regions, single) {
  const legs = { regions, single }
  const count = regions.count
  const waves = regions.spreadWaveSize
  if (!Number.isInteger(count) || count < 1 || count > 500 || !Number.isInteger(waves) || waves < 0 || waves > 500) {
    throw new Error('Invalid paired load report')
  }
  const groups = destinationGroupCounts(count)
  const movedClients = count - groups[0]
  const expectedWaves = spreadWaves(Array(movedClients), waves).map(wave => wave.length)
  const expectedTelemetry = Array.isArray(regions.slowTicks)
  const expectedDriverDelay = regions.redistribution?.driverDelay !== undefined
  const expectedDriverStalls = regions.redistribution?.driverStalls !== undefined
  for (const [mode, leg] of Object.entries(legs)) {
    const expectedWorkers = mode === 'regions' ? regions.tickWorkers : 1
    const expectedRegions = mode === 'regions' ? groups.length : 1
    const redistribution = leg.redistribution
    if (leg.mode !== mode || leg.topology !== 'spread' || leg.count !== count || leg.hold !== regions.hold ||
        leg.tickWorkers !== regions.tickWorkers || leg.spreadWaveSize !== waves ||
        Array.isArray(leg.slowTicks) !== expectedTelemetry ||
        (redistribution?.driverDelay !== undefined) !== expectedDriverDelay ||
        (redistribution?.driverStalls !== undefined) !== expectedDriverStalls ||
        (expectedDriverStalls && !validDriverStalls(redistribution?.driverStalls)) ||
        (expectedDriverDelay && (!validDriverDelay(redistribution?.driverDelay) ||
          redistribution.driverDelay.resolutionMs !== regions.redistribution.driverDelay?.resolutionMs)) ||
        leg.result?.players !== count || leg.result.regions !== expectedRegions || leg.result.workers !== expectedWorkers ||
        redistribution?.players !== count || redistribution.movedClients !== movedClients ||
        JSON.stringify(redistribution.destinationGroupCounts) !== JSON.stringify(groups) ||
        JSON.stringify(redistribution.waveSizes) !== JSON.stringify(expectedWaves)) {
      throw new Error(`The ${mode} run did not match the paired workload`)
    }
  }
  const workload = { players: count, holdSeconds: regions.hold, configuredTickWorkers: regions.tickWorkers, movedClients, destinationGroupCounts: groups, waveSizes: expectedWaves }
  const holdWindows = Object.fromEntries(Object.entries(legs).map(([mode, leg]) => [
    mode, classifyHoldWindow(leg.redistribution, leg.result)
  ]))
  holdWindows.bothPostBoundary = ['regions', 'single'].every(mode => holdWindows[mode].kind === 'post-boundary')
  if (!expectedTelemetry) return { workload, holdWindows }
  const observed = Object.fromEntries(Object.entries(legs).map(([mode, leg]) => [mode, observedRedistribution(leg.slowTicks)]))
  const regionalBatches = observed.regions.globalTasksPerObservedTick
  const singleBatches = observed.single.globalTasksPerObservedTick
  const matchingObservedGlobalTaskBatches = regionalBatches?.length > 0 && singleBatches?.length > 0
    ? JSON.stringify(regionalBatches) === JSON.stringify(singleBatches) : null
  return {
    workload,
    holdWindows,
    slowTickSamples: {
      minimumTickUs: 50_000,
      capPerRun: 16,
      completePhaseTotals: false,
      matchingObservedGlobalTaskBatches,
      ...observed
    }
  }
}

// A small crossover run avoids unbounded test time. The ordinary pair stays the default.
export function comparisonOrders (first, count = '1') {
  if (!['regions,single', 'single,regions'].includes(first)) {
    throw new Error('MC_BENCH_COMPARE_ORDER must be regions,single or single,regions')
  }
  if (!/^[1-4]$/.test(count)) throw new Error('MC_BENCH_COMPARE_PAIRS must be 1..4')
  const reversed = first.split(',').reverse().join(',')
  return Array.from({ length: Number(count) }, (_, index) => index % 2 === 0 ? first : reversed)
}

export function summarizeRepeatedPairs (pairs) {
  if (pairs.length === 0 || pairs.length > 4) throw new Error('Invalid comparison pair count')
  const expected = comparisonOrders(pairs[0].order, String(pairs.length))
  const cleanHoldDeltas = []
  const redistributionDeltas = []
  const anchor = pairs[0].regions
  const trials = pairs.map(({ order, regions, single }, index) => {
    if (order !== expected[index]) throw new Error('Repeated comparison did not alternate order')
    const summary = summarizePair(regions, single)
    // Also cross-check each pair against the first run's workload and telemetry settings.
    summarizePair(anchor, single)
    const redistribution = [regions, single].map(leg => leg.redistribution?.elapsedSec)
    if (!redistribution.every(value => Number.isFinite(value) && value >= 0)) {
      throw new Error('Invalid repeated redistribution time')
    }
    redistributionDeltas.push(redistribution[0] - redistribution[1])
    if (summary.holdWindows.bothPostBoundary) {
      const mspt = [regions, single].map(leg => leg.result?.p95)
      if (!mspt.every(value => Number.isFinite(value) && value >= 0)) throw new Error('Invalid repeated hold p95')
      cleanHoldDeltas.push(mspt[0] - mspt[1])
    }
    return { order, ...summary }
  })
  const stats = items => {
    const sorted = [...items].sort((a, b) => a - b)
    const n = sorted.length
    if (n === 0) return { pairs: 0 }
    const mid = Math.floor(n / 2)
    return {
      pairs: n,
      min: sorted[0],
      median: n % 2 ? sorted[mid] : sorted[mid - 1] / 2 + sorted[mid] / 2,
      max: sorted[n - 1]
    }
  }
  return {
    trials,
    balance: {
      regionsFirst: expected.filter(order => order === 'regions,single').length,
      singleFirst: expected.filter(order => order === 'single,regions').length
    },
    pairedDeltas: {
      subtraction: 'regions-minus-single',
      redistributionSeconds: stats(redistributionDeltas),
      cleanHoldP95Ms: stats(cleanHoldDeltas)
    }
  }
}

// Client-observed wave timing. The last ack may belong to a different
// client than the max or percentile of any individual interval.
export function summarizeSpreadWaves (waves, startedAt, driverWindows) {
  if (!Number.isFinite(startedAt) || startedAt < 0) throw new RangeError('Invalid spread start timestamp')
  const ms = value => Math.round(value * 100) / 100
  const distribution = values => {
    values.sort((a, b) => a - b)
    const at = p => ms(values[Math.ceil(values.length * p) - 1])
    return { p50: at(0.5), p95: at(0.95), max: at(1) }
  }
  let previousReadyAt
  return waves.map(probes => {
    if (probes.length === 0) throw new RangeError('Empty spread wave')
    let firstSentAt = Infinity
    let lastReady
    const toPosition = [], toCenter = [], afterPosition = []
    for (const probe of probes) {
      const { sentAt, positionAt, readyAt } = probe
      if (![sentAt, positionAt, readyAt].every(Number.isFinite) || sentAt < startedAt ||
          positionAt < sentAt || readyAt < positionAt) throw new RangeError('Invalid spread probe timestamps')
      firstSentAt = Math.min(firstSentAt, sentAt)
      if (!lastReady || readyAt > lastReady.readyAt) lastReady = probe
      toPosition.push(positionAt - sentAt)
      toCenter.push(readyAt - sentAt)
      afterPosition.push(readyAt - positionAt)
    }
    if (previousReadyAt !== undefined && firstSentAt < previousReadyAt) {
      throw new RangeError('Spread waves overlap before acknowledgement')
    }
    const row = {
      clients: probes.length,
      dispatchOffsetMs: ms(firstSentAt - startedAt),
      readyOffsetMs: ms(lastReady.readyAt - startedAt),
      postPreviousGateMs: previousReadyAt === undefined ? null : ms(firstSentAt - previousReadyAt),
      commandToPositionMs: distribution(toPosition),
      positionToCenterChunkMs: distribution(afterPosition),
      commandToCenterChunkMs: distribution(toCenter),
      lastReady: {
        commandToPositionMs: ms(lastReady.positionAt - lastReady.sentAt),
        positionToCenterChunkMs: ms(lastReady.readyAt - lastReady.positionAt),
        commandToCenterChunkMs: ms(lastReady.readyAt - lastReady.sentAt)
      }
    }
    if (driverWindows !== undefined) {
      const overlaps = overlapWithDriverStalls(driverWindows, lastReady.sentAt, lastReady.positionAt, lastReady.readyAt)
      for (const interval of Object.values(overlaps)) {
        interval.observedLateMs = ms(interval.observedLateMs)
      }
      row.lastReady.driverStallOverlap = overlaps
    }
    previousReadyAt = lastReady.readyAt
    return row
  })
}
// No null placeholders: a partial or non-reconciling shutdown record is not a sample.
export function parseSelfTeleportTiming (line) {
  const marker = 'opt-in self-teleport command timing '
  const start = line.indexOf(marker)
  if (start < 0) return null
  const fields = line.slice(start + marker.length)
  const counters = ['reserved', 'sampled', 'rejected', 'invalid', 'abandoned', 'skipped']
  const histograms = ['decode_to_inbox', 'inbox_to_command', 'command_to_position_enqueue_attempt', 'total']
  const scalar = key => Number(fields.match(new RegExp('(?:^| )' + key + '=(\\d+)(?: |$)'))?.[1])
  const array = key => fields.match(new RegExp('(?:^| )' + key + '=\\[(\\d+(?:, *\\d+)*)\\](?: |$)'))?.[1].split(',').map(Number)
  const result = Object.fromEntries(counters.map(key => [key, scalar(key)]))
  const numeric = values => values.every(n => Number.isSafeInteger(n) && n >= 0)
  if (!numeric(Object.values(result)) || result.reserved > 256 ||
      result.sampled + result.rejected + result.invalid + result.abandoned !== result.reserved) return null
  const bounds = array('bounds_us')
  if (!bounds || !numeric(bounds) || bounds.some((n, i) => n <= (bounds[i - 1] ?? 0))) return null
  result.bounds_us = bounds
  for (const key of histograms) {
    const counts = array(key)
    if (!counts || counts.length !== bounds.length + 1 || !numeric(counts) ||
        counts.reduce((total, count) => total + count, 0) !== result.sampled) return null
    result[key] = counts
  }
  return result
}
