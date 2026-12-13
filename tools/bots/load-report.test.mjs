import assert from 'node:assert/strict'
import { test } from 'node:test'
import { destinationGroupCounts, dispatchSpreadWaves, spreadWaveSize, spreadWaves, summarizePair, summarizeSpreadWaves, createDriverDelay, createDriverStalls, classifyHoldWindow, comparisonOrders, summarizeRepeatedPairs } from './load-report.mjs'

test('waves are bounded and preserve exact order, groups and the final remainder', () => {
  assert.equal(spreadWaveSize(), 0)
  assert.equal(spreadWaveSize('500'), 500)
  for (const setting of ['', '-1', '+1', '00', ' 2', '1e2', '2.5', '501']) {
    assert.throws(() => spreadWaveSize(setting), /wave_size/i)
  }
  assert.throws(() => spreadWaves([1], -1), RangeError)
  assert.deepEqual(spreadWaves([1, 2, 3], 0), [[1, 2, 3]])
  assert.deepEqual(spreadWaves([1, 2, 3, 4, 5], 2), [[1, 2], [3, 4], [5]])
  assert.deepEqual(spreadWaves([], 1), [])
  assert.deepEqual(destinationGroupCounts(3), [1, 1, 1])
  assert.deepEqual(destinationGroupCounts(500), [63, 63, 63, 63, 62, 62, 62, 62])
})

test('next wave is not dispatched until the previous ready gate resolves', async () => {
  const dispatched = []
  const gates = []
  let release
  let now = 0
  const p = dispatchSpreadWaves([[1, 2], [3], [4]], item => {
    dispatched.push(item)
    now += 1
  }, wave => new Promise(resolve => {
    gates.push(wave)
    release = () => {
      now += 100
      resolve()
    }
  }), () => now)
  assert.deepEqual(dispatched, [1, 2])
  release()
  await Promise.resolve()
  assert.deepEqual(dispatched, [1, 2, 3])
  release()
  assert.equal(await p, 4) // Does not include time waiting for the clients.
  assert.deepEqual(dispatched, [1, 2, 3, 4])
  assert.deepEqual(gates, [[1, 2], [3]])
  const aborted = []
  await assert.rejects(dispatchSpreadWaves([[1], [2]], i => aborted.push(i), () => Promise.reject(new Error('timeout'))), /timeout/)
  assert.deepEqual(aborted, [1])
})

function leg (mode, slowTicks) {
  return {
    mode,
    topology: 'spread',
    count: 17,
    hold: 5,
    tickWorkers: 4,
    spreadWaveSize: 5,
    redistribution: { players: 17, movedClients: 14, destinationGroupCounts: [3, 2, 2, 2, 2, 2, 2, 2], waveSizes: [5, 5, 4] },
    result: { players: 17, regions: mode === 'regions' ? 8 : 1, workers: mode === 'regions' ? 4 : 1 },
    ...(slowTicks ? { slowTicks } : {})
  }
}

test('paired comparison requires matching workload even when telemetry is off', () => {
  const regions = leg('regions')
  const single = leg('single')
  assert.deepEqual(summarizePair(regions, single).workload.waveSizes, [5, 5, 4])
  assert.equal(summarizePair(regions, single).slowTickSamples, undefined)
  for (const makeMismatch of [
    l => { l.spreadWaveSize = 3 },
    l => { l.count = 18 },
    l => { l.hold = 6 },
    l => { l.tickWorkers = 3 },
    l => { l.redistribution.waveSizes = [4, 5, 5] },
    l => { l.redistribution.destinationGroupCounts = [2, 3, 2, 2, 2, 2, 2, 2] },
    l => { l.redistribution.movedClients = 13 },
    l => { l.result.regions = 8 },
    l => { l.slowTicks = [] }
  ]) {
    const bad = structuredClone(single)
    makeMismatch(bad)
    assert.throws(() => summarizePair(regions, bad), /paired workload/)
  }
})

