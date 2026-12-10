// Verify the real server.properties timeout on loopback with every supported client version.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const dir = await mkdtemp(join(tmpdir(), 'mc-local-idle-'))
const clients = []
let server, port, failure
const quit = new AbortController()

async function until (ready, ms, message) {
  const end = performance.now() + ms
  while (!ready()) {
    if (failure) throw failure
    if (performance.now() > end) throw new Error(message)
    await sleep(50)
  }
}

try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\nplayer-idle-timeout=1\n')
  server = spawn(resolve(process.env.MC_IDLE_BINARY ?? '../../target/debug/morecore'), [], {
    cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  server.once('error', e => { failure = e })
  server.once('exit', code => { failure = new Error(`Fixture exited: ${code}`) })
  for (const stream of [server.stdout, server.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      const match = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && match) port = Number(match[1])
    })
  }
  await until(() => port, 10_000, 'Fixture did not bind')
  const idle = versions.map((v, i) => openClient(port, v, `idle_${i}`))
  const active = versions.map((v, i) => openClient(port, v, `active_${i}`))
  clients.push(...idle, ...active)
  await until(() => clients.every(c => c.joined && c.chunks > 0), 15_000, 'Clients did not join and receive chunks')
  const started = performance.now()
  const sendLook = (c, yaw) => {
    if (!c.ended) c.client.write('look', { yaw, pitch: 0, onGround: true, flags: { onGround: true, hasHorizontalCollision: false } })
  }
  let yaw = 0
  const heartbeat = async () => {
    while (!quit.signal.aborted) {
      idle.forEach(c => sendLook(c, 0))
      yaw ^= 30
      active.forEach(c => sendLook(c, yaw))
      await sleep(1000, undefined, { signal: quit.signal })
    }
  }
  const moving = heartbeat().catch(e => { if (!quit.signal.aborted) failure = e })
  try {
    await until(() => idle.every(c => c.ended), 72_000, 'Idle clients stayed connected')
    assert.ok(performance.now() - started > 54_000, 'Timeout fired too early')
    for (const c of idle) assert.match(c.error, /multiplayer\.disconnect\.idling/, `Wrong disconnect reason: ${c.version}`)
    for (const c of active) assert.equal(c.ended, false, `Active client disconnected: ${c.version} (${c.error})`)
    console.log('Idle timeout: identical look packets do not reset it; turning clients stayed connected on all 3 versions.')
  } finally {
    quit.abort()
    await moving
  }
} finally {
  for (const c of clients) if (!c.ended) c.client.end('idle test finished')
  if (server?.pid && server.exitCode === null && server.signalCode === null) {
    await new Promise(done => {
      server.once('exit', done)
      server.kill()
    })
  }
  await rm(dir, { recursive: true, force: true })
}
