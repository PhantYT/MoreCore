import { parentPort, workerData } from 'node:worker_threads'
import { openClient } from './local-client.mjs'
import { makePlan } from './worker-topology.mjs'

const { worker, workers, players, waveSize, port } = workerData
const { cohort, waves } = makePlan(players, workers, waveSize)
if (!Number.isInteger(worker) || worker < 0 || worker >= workers ||
    !Number.isInteger(port) || port < 1 || port > 65_535) throw new RangeError('Bad loopback fixture configuration')

const clients = new Map()
const reader = (client, onPosition) => {
  client.on('position', onPosition)
  client.on('map_chunk', onPosition)
  return () => {
    client.off('position', onPosition)
    client.off('map_chunk', onPosition)
  }
}
let nextWave = 0
let pending = 0
let closing = false
const post = (type, payload = {}) => parentPort.postMessage({ type, ...payload })

function open (id) {
  const spec = cohort[id]
  if (!spec || spec.worker !== worker || clients.has(id)) throw new Error('Unexpected client assignment')
  const c = openClient(port, spec.version, spec.name)
  const entry = { spec, c, initialReady: false }
  clients.set(id, entry)
  const stop = reader(c.client, () => {
    if (entry.initialReady || !c.joined || c.chunks === 0 || c.x !== 0.5 || !c.centerChunkReady) return
    entry.initialReady = true
    stop()
    post('joined', { id })
  })
  c.client.once('end', reason => {
    stop()
    if (!closing) post('ended', { id, reason: String(reason ?? c.error ?? 'connection closed').slice(0, 100) })
  })
}

function dispatch (waveIndex, ids) {
  if (waveIndex !== nextWave || pending !== 0) throw new Error('Worker wave ordering invalid')
  const ours = waves[waveIndex]?.byWorker[worker]
  if (!ours || ids.length !== ours.length || ids.some((id, i) => id !== ours[i])) throw new Error('Worker wave cohort mismatch')
  nextWave++
  for (const id of ids) {
    const { c, spec, initialReady } = clients.get(id) ?? {}
    if (!initialReady || c.ended) throw new Error('Assigned fixture client is not available')
    pending++
    const row = { id, sentAt: undefined, positionAt: undefined, readyAt: undefined }
    const stop = reader(c.client, () => {
      if (c.x !== spec.x || row.sentAt === undefined) return
      row.positionAt ??= performance.now()
      if (!c.centerChunkReady || row.readyAt !== undefined) return
      row.readyAt = performance.now()
      stop()
      pending--
      post('moved', { waveIndex, row })
    })
    row.sentAt = performance.now()
    c.client.chat(`/tp ${spec.x} 4 0.5`)
  }
}

parentPort.on('message', message => {
  try {
    switch (message.type) {
      case 'ping':
        post('pong', { serial: message.serial, workerAt: performance.now(), workerTimeOrigin: performance.timeOrigin })
        break
      case 'open':
        open(message.id)
        break
      case 'dispatch':
        dispatch(message.waveIndex, message.ids)
        break
      case 'stop':
        closing = true
        for (const { c } of clients.values()) c.client.end()
        parentPort.close()
        break
      default:
        throw new Error('Unknown fixture command')
    }
  } catch (e) {
    post('fatal', { error: String(e.message).slice(0, 100) })
  }
})
post('workerReady')