test('captured sums and maxima stay separate, with explicit sample coverage and comparability', () => {
  const regions = leg('regions', [
    { observedPhase: 'arrivals', total_us: 300_000, global_tasks: 50 },
    { observedPhase: 'redistribution', total_us: 90_000, global_tasks: 8, ownership_split_viewers_us: 20_000 },
    { observedPhase: 'redistribution', total_us: 60_000, global_tasks: 3 } // missing field: older/partial telemetry
  ])
  const single = leg('single', [
    { observedPhase: 'redistribution', total_us: 130_000, global_tasks: 11 },
    ...Array.from({ length: 15 }, () => ({ observedPhase: 'hold', total_us: 65_000, global_tasks: 0 }))
  ])
  const report = summarizePair(regions, single).slowTickSamples
  assert.equal(report.completePhaseTotals, false)
  assert.equal(report.matchingObservedGlobalTaskBatches, false)
  assert.equal(report.regions.observedRedistributionTicks, 2)
  assert.equal(report.single.observedRedistributionTicks, 1)
  assert.equal(report.single.captureCapReached, true)
  assert.deepEqual(report.regions.metrics.total_us, { sampledSum: 150_000, sampledTickMax: 90_000 })
  assert.deepEqual(report.single.metrics.total_us, { sampledSum: 130_000, sampledTickMax: 130_000 })
  assert.deepEqual(report.regions.metrics.global_tasks, { sampledSum: 11, sampledTickMax: 8 })
  assert.equal(report.regions.metrics.ownership_split_viewers_us, undefined)
  assert.equal(summarizePair(regions, leg('single', [])).slowTickSamples.matchingObservedGlobalTaskBatches, null)
  assert.deepEqual(summarizePair(regions, leg('single', [])).slowTickSamples.single.metrics, {})
  assert.equal(summarizePair(regions, leg('single', regions.slowTicks)).slowTickSamples.matchingObservedGlobalTaskBatches, true)
})

test('wave diagnostics isolate acknowledgement tail from independent intervals and gate delays', () => {
  const a = { sentAt: 10, positionAt: 31, readyAt: 33 }
  const b = { sentAt: 11, positionAt: 17, readyAt: 40 }
  const c = { sentAt: 44, positionAt: 44, readyAt: 55 }
  assert.deepEqual(summarizeSpreadWaves([[a, b], [c]], 8), [
    {
      clients: 2, dispatchOffsetMs: 2, readyOffsetMs: 32, postPreviousGateMs: null,
      commandToPositionMs: { p50: 6, p95: 21, max: 21 },
      positionToCenterChunkMs: { p50: 2, p95: 23, max: 23 },
      commandToCenterChunkMs: { p50: 23, p95: 29, max: 29 },
      lastReady: { commandToPositionMs: 6, positionToCenterChunkMs: 23, commandToCenterChunkMs: 29 }
    },
    {
      clients: 1, dispatchOffsetMs: 36, readyOffsetMs: 47, postPreviousGateMs: 4,
      commandToPositionMs: { p50: 0, p95: 0, max: 0 },
      positionToCenterChunkMs: { p50: 11, p95: 11, max: 11 },
      commandToCenterChunkMs: { p50: 11, p95: 11, max: 11 },
      lastReady: { commandToPositionMs: 0, positionToCenterChunkMs: 11, commandToCenterChunkMs: 11 }
    }
  ])
  const lateDispatch = { sentAt: 29, positionAt: 30, readyAt: 40 }
  const metrics = summarizeSpreadWaves([[a, lateDispatch]], 8)[0]
  assert.equal(metrics.commandToCenterChunkMs.max, 23)
  assert.equal(metrics.lastReady.commandToCenterChunkMs, 11)
  const tie = { ...lateDispatch, readyAt: 33 }
  assert.equal(summarizeSpreadWaves([[a, tie]], 8)[0].lastReady.commandToCenterChunkMs, 23)
  assert.deepEqual(summarizeSpreadWaves([], 8), [])
  assert.throws(() => summarizeSpreadWaves([[]], 8), /empty/i)
  assert.throws(() => summarizeSpreadWaves([[b], [a]], 8), /overlap/)
  assert.throws(() => summarizeSpreadWaves([[{ ...a, positionAt: 50 }]], 8), /timestamp/)
  assert.throws(() => summarizeSpreadWaves([[{ ...a, readyAt: undefined }]], 8), /timestamp/)
})

