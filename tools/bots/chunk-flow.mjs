// Confirm that a real protocol client requesting 0.25 chunks/tick is not sent 1 per tick.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mc from 'minecraft-protocol'

const cwd = await mkdtemp(join(tmpdir(), 'mc-chunk-flow-'))
const binary = process.env.MC_CHUNK_BINARY
  ? resolve(process.env.MC_CHUNK_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
let server
let closed
let clients = []
let log = []
try {
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n')
  server = spawn(binary, [], { cwd, env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' } })
  let serverError, exit, port, ready
  server.on('error', error => { serverError = error })
  server.stdin.on('error', error => { serverError ??= error })
  closed = new Promise(resolve => server.once('close', (code, signal) => resolve((exit = { code, signal }))))
  for (const stream of [server.stdout, server.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      log.push(line)
      const address = line.match(/127\.0\.0\.1:(\d+)/)
      if (address && /server on|Listening on/i.test(line)) port = Number(address[1])
      if (line.includes('Done (')) ready = true
    })
  }
  for (let n = 0; !(port && ready) && n < 300; n++) {
    if (serverError || exit) break
    await sleep(50)
  }
  assert.ok(port && ready, serverError?.message ?? 'fixture failed to start')

  await Promise.all(['1.21.4', '1.21.11'].map((version, index) => new Promise((resolve, reject) => {
    const client = mc.createClient({ host: '127.0.0.1', port, version, username: `ChunkFlow${index}`, auth: 'offline' })
    clients.push(client)
    const marks = []
    let batch = 0, finished = false
    const limit = setTimeout(() => fail(new Error(`${version} timed out`)), 7000)
    function fail (err) {
      if (finished) return
      finished = true
      clearTimeout(limit)
      reject(err)
    }
    client.on('error', fail)
    client.on('end', reason => fail(new Error(`${version} disconnected: ${reason}`)))
    client.on('position', p => client.write('teleport_confirm', { teleportId: p.teleportId }))
    client.on('chunk_batch_start', () => { batch = 0 })
    client.on('map_chunk', () => { batch++ })
    client.on('chunk_batch_finished', () => {
      try {
        marks.push(performance.now())
        if (marks.length === 1) {
          assert.equal(batch, 9, `${version}: initial default allowance`)
          if (version === '1.21.11') client.write('player_loaded', {})
        } else {
          assert.equal(batch, 1, `${version}: fractional allowance per batch`)
        }
        client.write('chunk_batch_received', { chunksPerTick: 0.25 })
        if (marks.length < 6) return
        // At least 20 ticks separate the first and sixth batch. Allow timing jitter;
        // the old forced credit sent them all in ~250 ms instead of ~1 second.
        assert.ok(marks[5] - marks[0] >= 800, `${version}: fractional rate bypassed`)
        console.log(`PASS ${version}: five slow batches after ${Math.round(marks[5] - marks[0])} ms`)
        finished = true
        clearTimeout(limit)
        resolve()
      } catch (error) {
        fail(error)
      }
    })
  })))
  for (const client of clients) client.end()
  clients = []
  server.stdin.end('stop\n')
  const timer = setTimeout(() => server.kill('SIGKILL'), 5000)
  try {
    assert.deepEqual(await closed, { code: 0, signal: null })
  } finally {
    clearTimeout(timer)
  }
} catch (error) {
  console.error(log.slice(-20).join('\n'))
  throw error
} finally {
  for (const client of clients) client.end()
  if (closed) {
    server.kill()
    const timer = setTimeout(() => server.kill('SIGKILL'), 5000)
    await closed
    clearTimeout(timer)
  }
  await rm(cwd, { force: true, recursive: true })
}
