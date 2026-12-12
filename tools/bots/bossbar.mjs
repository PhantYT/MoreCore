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

const dir = await mkdtemp(join(tmpdir(), 'mc-local-bossbar-'))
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
  c.barEvents = []
  for (const event of ['chat', 'system_chat']) c.client.on(event, p => c.chatLog.push(JSON.stringify(p)))
  c.client.on('boss_bar', packet => c.barEvents.push(packet))
  clients.push(c)
  return c
}
const expect = async (c, command, phrase) => {
  const from = c.chatLog.length
  c.client.chat(command)
  await until(() => c.chatLog.slice(from).some(message => message.includes(phrase)), command + ' did not reply ' + phrase)
}
const expectCounts = async (table) => {
  await until(() => table.every(([c, n]) => c.barEvents.length >= n), 'Missing targeted boss event')
  await sleep(150)
  assert.deepEqual(table.map(([c]) => c.barEvents.length), table.map(([, n]) => n))
}
const assertAdd = (packet, uuid, title, progress = 0) => {
  assert.equal(packet.action, 0)
  assert.equal(packet.entityUUID, uuid)
  assert.equal(packet.health, progress)
  assert.equal(packet.color, 6)
  assert.equal(packet.dividers, 0)
  assert.equal(packet.flags, 0)
  assert(JSON.stringify(packet.title).includes(title))
}
const assertRemove = (packet, uuid) => {
  assert.equal(packet.action, 1)
  assert.equal(packet.entityUUID, uuid)
  assert.equal(packet.title, undefined)
}
try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\nsimulation-distance=2\nlevel-type=minecraft:flat\n')
  await writeFile(join(dir, 'ops.json'), JSON.stringify([{ name: 'BossOp', uuid: offlineUuid('BossOp'), level: 2, bypassesPlayerLimit: false }]))
  const binary = resolve(process.env.MC_BOSSBAR_BINARY ?? '../../target/debug/morecore')
  server = spawn(binary, [], { cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' } })
  server.on('error', e => { lines.push(e.message); done = true })
  server.on('exit', () => { done = true })
  for (const stream of [server.stdout, server.stderr]) createInterface({ input: stream }).on('line', line => {
    lines.push(line)
    if (lines.length > 40) lines.shift()
    const address = line.match(/127\.0\.0\.1:(\d+)/)
    if (/server on|Listening on/i.test(line) && address) port = Number(address[1])
  })
  await until(() => port > 0, 'Boss bar server did not start')
  const admin = open('BossOp', versions[0])
  const first = open('BossViewA', versions[1])
  let last = open('BossViewB', versions[2])
  await until(() => [admin, first, last].every(c => c.joined && c.chunks > 0), 'Three boss bar clients did not join')
  assert.deepEqual([admin, first, last].map(c => c.barEvents.length), [0, 0, 0])
  const id = 'morecore:trial'
  await expect(first, `/bossbar add ${id} {"text":"Spoof"}`, 'command.unknown.command')
  await expect(admin, '/bossbar list', 'No boss bars.')
  await expect(admin, `/bossbar add ${id} {"text":"Fixture boss"}`, 'Created boss bar')
  await expect(admin, `/bossbar add ${id} {"text":"Duplicate"}`, 'already exists')
  await expectCounts([[admin, 0], [first, 0], [last, 0]])
  await expect(admin, `/bossbar set ${id} players BossViewA`, 'viewers updated')
  await expectCounts([[admin, 0], [first, 1], [last, 0]])
  const uuid = first.barEvents[0].entityUUID
  assertAdd(first.barEvents[0], uuid, 'Fixture boss')
  await expect(admin, `/bossbar set ${id} players @a`, 'viewers updated')
  await expectCounts([[admin, 1], [first, 1], [last, 1]])
  assertAdd(admin.barEvents[0], uuid, 'Fixture boss')
  assertAdd(last.barEvents[0], uuid, 'Fixture boss')
  await expect(admin, `/bossbar set ${id} players @a`, 'viewers updated')
  await expectCounts([[admin, 1], [first, 1], [last, 1]])
  await expect(admin, `/bossbar set ${id} players BossViewB`, 'viewers updated')
  await expectCounts([[admin, 2], [first, 2], [last, 1]])
  assertRemove(admin.barEvents[1], uuid)
  assertRemove(first.barEvents[1], uuid)
  await expect(admin, `/bossbar set ${id} players @a[limit=1]`, 'Expected an online player')
  const old = last
  old.client.end('reconnect fixture')
  await until(() => lines.some(line => line.includes('BossViewB left the game')), 'Old target session not gone')
  last = open('BossViewB', versions[2])
  await until(() => last.joined && last.chunks > 0, 'Boss bar target did not reconnect')
  await expect(admin, `/bossbar remove ${id}`, 'Removed boss bar')
  await expectCounts([[admin, 2], [first, 2], [last, 0]])
  await expect(admin, `/bossbar add ${id} {"text":"New boss"}`, 'Created boss bar')
  await expect(admin, `/bossbar set ${id} players @a`, 'viewers updated')
  await expectCounts([[admin, 3], [first, 3], [last, 1]])
  const freshUuid = last.barEvents[0].entityUUID
  assert.notEqual(freshUuid, uuid)
  assertAdd(last.barEvents[0], freshUuid, 'New boss')
  await expect(admin, `/bossbar remove ${id}`, 'Removed boss bar')
  await expectCounts([[admin, 4], [first, 4], [last, 2]])
  assertRemove(admin.barEvents[3], freshUuid)
  assertRemove(first.barEvents[3], freshUuid)
  assertRemove(last.barEvents[1], freshUuid)
  await expect(admin, `/bossbar add ${id} {"text":"Hidden"}`, 'Created boss bar')
  await expect(admin, `/bossbar set ${id} value 150`, 'display updated')
  await expect(admin, `/bossbar set ${id} max 200`, 'display updated')
  await expect(admin, `/bossbar set ${id} name {"text":"Ready bar"}`, 'display updated')
  await expectCounts([[admin, 4], [first, 4], [last, 2]])
  await expect(admin, `/bossbar set ${id} players @a`, 'viewers updated')
  await expectCounts([[admin, 5], [first, 5], [last, 3]])
  const updateId = admin.barEvents.at(-1).entityUUID
  for (const c of [admin, first, last]) assertAdd(c.barEvents.at(-1), updateId, 'Ready bar', 0.75)
  await expect(admin, `/bossbar set ${id} name {"text":"Updated name"}`, 'display updated')
  await expectCounts([[admin, 6], [first, 6], [last, 4]])
  for (const c of [admin, first, last]) {
    const packet = c.barEvents.at(-1)
    assert.equal(packet.entityUUID, updateId)
    assert.equal(packet.action, 3)
    assert(JSON.stringify(packet.title).includes('Updated name'))
  }
  await expect(admin, `/bossbar set ${id} value 200`, 'display updated')
  await expectCounts([[admin, 7], [first, 7], [last, 5]])
  for (const c of [admin, first, last]) {
    assert.equal(c.barEvents.at(-1).action, 2)
    assert.equal(c.barEvents.at(-1).health, 1)
  }
  await expect(admin, `/bossbar set ${id} value 250`, 'display updated')
  await expect(admin, `/bossbar set ${id} max 0`, 'max 1..2147483647')
  await expectCounts([[admin, 7], [first, 7], [last, 5]])
  await expect(admin, `/bossbar set ${id} max 500`, 'display updated')
  await expectCounts([[admin, 8], [first, 8], [last, 6]])
  for (const c of [admin, first, last]) {
    assert.equal(c.barEvents.at(-1).action, 2)
    assert.equal(c.barEvents.at(-1).health, 0.5)
  }
  await expect(admin, `/bossbar set ${id} color blue`, 'display updated')
  await expect(admin, `/bossbar set ${id} style notched_12`, 'display updated')
  await expectCounts([[admin, 10], [first, 10], [last, 8]])
  for (const c of [admin, first, last]) {
    const packet = c.barEvents.at(-1)
    assert.equal(packet.entityUUID, updateId)
    assert.equal(packet.action, 4)
    assert.equal(packet.color, 1)
    assert.equal(packet.dividers, 3)
  }
  await expect(admin, `/bossbar set ${id} visible false`, 'visibility updated')
  await expectCounts([[admin, 11], [first, 11], [last, 9]])
  for (const c of [admin, first, last]) assertRemove(c.barEvents.at(-1), updateId)
  await expect(admin, `/bossbar set ${id} color red`, 'display updated')
  await expect(admin, `/bossbar set ${id} name {"text":"Latest hidden"}`, 'display updated')
  await expect(admin, `/bossbar set ${id} players BossViewB`, 'viewers updated')
  await expect(admin, `/bossbar get ${id} visible`, 'Boss bar visible: false')
  await expect(admin, `/bossbar get ${id} players`, 'Boss bar assigned players: 1')
  await expect(admin, `/bossbar get ${id} value`, 'Boss bar value: 250')
  await expect(admin, `/bossbar get ${id} max`, 'Boss bar max: 500')
  await expectCounts([[admin, 11], [first, 11], [last, 9]])
  await expect(admin, `/bossbar set ${id} visible true`, 'visibility updated')
  await expectCounts([[admin, 11], [first, 11], [last, 10]])
  const shown = last.barEvents.at(-1)
  assert.equal(shown.action, 0)
  assert.equal(shown.entityUUID, updateId)
  assert.equal(shown.health, 0.5)
  assert.equal(shown.color, 2)
  assert.equal(shown.dividers, 3)
  assert(JSON.stringify(shown.title).includes('Latest hidden'))
  await expect(admin, `/bossbar set ${id} visible false`, 'visibility updated')
  await expectCounts([[admin, 11], [first, 11], [last, 11]])
  await expect(admin, `/bossbar remove ${id}`, 'Removed boss bar')
  await expectCounts([[admin, 11], [first, 11], [last, 11]])
  const filtered = 'morecore:filtered'
  const viewers = `/minecraft:bossbar get ${filtered} players`
  const assign = `/minecraft:bossbar set ${filtered} players `
  const outsiderFrom = first.chatLog.length
  await expect(admin, `/bossbar add ${filtered} {"text":"Filtered boss"}`, 'Created boss bar')
  await expect(admin, viewers, 'Boss bar assigned players: 0')
  await expect(first, assign + '@a[tag=testAudience]', 'command.unknown.command')
  await expect(first, viewers, 'command.unknown.command')
  await expect(admin, '/tag BossViewB add testAudience', 'Tag added')
  await expect(admin, '/tag BossOp add testAudience', 'Tag added')
  await expect(admin, assign + '@a[tag=testAudience]', 'viewers updated')
  await expectCounts([[admin, 12], [first, 11], [last, 12]])
  const selectedUuid = admin.barEvents.at(-1).entityUUID
  assertAdd(admin.barEvents.at(-1), selectedUuid, 'Filtered boss')
  assertAdd(last.barEvents.at(-1), selectedUuid, 'Filtered boss')
  await expect(admin, viewers, 'Boss bar assigned players: 2 (BossOp, BossViewB)')
  await expect(admin, assign + '@a[tag=testAudience,limit=1]', 'Expected an online player')
  await expect(admin, assign + '@a[tag=testAudience]', 'viewers updated')
  await expectCounts([[admin, 12], [first, 11], [last, 12]])
  await expect(admin, assign + '@a[tag=!testAudience]', 'viewers updated')
  await expectCounts([[admin, 13], [first, 12], [last, 13]])
  assertRemove(admin.barEvents.at(-1), selectedUuid)
  assertRemove(last.barEvents.at(-1), selectedUuid)
  assertAdd(first.barEvents.at(-1), selectedUuid, 'Filtered boss')
  await expect(admin, viewers, 'Boss bar assigned players: 1 (BossViewA)')
  await expect(admin, assign + '@s[tag=!testAudience]', 'viewers updated')
  await expectCounts([[admin, 13], [first, 13], [last, 13]])
  await expect(admin, viewers, 'Boss bar assigned players: 0')
  await expect(admin, assign + '@s[tag=testAudience]', 'viewers updated')
  await expectCounts([[admin, 14], [first, 13], [last, 13]])
  await expect(admin, viewers, 'Boss bar assigned players: 1 (BossOp)')
  assert.ok(first.chatLog.slice(outsiderFrom).every(msg => !msg.includes('Boss bar assigned players')),
    'private audience result reached a different player')
  console.log('PASS 1.16.5/1.21.4/1.21.11: target deltas for exact positive/negative tag filters; private sorted get players.')
  console.log('PASS 1.16.5/1.21.4/1.21.11: native style, query fields, hidden reassignment and exact current Add on reveal.')
  console.log('PASS 1.16.5/1.21.4/1.21.11: hidden updates included in Add, native title/progress updates, saturation deduplication and invalid max rejection.')
  console.log('PASS 1.16.5/1.21.4/1.21.11: operator-only volatile boss bar; exact native ADD/REMOVE target deltas, no duplicates, no reconnect delivery, fresh UUID on recreation.')
} finally {
  for (const c of clients) if (!c.ended) c.client.end('boss bar test finished')
  if (server && !done) {
    server.stdin.end('stop\n')
    for (let i = 0; i < 30 && !done; i++) await sleep(100)
    if (!done) server.kill()
  }
  await rm(dir, { recursive: true, force: true })
}
