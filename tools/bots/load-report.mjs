// Scheduling and reporting helpers for the bounded loopback load fixture.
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
  for (const [mode, leg] of Object.entries(legs)) {
    const expectedWorkers = mode === 'regions' ? regions.tickWorkers : 1
    const expectedRegions = mode === 'regions' ? groups.length : 1
    const redistribution = leg.redistribution
    if (leg.mode !== mode || leg.topology !== 'spread' || leg.count !== count || leg.hold !== regions.hold ||
        leg.tickWorkers !== regions.tickWorkers || leg.spreadWaveSize !== waves ||
        Array.isArray(leg.slowTicks) !== expectedTelemetry ||
        leg.result?.players !== count || leg.result.regions !== expectedRegions || leg.result.workers !== expectedWorkers ||
        redistribution?.players !== count || redistribution.movedClients !== movedClients ||
        JSON.stringify(redistribution.destinationGroupCounts) !== JSON.stringify(groups) ||
        JSON.stringify(redistribution.waveSizes) !== JSON.stringify(expectedWaves)) {
      throw new Error(`The ${mode} run did not match the paired workload`)
    }
  }
  const workload = { players: count, holdSeconds: regions.hold, configuredTickWorkers: regions.tickWorkers, movedClients, destinationGroupCounts: groups, waveSizes: expectedWaves }
  if (!expectedTelemetry) return { workload }
  const observed = Object.fromEntries(Object.entries(legs).map(([mode, leg]) => [mode, observedRedistribution(leg.slowTicks)]))
  const regionalBatches = observed.regions.globalTasksPerObservedTick
  const singleBatches = observed.single.globalTasksPerObservedTick
  const matchingObservedGlobalTaskBatches = regionalBatches?.length > 0 && singleBatches?.length > 0
    ? JSON.stringify(regionalBatches) === JSON.stringify(singleBatches) : null
  return {
    workload,
    slowTickSamples: {
      minimumTickUs: 50_000,
      capPerRun: 16,
      completePhaseTotals: false,
      matchingObservedGlobalTaskBatches,
      ...observed
    }
  }
}
