// Three supported native wire versions, temporary loopback world only.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { spawn } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const dir = await mkdtemp(join(tmpdir(), 'mc-local-scoreboard-'))
const clients = []
let server, port, done = false
const lines = []
async function until (test, note, ms = 10_000) {
  const expiry = performance.now() + ms
  while (!test()) {
    if (done || performance.now() > expiry) throw new Error(note + '\n' + lines.slice(-4).join('\n'))
    await sleep(20)
  }
}
function offlineUuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}
function open (name, version) {
  const c = openClient(port, version, name)
  c.chatLog = []
  c.scoreEvents = []
  for (const event of ['chat', 'system_chat']) c.client.on(event, p => c.chatLog.push(JSON.stringify(p)))
  for (const kind of ['scoreboard_objective', 'scoreboard_display_objective']) {
    c.client.on(kind, packet => c.scoreEvents.push({ kind, ...packet }))
  }
  clients.push(c)
  return c
}
const expect = async (c, command, phrase) => {
  const from = c.chatLog.length
  c.client.chat(command)
  await until(() => c.chatLog.slice(from).some(message => message.includes(phrase)), command + ' did not reply ' + phrase)
}
const expectCounts = async (table) => {
  await until(() => table.every(([c, n]) => c.scoreEvents.length >= n), 'Missing scoreboard event')
  await sleep(150)
  assert.deepEqual(table.map(([c]) => c.scoreEvents.length), table.map(([, n]) => n))
}
const displayEvent = (position, name) => ({ kind: 'scoreboard_display_objective', position, name })
const objectiveEvent = (action, name) => ({ kind: 'scoreboard_objective', action, name })
function shape (events) {
  return events.map(({ kind, position, name, action }) => kind === 'scoreboard_objective'
    ? objectiveEvent(action, name) : displayEvent(position, name))
}
try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\nsimulation-distance=2\nlevel-type=minecraft:flat\n')
  await writeFile(join(dir, 'ops.json'), JSON.stringify([{ name: 'ScoreOp', uuid: offlineUuid('ScoreOp'), level: 2, bypassesPlayerLimit: false }]))
  const binary = resolve(process.env.MC_SCOREBOARD_BINARY ?? '../../target/debug/morecore')
  server = spawn(binary, [], { cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' } })
  server.on('error', e => { lines.push(e.message); done = true })
  server.on('exit', () => { done = true })
  for (const stream of [server.stdout, server.stderr]) createInterface({ input: stream }).on('line', line => {
    lines.push(line)
    if (lines.length > 40) lines.shift()
    const address = line.match(/127\.0\.0\.1:(\d+)/)
    if (/server on|Listening on/i.test(line) && address) port = Number(address[1])
  })
  await until(() => port > 0, 'Scoreboard server did not start')
  const admin = open('ScoreOp', versions[0])
  const first = open('ScoreViewA', versions[1])
  await until(() => [admin, first].every(c => c.joined && c.chunks > 0), 'Two scoreboard clients did not join')
  await expectCounts([[admin, 0], [first, 0]])
  await expect(first, '/scoreboard objectives add stolen dummy', 'command.unknown.command')
  await expect(admin, '/scoreboard objectives list', 'No scoreboard objectives.')
  await expect(admin, '/scoreboard objectives add test dummy {"text":"Visible fixture"}', 'not displayed')
  await expect(admin, '/scoreboard objectives add hidden dummy {"text":"Hidden fixture"}', 'not displayed')
  await expectCounts([[admin, 0], [first, 0]])
  await expect(admin, '/scoreboard objectives setdisplay sidebar test', 'Scoreboard updated')
  await expectCounts([[admin, 2], [first, 2]])
  for (const c of [admin, first]) {
    assert.deepEqual(shape(c.scoreEvents), [objectiveEvent(0, 'test'), displayEvent(1, 'test')])
    assert(JSON.stringify(c.scoreEvents[0].displayText).includes('Visible fixture'))
  }
  await expect(admin, '/scoreboard objectives setdisplay sidebar test', 'Scoreboard updated')
  await expectCounts([[admin, 2], [first, 2]])
  await expect(admin, '/scoreboard objectives setdisplay list test', 'Scoreboard updated')
  await expectCounts([[admin, 3], [first, 3]])
  for (const c of [admin, first]) assert.deepEqual(shape(c.scoreEvents.slice(2)), [displayEvent(0, 'test')])
  const late = open('ScoreViewB', versions[2])
  await until(() => late.joined && late.chunks > 0, 'Active display join did not complete')
  await expectCounts([[admin, 3], [first, 3], [late, 3]])
  assert.deepEqual(shape(late.scoreEvents), [objectiveEvent(0, 'test'), displayEvent(0, 'test'), displayEvent(1, 'test')])
  assert(JSON.stringify(late.scoreEvents[0].displayText).includes('Visible fixture'))
  await expect(admin, '/scoreboard objectives setdisplay list missing', 'No such scoreboard objective')
  await expectCounts([[admin, 3], [first, 3], [late, 3]])
  await expect(admin, '/scoreboard objectives setdisplay sidebar', 'Scoreboard updated')
  await expectCounts([[admin, 4], [first, 4], [late, 4]])
  for (const c of [admin, first, late]) assert.deepEqual(shape(c.scoreEvents.slice(3)), [displayEvent(1, '')])
  await expect(admin, '/scoreboard objectives remove test', 'Scoreboard updated')
  await expectCounts([[admin, 6], [first, 6], [late, 6]])
  for (const c of [admin, first, late]) {
    assert.deepEqual(shape(c.scoreEvents.slice(4)), [displayEvent(0, ''), objectiveEvent(1, 'test')])
  }
  late.client.end('reconnect fixture')
  await until(() => lines.some(line => line.includes('ScoreViewB left the game')), 'Old scoreboard session not gone')
  const rejoin = open('ScoreViewB', versions[2])
  await until(() => rejoin.joined && rejoin.chunks > 0, 'Cleared display rejoin did not complete')
  await expect(admin, '/scoreboard objectives remove hidden', 'Scoreboard updated')
  await expectCounts([[admin, 6], [first, 6], [rejoin, 0]])
  console.log('PASS 1.16.5/1.21.4/1.21.11: operator-only dummy objectives, no default or hidden traffic, active-only deduplicated join snapshot and ordered show/clear/remove.')
} finally {
  for (const c of clients) if (!c.ended) c.client.end('scoreboard test finished')
  if (server && !done) {
    server.stdin.end('stop\n')
    for (let i = 0; i < 30 && !done; i++) await sleep(100)
    if (!done) server.kill()
  }
  await rm(dir, { recursive: true, force: true })
}
