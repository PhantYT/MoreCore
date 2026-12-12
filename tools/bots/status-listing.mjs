// Test only the owned temporary server. It never uses configured external destinations.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import mc from 'minecraft-protocol'
import { openClient, versions } from './local-client.mjs'

const dir = await mkdtemp(join(tmpdir(), 'mc-local-status-listing-'))
const host = '127.0.0.1'
const binary = resolve(process.env.MC_STATUS_LISTING_BINARY ?? '../../target/debug/morecore')
const clients = []
let server, port, failure

async function until (read, ready, message) {
  const end = performance.now() + 8_000
  let value
  do {
    if (failure) throw failure
    value = await read()
    if (ready(value)) return value
    await sleep(50)
  } while (performance.now() < end)
  assert.fail(`${message}: ${JSON.stringify(value)}`)
}

const ping = async version => {
  const status = await mc.ping({ host, port, version, closeTimeout: 2_000, noPongTimeout: 2_000 })
  return { online: status.players.online, names: (status.players.sample ?? []).map(player => player.name).sort() }
}

function update (client, listed) {
  client.client.write('settings', {
    locale: 'en_us', viewDistance: 2, chatFlags: 0, chatColors: true, skinParts: 127,
    mainHand: 1, enableTextFiltering: false, enableServerListing: listed, particleStatus: 0
  })
}

async function expectNames (names, label) {
  names.sort()
  for (const version of versions) {
    await until(
      () => ping(version),
      got => got.online === 3 && got.names.length === names.length && names.every((name, i) => got.names[i] === name),
      `${label}: ${version} returned the wrong online count or sample`
    )
  }
  assert.ok(clients.every(client => !client.ended), 'Changing listing must not disconnect anyone')
}

try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n')
  server = spawn(binary, [], {
    cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  server.once('error', error => { failure = error })
  server.once('exit', code => { failure = new Error(`Fixture exited: ${code}`) })
  for (const stream of [server.stdout, server.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      const match = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && match) port = Number(match[1])
    })
  }
  await until(() => port, Boolean, 'Fixture did not bind')

  const legacy = openClient(port, '1.16.5', 'legacy_listed')
  const muted = openClient(port, '1.21.4', 'modern_hidden', host, { enableServerListing: false })
  const listed = openClient(port, '1.21.11', 'modern_listed')
  clients.push(legacy, muted, listed)
  await until(
    () => clients.map(c => ({ joined: c.joined, chunks: c.chunks, error: c.error })),
    states => states.every(c => c.joined && c.chunks > 0),
    'Clients did not join and receive chunks'
  )

  await expectNames(['legacy_listed', 'modern_listed'], 'initial configuration preference')
  update(muted, true)
  await expectNames(['legacy_listed', 'modern_hidden', 'modern_listed'], 'live opt-in')
  update(listed, false)
  await expectNames(['legacy_listed', 'modern_hidden'], 'live opt-out')
  console.log('Status listing: initial and live preferences verified on all three supported protocols.')
} finally {
  for (const client of clients) if (!client.ended) client.client.end('status listing test finished')
  if (server?.pid && server.exitCode === null && server.signalCode === null) {
    await new Promise(done => {
      server.once('exit', done)
      server.kill()
    })
  }
  await rm(dir, { recursive: true, force: true })
}
