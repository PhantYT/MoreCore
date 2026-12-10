import { Worker } from 'node:worker_threads'
import { once } from 'node:events'
import { setTimeout as sleep } from 'node:timers/promises'
import { checkWaveDispatch, createWaveGate, makePlan, verifyClock } from './worker-topology.mjs'

const WAIT_MS = 15
const RELEASE_LEAD_MS = 50
const CONTROL_MAX_MS = 10_000
const LIMITS = { timeout: CONTROL_MAX_MS }
const now = () => performance.now()

async function receive (worker) {
  const [msg] = await once(worker, 'message', { signal: AbortSignal.timeout(LIMITS.timeout) })
  return msg
}

export async function makeDriverPool ({ players, workers, waveSize, port }) {
  const plan = makePlan(players, workers, waveSize)
  const threads = []
  const clocks = []
  const joined = new Set(), moved = new Set()
  let failure
  let gate, waveIndex = -1
  let armed = new Set(), released = new Set()
  let closing = false
  const stop = async () => {
    closing = true
    for (const w of threads) w.postMessage({ type: 'stop' })
    await Promise.all(threads.map(async w => {
      if (w.threadId < 0) return
      try { await once(w, 'exit', { signal: AbortSignal.timeout(2_000) }) }
      catch { await w.terminate() }
    }))
  }
  try {
    for (let worker = 0; worker < workers; worker++) {
      const w = new Worker(new URL('./worker-runtime.mjs', import.meta.url), {
        execArgv: [],
        workerData: { worker, workers, players, waveSize, port }
      })
      threads.push(w)
      w.on('error', e => { failure ??= e })
      w.on('exit', code => { if (!closing) failure ??= new Error(`Fixture worker exited (${code})`) })
      const ready = await receive(w)
      if (ready.type !== 'workerReady') throw new Error('Worker rejected fixture setup')
      const pings = []
      for (let serial = 0; serial < 8; serial++) {
        const sentAt = now()
        w.postMessage({ type: 'ping', serial })
        const pong = await receive(w)
        const receivedAt = now()
        if (pong.type !== 'pong' || pong.serial !== serial) throw new Error('Unexpected clock response')
        pings.push({ ...pong, sentAt, receivedAt })
      }
      clocks.push(verifyClock(performance.timeOrigin,pings))
      w.on('message', message => {
        if (closing) return
        try {
          if (message.type === 'joined') {
            if (plan.cohort[message.id]?.worker !== worker || joined.has(message.id)) throw new Error('Unexpected join')
            joined.add(message.id)
          } else if (message.type === 'armed') {
            if (message.waveIndex !== waveIndex || armed.has(worker)) throw new Error('Unexpected arm acknowledgement')
            armed.add(worker)
          } else if (message.type === 'released') {
            if (message.waveIndex !== waveIndex || !armed.has(worker) || released.has(worker)) {
              throw new Error('Unexpected shared release acknowledgement')
            }
            released.add(worker)
          } else if (message.type === 'moved') {
            if (message.waveIndex !== waveIndex || moved.has(message.row.id)) throw new Error('Unexpected wave arrival')
            gate.accept(worker, message.row)
            moved.add(message.row.id)
          } else if (message.type === 'ended' || message.type === 'fatal') {
            throw new Error(message.reason ?? message.error)
          } else {
            throw new Error('Unexpected worker result')
          }
        } catch (e) { failure ??= e }
      })
    }
    const wait = async (condition, deadline) => {
      while (!condition()) {
        if (failure) throw failure
        const elapsed = deadline - now()
        if (elapsed <= 0) throw new Error('Driver fixture exceeded bound')
        await sleep(Math.min(WAIT_MS, elapsed))
      }
      if (failure) throw failure
    }
    return {
      plan, clocks,
      open (id) { threads[plan.cohort[id].worker].postMessage({ type: 'open', id }) },
      check () { if (failure) throw failure },
      waitJoined (deadline) { return wait(() => joined.size === players, deadline) },
      async transfer (deadline) {
        const records = [], dispatchWindows = []
        for (const [index, wave] of plan.waves.entries()) {
          waveIndex = index
          gate = createWaveGate(wave, id => plan.cohort[id].worker)
          armed = new Set()
          released = new Set()
          for (const [worker, ids] of wave.byWorker.entries()) {
            threads[worker].postMessage({ type: 'arm', waveIndex, ids })
          }
          await wait(() => armed.size === workers, deadline)
          const epoch = now() + RELEASE_LEAD_MS
          if (epoch >= deadline) throw new Error('No time remaining for a bounded wave release')
          for (const w of threads) w.postMessage({ type: 'release', waveIndex, epoch })
          await wait(() => gate.complete() && released.size === workers, deadline)
          const rows = gate.results()
          records.push(rows)
          dispatchWindows.push(checkWaveDispatch(rows, epoch))
        }
        return { records, dispatchWindows }
      },
      stop
    }
  } catch (e) {
    await stop()
    throw e
  }
}