test('self-teleport diagnostic contains complete reconciled histograms or no sample', async () => {
  const { parseSelfTeleportTiming } = await import('./load-report.mjs')
  const marker = 'INFO opt-in self-teleport command timing '
  const counters = 'reserved=14 sampled=14 rejected=0 invalid=0 abandoned=0 skipped=0'
  const fields = ' bounds_us=[100, 250] decode_to_inbox=[2, 1, 11] inbox_to_command=[4, 8, 2]' +
    ' command_to_position_enqueue_attempt=[10, 4, 0] total=[1, 5, 8]'
  const line = marker + counters + fields
  assert.deepEqual(parseSelfTeleportTiming(line)?.total, [1, 5, 8])
  for (const malformed of [marker, counters + fields, line.replace('sampled=14', 'sampled=15'),
    line.replace('reserved=14', 'reserved=257'), line.replace('bounds_us=[100, 250]', 'bounds_us=[250, 100]'),
    line.replace('total=[1, 5, 8]', 'total=null'), line.replace('total=[1, 5, 8]', 'total=[1, 5]'),
    line.replace('total=[1, 5, 8]', 'total=[1, 5, 7]')]) {
    assert.equal(parseSelfTeleportTiming(malformed), null)
  }
})

test('driver delay stays absent when disabled and does not fabricate quantiles for empty observations', () => {
  assert.equal(createDriverDelay(false, () => { throw new Error('disabled monitor allocated') }), null)
  const calls = []
  const hist = {
    count: 0,
    max: 20_000_000,
    percentile: p => p === 50 ? 10_057_000 : 16_200_000,
    reset: () => calls.push('reset'),
    enable: () => calls.push('enable'),
    disable: () => calls.push('disable')
  }
  const monitor = createDriverDelay(true, args => {
    assert.deepEqual(args, { resolution: 10 })
    return hist
  })
  monitor.start()
  assert.deepEqual(monitor.finish(), { resolutionMs: 10, samples: 0, timerIntervalMs: null })
  hist.count = 8
  monitor.start()
  assert.deepEqual(monitor.finish(), { resolutionMs: 10, samples: 8, timerIntervalMs: { p50: 10.06, p95: 16.2, max: 20 } })
  assert.deepEqual(calls, ['reset', 'enable', 'disable', 'reset', 'enable', 'disable'])
})

test('paired driver readouts require comparable resolution and valid explicit sample coverage', () => {
  const regions = leg('regions')
  const single = leg('single')
  regions.redistribution.driverDelay = { resolutionMs: 10, samples: 0, timerIntervalMs: null }
  assert.throws(() => summarizePair(regions, single), /paired workload/)
  single.redistribution.driverDelay = { resolutionMs: 20, samples: 0, timerIntervalMs: null }
  assert.throws(() => summarizePair(regions, single), /paired workload/)
  single.redistribution.driverDelay = { resolutionMs: 10, samples: 8, timerIntervalMs: null }
  assert.throws(() => summarizePair(regions, single), /paired workload/)
  single.redistribution.driverDelay.timerIntervalMs = { p50: 10, p95: 20, max: 30 }
  assert.doesNotThrow(() => summarizePair(regions, single))
})

test('timer gap windows use the driver clock, including an overdue timer clipped at phase end', () => {
  let now = 0, callback
  const cancels = []
  assert.equal(createDriverStalls(false, () => { throw new Error('disabled clock used') }), null)
  const monitor = createDriverStalls(true, () => now, fn => { callback = fn; return 7 }, id => cancels.push(id))
  monitor.start()
  now = 25; callback()
  now = 120; callback()
  now = 135; callback()
  now = 220
  const report = monitor.finish()
  assert.deepEqual(cancels, [7])
  assert.deepEqual(report, { resolutionMs: 10, minimumLateMs: 50, wakes: 3, truncated: 0, windows: [
    { start: 35, end: 120, endedByTimerWake: true },
    { start: 145, end: 220, endedByTimerWake: false }
  ] })
  const waves = [[{ sentAt: 50, positionAt: 157, readyAt: 200 }, { sentAt: 0, positionAt: 20, readyAt: 195 }]]
  const [wave] = summarizeSpreadWaves(waves, 0, report.windows)
  assert.deepEqual(wave.lastReady.driverStallOverlap, {
    commandToPosition: { windows: 2, observedLateMs: 82, clippedAtPhaseEnd: true },
    positionToCenter: { windows: 1, observedLateMs: 43, clippedAtPhaseEnd: true }
  })
  assert.equal(summarizeSpreadWaves(waves, 0)[0].lastReady.driverStallOverlap, undefined)
})

test('timer gap report caps records and preserves dropped-window coverage', () => {
  let now = 0, callback
  const monitor = createDriverStalls(true, () => now, fn => { callback = fn }, () => {})
  monitor.start()
  for (let i = 0; i < 80; i++) {
    now += 60
    callback()
  }
  const { windows, wakes, truncated } = monitor.finish()
  assert.equal(windows.length, 64)
  assert.equal(wakes, 80)
  assert.equal(truncated, 16)
  assert(windows.every(w => w.end - w.start === 50 && w.endedByTimerWake))
})

