import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Worker } from 'node:worker_threads'
import { once } from 'node:events'
import { atRelease, checkWaveDispatch, createWaveGate, makePlan, verifyClock } from './worker-topology.mjs'

test('1 and 2 workers preserve 128 identities, three versions, eight groups and 7x16 gates', () => {
  const a = makePlan(128, 1, 16)
  const b = makePlan(128, 2, 16)
  const unassign = p => p.cohort.map(({ worker, ...row }) => row)
  assert.deepEqual(unassign(a), unassign(b))
  assert.deepEqual(a.waves.map(w => w.ids), b.waves.map(w => w.ids))
  assert.equal(a.waves.length, 7)
  assert(a.waves.every(w => w.ids.length === 16))
  const ids = b.waves.flatMap(w => w.byWorker.flat())
  assert.equal(ids.length, 112)
  assert.equal(new Set(ids).size, 112)
  assert(ids.every(id => id % 8 !== 0))
  assert.deepEqual(Array.from({ length: 8 }, (_, g) => b.cohort.filter(c => c.destinationGroup === g).length), Array(8).fill(16))
  assert.throws(() => makePlan(129, 2, 16), RangeError)
})

test('gate rejects early reads, wrong owners, duplicates and backwards stamps', () => {
  const { waves } = makePlan(17, 2, 5)
  const gate = createWaveGate(waves[0], id => id % 2)
  assert.throws(() => gate.results(), /incomplete/)
  const row = { id: waves[0].ids[0], sentAt: 1, positionAt: 2, readyAt: 3 }
  assert.throws(() => gate.accept(1 - (row.id % 2), row), /Unexpected/)
  assert.throws(() => gate.accept(row.id % 2, { ...row, positionAt: 4 }), /unordered/)
  gate.accept(row.id % 2, row)
  assert.throws(() => gate.accept(row.id % 2, row), /duplicate/)
  for (const id of waves[0].ids.slice(1).reverse()) gate.accept(id % 2, { ...row, id })
  assert(gate.complete())
  assert.deepEqual(gate.results().map(r => r.id), waves[0].ids)
})

test('actual two-worker shared timeOrigin passes causal monotonic calibration without sockets', async () => {
  const stub = `const {parentPort} = require('node:worker_threads'); parentPort.on('message', () => parentPort.postMessage({
    workerAt: performance.now(), workerTimeOrigin: performance.timeOrigin
  }));`
  for (const worker of [new Worker(stub, {eval: true}), new Worker(stub, {eval: true})]) {
    const pings = []
    try {
      for (let i = 0; i < 8; i++) {
        const sentAt = performance.now()
        worker.postMessage(null)
        const [response] = await once(worker, 'message')
        pings.push({ ...response, sentAt, receivedAt: performance.now() })
      }
      const result = verifyClock(performance.timeOrigin,pings)
      assert(result.bestRttMs <= 10)
      assert.throws(() => verifyClock(performance.timeOrigin,pings.map(p => ({ ...p, workerAt: p.sentAt - 1 }))), /bracket/)
    } finally { await worker.terminate() }
  }
})

test('share a deadline while correcting early wakes and allowing cancellation', () => {
  let now = 15, timer, sent = 0, cleared = 0
  const scheduled = []
  const schedule = (fn, delay) => { timer = fn; scheduled.push(delay); return scheduled.length }
  const cancel = atRelease(20, () => { sent++ }, () => now, schedule, () => { cleared++ })
  assert.deepEqual(scheduled, [5])
  now = 18.5; timer()
  assert.deepEqual(scheduled, [5, 2])
  assert.equal(sent, 0)
  now = 20; timer()
  assert.equal(sent, 1)
  cancel()
  assert.equal(cleared, 1)
  const cancelAgain = atRelease(25, () => { sent++ }, () => now, schedule, () => { cleared++ })
  cancelAgain()
  now = 50; timer()
  assert.equal(sent, 1)
})

test('actual send stamps gate the comparison, not the scheduler promise', () => {
  const report = actual => checkWaveDispatch(actual.map(sentAt => ({ sentAt })), 100)
  assert.deepEqual(report([104, 100, 110]), { earliestDelayMs: 0, latestDelayMs: 10, sendSpanMs: 10, valid: true })
  assert.equal(report([99, 100]).valid, false)
  assert.equal(report([160, 161]).valid, false) // tightly grouped, but all missed the deadline
  assert.equal(report([100, 111]).valid, false)
  assert.throws(() => report([NaN]), /release timing/)
})
