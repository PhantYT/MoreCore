const VERSIONS = ['1.16.5', '1.21.4', '1.21.11']
const MIN_CLIENTS = 2
const MAX_CLIENTS = 128
const MAX_CLOCK_RTT_MS = 10

// One and two means worker threads in BOTH legs; the coordinator is never
// a socket client. Only ownership changes, not global client IDs, versions,
// positions or wave gates. Preserve each worker's order within each wave.
export function makePlan (clients, workerCount, waveSize) {
  if (!Number.isInteger(clients) || clients < MIN_CLIENTS || clients > MAX_CLIENTS ||
      ![1, 2].includes(workerCount) || !Number.isInteger(waveSize) || waveSize < 1 || waveSize > clients) {
    throw new RangeError('Worker trial requires 2..128 clients, 1..2 workers, and bounded nonempty waves')
  }
  const cohort = Array.from({ length: clients }, (_, id) => ({
    id, version: VERSIONS[id % VERSIONS.length], name: `load_${id}`, worker: id % workerCount,
    destinationGroup: id % 8, x: (id % 8) * 1024 + 0.5
  }))
  const moving = cohort.filter(c => c.destinationGroup !== 0)
  const waves = []
  for (let i = 0; i < moving.length; i += waveSize) {
    const rows = moving.slice(i, i + waveSize)
    waves.push({
      ids: rows.map(c => c.id),
      byWorker: Array.from({ length: workerCount }, (_, w) => rows.filter(c => c.worker === w).map(c => c.id))
    })
  }
  return { cohort, workerCount, waveSize, waves }
}

// Assert worker and coordinator timeOrigin plus same-clock causal bracket.
// A short RTT verifies calibration quality; no uncertain offset is subtracted.
export function verifyClock (mainTimeOrigin, pings) {
  if (!Number.isFinite(mainTimeOrigin) || pings.length < 3) throw new RangeError('Insufficient clock evidence')
  let bestRttMs = Infinity
  for (const ping of pings) {
    const { sentAt, receivedAt, workerAt, workerTimeOrigin } = ping
    if (workerTimeOrigin !== mainTimeOrigin || ![sentAt, receivedAt, workerAt].every(Number.isFinite) ||
        workerAt < sentAt || workerAt > receivedAt) throw new Error('Coordinator and worker clocks do not share the verified bracket')
    bestRttMs = Math.min(bestRttMs, receivedAt - sentAt)
  }
  if (bestRttMs > MAX_CLOCK_RTT_MS) throw new Error('Clock ping uncertainty exceeds 10 ms')
  return { pings: pings.length, bestRttMs }
}

// Phase-owned gate: a worker response can satisfy only exactly the wave and
// client ID it owns. More than one position/chunk packet may normally arrive,
// but only the first matching readiness is exported from a driver.
export function createWaveGate (wave, expectedWorkerFor) {
  const waiting = new Set(wave.ids)
  const ready = new Map()
  return {
    accept (worker, row) {
      if (!waiting.has(row.id) || expectedWorkerFor(row.id) !== worker ||
          ![row.sentAt, row.positionAt, row.readyAt].every(Number.isFinite) ||
          row.sentAt > row.positionAt || row.positionAt > row.readyAt) {
        throw new Error('Unexpected, duplicate, or unordered wave acknowledgement')
      }
      waiting.delete(row.id)
      ready.set(row.id, row)
    },
    complete () { return waiting.size === 0 },
    results () {
      if (waiting.size !== 0) throw new Error('Wave gate incomplete')
      return wave.ids.map(id => ready.get(id))
    }
  }
}

// Uses actual worker send stamps, never the requested release alone.
export function checkWaveDispatch (rows, releaseAt, toleranceMs = 10) {
  if (!Number.isFinite(releaseAt) || !Number.isFinite(toleranceMs) ||
      toleranceMs <= 0 || !rows.length || rows.some(r => !Number.isFinite(r.sentAt))) {
    throw new RangeError('Bad wave release timing')
  }
  const stamps = rows.map(r => r.sentAt)
  const earliest = Math.min(...stamps), latest = Math.max(...stamps)
  return {
    earliestDelayMs: earliest - releaseAt,
    latestDelayMs: latest - releaseAt,
    sendSpanMs: latest - earliest,
    valid: earliest >= releaseAt && latest - releaseAt <= toleranceMs && latest - earliest <= toleranceMs
  }
}

// A host timer can wake early from rounding; never send before the epoch.
export function atRelease (target, action, clock = () => performance.now(), schedule = setTimeout, cancel = clearTimeout) {
  let timer
  let stopped = false
  const tick = () => {
    if (stopped) return
    const left = target - clock()
    if (left > 0) timer = schedule(tick, Math.max(1, Math.ceil(left)))
    else action()
  }
  tick()
  return () => { stopped = true; if (timer !== undefined) cancel(timer) }
}
