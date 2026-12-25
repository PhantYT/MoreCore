// Real loopback clients observe an already stationary player for the first time.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const binary = resolve(process.env.MC_PLAYER_GROUND_BINARY ?? 'target/release/morecore')
const root = await mkdtemp(join(tmpdir(), 'mc-local-ground-baseline-'))
const clients = []
let proc, ended, failure, port, output = ''
async function until (ready, message) {
  const end = performance.now() + 10_000
  while (!ready()) {
    if (failure) throw failure
    for (const c of clients) assert.ok(!c.error, c.error)
    if (performance.now() > end) throw new Error(message + ': ' + output.slice(-1500))
    await sleep(20)
  }
}
function enter (version, name) {
  const c = openClient(port, version, name)
  clients.push(c)
  return c
}

try {
  await writeFile(join(root, 'eula.txt'), 'eula=true\n')
  await writeFile(join(root, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n')
  proc = spawn(binary, [], { cwd: root, env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' } })
  proc.once('error', error => { failure = error })
  ended = new Promise(done => proc.once('close', done))
  for (const stream of [proc.stdout, proc.stderr]) stream.on('data', chunk => {
    output += chunk
    port = Number(output.match(/Starting Minecraft server on 127\.0\.0\.1:(\d+)/)?.[1])
  })
  await until(() => port && output.includes('Done ('), 'Fixture did not bind')
  const target = enter('1.21.11', 'GroundTarget')
  let targetId
  target.client.once('login', p => { targetId = p.entityId })
  await until(() => targetId && target.centerChunkReady, 'Target not ready')
  for (const [i, version] of versions.entries()) {
    const viewer = enter(version, 'GroundViewer' + i)
    const packets = []
    viewer.client.on('packet', (p, meta) => {
      if (p.entityId === targetId) packets.push([meta.name, p])
    })
    await until(() => packets.some(([name]) => name === 'entity_metadata'), 'Target not seen')
    const [appearance, baseline] = packets
    assert.equal(appearance[0], version === '1.16.5' ? 'named_entity_spawn' : 'spawn_entity')
    assert.equal(baseline[0], 'rel_entity_move')
    const { dX, dY, dZ, onGround } = baseline[1]
    assert.deepEqual([dX, dY, dZ, onGround], [0, 0, 0, true])
    console.log(`PASS ${version}: first ground snapshot carries no movement delta.`)
  }
} finally {
  for (const c of clients) c.client.end()
  if (proc) {
    proc.kill()
    await ended
  }
  await rm(root, { recursive: true, force: true })
}
