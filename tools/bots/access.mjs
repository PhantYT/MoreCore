// Startup access lists are exercised against a private loopback fixture only.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const fixtures = [
  { prefix: 'allow', joined: true, whitelist: true },
  { prefix: 'operator', joined: true, op: true },
  { prefix: 'outsider', reason: /not_whitelisted/ },
  { prefix: 'ban', reason: /banned\.reason.*permanent fixture/, whitelist: true, expires: 'forever' },
  { prefix: 'temp', reason: /banned\.reason.*temporary fixture/, op: true, expires: '2099-12-10 09:00:00 +0300' },
  { prefix: 'expired', joined: true, whitelist: true, expires: '2000-12-10 09:00:00 +0300' },
  { prefix: 'ipBan', reason: /banned_ip\.reason.*address fixture/, whitelist: true, source: '127.0.0.2' }
]
const testCap = process.env.MC_ACCESS_CAP_BYPASS === '1'
const capacityFixtures = [
  { prefix: 'CapOrdinary', reason: /server_full/ },
  { prefix: 'CapUnflagged', op: true, reason: /server_full/ },
  { prefix: 'CapFlagged', op: true, bypass: true, joined: true },
  { prefix: 'CapBanned', op: true, bypass: true, expires: 'forever', reason: /banned\.reason.*permanent fixture/ },
  { prefix: 'CapIpBanned', op: true, bypass: true, source: '127.0.0.2', reason: /banned_ip\.reason.*address fixture/ }
]
const cases = versions.flatMap((version, i) => (testCap ? capacityFixtures : fixtures)
  .map(f => ({ ...f, version, name: `${f.prefix}_${i}` })))

function profile (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return { name, uuid: `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}` }
}

const dir = await mkdtemp(join(tmpdir(), 'mc-local-access-'))
const clients = []
let server, port, failure
async function until (ready, ms, message) {
  const end = performance.now() + ms
  while (!ready()) {
    if (failure) throw failure
    if (performance.now() > end) throw new Error(message)
    await sleep(50)
  }
}

try {
  const writeJson = (file, value) => writeFile(join(dir, file), JSON.stringify(value))
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'),
    'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n' +
    (testCap ? 'white-list=false\nmax-players=1\n' : 'white-list=true\n'))
  await writeJson('whitelist.json', cases.filter(c => c.whitelist).map(c => profile(c.name)))
  await writeJson('ops.json', cases.filter(c => c.op).map(c => ({
    ...profile(c.name), level: 4, ...(c.bypass ? { bypassesPlayerLimit: true } : {})
  })))
  await writeJson('banned-players.json', cases.filter(c => c.expires).map(c => ({
    ...profile(c.name), expires: c.expires, source: 'Test',
    reason: c.expires === 'forever' ? 'permanent fixture' : 'temporary fixture'
  })))
  await writeJson('banned-ips.json', [
    { ip: '::ffff:127.0.0.2', expires: 'forever', reason: 'address fixture' },
    { ip: '127.0.0.1', expires: '2000-01-01 00:00:00 +0000', reason: 'expired address' }
  ])
  server = spawn(resolve(process.env.MC_ACCESS_BINARY ?? '../../target/debug/morecore'), [], {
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
  let occupant
  if (testCap) {
    occupant = openClient(port, versions[0], 'CapOccupant')
    clients.push(occupant)
    await until(() => occupant.ended || occupant.centerChunkReady, 15_000, 'Capacity occupant did not finish login')
    assert.ok(occupant.joined && occupant.centerChunkReady && !occupant.ended, occupant.error)
  }
  const attempts = cases.map(c => openClient(port, c.version, c.name, c.source))
  clients.push(...attempts)
  await until(() => attempts.every(c => c.ended || c.centerChunkReady), 15_000, 'Client attempts did not complete')
  for (const [i, expected] of cases.entries()) {
    const c = attempts[i]
    if (expected.joined) {
      assert.ok(c.joined && c.centerChunkReady && !c.ended, `${c.version} ${c.username} did not enter: ${c.error}`)
    } else {
      assert.ok(c.ended && !c.joined && c.chunks === 0, `${c.version} ${c.username} got past login`)
      assert.match(c.error ?? '', expected.reason, `${c.version} ${c.username} gave the wrong reason`)
    }
  }
  if (testCap) {
    assert.ok(occupant && !occupant.ended, 'Flagged joins must not displace the current player')
    console.log(`Login capacity: ${cases.length} verified outcomes on all 3 versions; occupant stayed and bans prevailed.`)
  } else {
    console.log(`Login access: ${cases.length} verified outcomes on all 3 versions.`)
  }
} finally {
  for (const c of clients) if (!c.ended) c.client.end('access test finished')
  if (server?.pid && server.exitCode === null && server.signalCode === null) {
    await new Promise(done => {
      server.once('exit', done)
      server.kill()
    })
  }
  await rm(dir, { recursive: true, force: true })
}