test('paired window reports require matching instrumentation and nonoverlapping bounded windows', () => {
  const regions = leg('regions')
  const single = leg('single')
  regions.redistribution.driverStalls = { resolutionMs: 10, minimumLateMs: 50, wakes: 2, truncated: 0, windows: [
    { startOffsetMs: 10, endOffsetMs: 90, endedByTimerWake: true },
    { startOffsetMs: 100, endOffsetMs: 180, endedByTimerWake: false }
  ] }
  assert.throws(() => summarizePair(regions, single), /paired workload/)
  single.redistribution.driverStalls = structuredClone(regions.redistribution.driverStalls)
  assert.doesNotThrow(() => summarizePair(regions, single))
  single.redistribution.driverStalls.windows[1].startOffsetMs = 85
  assert.throws(() => summarizePair(regions, single), /paired workload/)
  single.redistribution.driverStalls.windows[1].startOffsetMs = 100
  single.redistribution.driverStalls.truncated = 2
  assert.throws(() => summarizePair(regions, single), /paired workload/)
})


test('rolling hold samples must exclude the command boundary tick', () => {
  const boundary = { completedTicks: 600 }
  const sample = (completedTicks, msptSamples) => ({ completedTicks, msptSamples })
  assert.deepEqual(classifyHoldWindow(boundary, sample(700, 700)), {
    kind: 'mixed', boundaryCompletedTicks: 600, firstSampleTick: 1, lastSampleTick: 700, retainedSamples: 700
  })
  assert.equal(classifyHoldWindow(boundary, sample(1800, 1200)).kind, 'mixed')
  assert.deepEqual(classifyHoldWindow(boundary, sample(1801, 1200)), {
    kind: 'post-boundary', boundaryCompletedTicks: 600, firstSampleTick: 602, lastSampleTick: 1801, retainedSamples: 1200
  })
  assert.deepEqual(classifyHoldWindow({}, {}), { kind: 'unknown' })
  for (const bad of [sample(590, 500), sample(1301, 1201), sample(1801, 0), sample(1801, 1802), sample(1801.5, 1200), sample(1801)]) {
    assert.deepEqual(classifyHoldWindow(boundary, bad), { kind: 'invalid' })
  }
  const regions = leg('regions')
  const single = leg('single')
  Object.assign(regions.redistribution, boundary)
  Object.assign(single.redistribution, boundary)
  Object.assign(regions.result, sample(1801, 1200))
  Object.assign(single.result, sample(1800, 1200))
  assert.equal(summarizePair(regions, single).holdWindows.bothPostBoundary, false)
  single.result.completedTicks++
  assert.equal(summarizePair(regions, single).holdWindows.bothPostBoundary, true)
})


test('repeated pairs alternate order and keep mixed hold windows out of paired deltas', () => {
  assert.deepEqual(comparisonOrders('single,regions', '4'),
    ['single,regions', 'regions,single', 'single,regions', 'regions,single'])
  for (const value of ['0', '5', '01', '-1', '1.0', '']) {
    assert.throws(() => comparisonOrders('regions,single', value), /COMPARE_PAIRS/)
  }
  const trial = (order, a, b, clean) => {
    const regions = leg('regions')
    const single = leg('single')
    for (const [mode, elapsedSec, p95] of [[regions, a, 1], [single, b, 2]]) {
      Object.assign(mode.redistribution, { elapsedSec, completedTicks: 10 })
      Object.assign(mode.result, { p95, completedTicks: clean ? 100 : 20, msptSamples: 18 })
    }
    return { order, regions, single }
  }
  const first = trial('regions,single', 3, 5, true)
  const second = trial('single,regions', 8, 4, false)
  const report = summarizeRepeatedPairs([first, second])
  assert.deepEqual(report.balance, { regionsFirst: 1, singleFirst: 1 })
  assert.deepEqual(report.pairedDeltas.redistributionSeconds, { pairs: 2, min: -2, median: 1, max: 4 })
  assert.deepEqual(report.pairedDeltas.cleanHoldP95Ms, { pairs: 1, min: -1, median: -1, max: -1 })
  assert.throws(() => summarizeRepeatedPairs([first, first]), /alternate/)
  second.single.hold += 1
  assert.throws(() => summarizeRepeatedPairs([first, second]), /paired workload/)
})
