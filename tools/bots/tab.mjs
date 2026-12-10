// Confirm real protocol round trips and permission gating for Tab completion.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createHash } from 'node:crypto'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const dir = await mkdtemp(join(tmpdir(), 'mc-local-tab-'))
const clients = []
let server, port, failure
const logs = []
let tx = 400

function op (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return { name, uuid: `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`, level: 4 }
}

async function until (predicate, message) {
  const end = performance.now() + 15_000
  while (!predicate()) {
    if (failure) throw failure
    if (performance.now() > end) throw new Error(`${message}: ${logs.slice(-8).join(' | ')}`)
    await sleep(25)
  }
}

async function complete (state, text, start, length, matches) {
  const transactionId = tx++
  const signal = AbortSignal.timeout(3000)
  const reply = (async () => {
    while (true) {
      const [packet] = await once(state.client, 'tab_complete', { signal })
      if (packet.transactionId === transactionId) return packet
    }
  })()
  state.client.write('tab_complete', { transactionId, text })
  const p = await reply
  assert.deepEqual({ start: p.start, length: p.length, matches: p.matches.map(m => m.match) },
    { start, length, matches }, `${state.version} ${state.username}: ${text}`)
  assert.ok(p.matches.every(m => m.tooltip == null))
}

try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n')
  await writeFile(join(dir, 'ops.json'), JSON.stringify(versions.map((_, i) => op(`Admin${i}`))))
  server = spawn(resolve(process.env.MC_TAB_BINARY ?? '../../target/debug/morecore'), [], {
    cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  server.once('error', e => { failure = e })
  server.once('exit', code => { failure = new Error(`Fixture exited: ${code}`) })
  for (const stream of [server.stdout, server.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      logs.push(line)
      const match = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && match) port = Number(match[1])
    })
  }
  await until(() => port, 'Fixture did not bind')
  for (const [i, version] of versions.entries()) {
    const admin = openClient(port, version, `Admin${i}`)
    const guest = openClient(port, version, `Guest${i}`)
    for (const c of [admin, guest]) c.client.on('declare_commands', data => { c.tree = data })
    clients.push(admin, guest)
  }
  await until(() => clients.every(c => c.tree && c.centerChunkReady), 'Clients did not receive tree and spawn chunks')
  for (const [i, version] of versions.entries()) {
    const [admin, guest] = clients.slice(i * 2, i * 2 + 2)
    assert.match(JSON.stringify(admin.tree), /minecraft:ask_server/, `${version}: missing server suggestion flag`)
    await complete(guest, '/ban', 1, 3, [])
    await complete(guest, '/ban A', 5, 1, [])
    await complete(admin, '/BAN', 1, 3, ['ban', 'ban-ip', 'banlist'])
    await complete(admin, 'minecraft:ban', 0, 13, ['minecraft:ban', 'minecraft:ban-ip', 'minecraft:banlist'])
    await complete(admin, '/gamemode cR', 10, 2, ['creative'])
    await complete(guest, '/msg gU', 5, 2, ['Guest0', 'Guest1', 'Guest2'])
    await complete(guest, '/msg 😀', 5, 2, [])
    await complete(admin, '/time set n', 10, 1, ['night', 'noon'])
    await complete(admin, '/tp 12 ', 7, 0, [])
    await complete(admin, '/wrong a', 7, 1, [])
    console.log(`PASS ${version}: command tree, permissions, names, UTF-16 ranges, and empty replies.`)
  }
} finally {
  for (const c of clients) if (!c.ended) c.client.end('tab test finished')
  if (server?.pid && server.exitCode === null && server.signalCode === null) {
    await new Promise(done => {
      server.once('exit', done)
      server.kill()
    })
  }
  await rm(dir, { recursive: true, force: true })
}
