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

const dir = await mkdtemp(join(tmpdir(), 'mc-local-team-'))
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
  c.client.on('teams', packet => c.scoreEvents.push(packet))
  c.client.on('declare_commands', data => { c.tree = data })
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
const shape = events => events.map(p => [
  typeof p.mode === 'string' ? ['add','remove','change','join','leave'].indexOf(p.mode) : p.mode,
  p.team, p.players ?? []
])
try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\nsimulation-distance=2\nlevel-type=minecraft:flat\n')
  await writeFile(join(dir, 'ops.json'), JSON.stringify([{ name: 'TeamOp', uuid: offlineUuid('TeamOp'), level: 2, bypassesPlayerLimit: false }]))
  const binary = resolve(process.env.MC_TEAM_BINARY ?? '../../target/debug/morecore')
  server = spawn(binary, [], { cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' } })
  server.on('error', e => { lines.push(e.message); done = true })
  server.on('exit', () => { done = true })
  let auditLines = null
  for (const stream of [server.stdout, server.stderr]) createInterface({ input: stream }).on('line', line => {
    lines.push(line)
    auditLines?.push(line)
    if (lines.length > 40) lines.shift()
    const address = line.match(/127\.0\.0\.1:(\d+)/)
    if (/server on|Listening on/i.test(line) && address) port = Number(address[1])
  })
  await until(() => port > 0, 'Scoreboard server did not start')
  const admin=open('TeamOp',versions[0]), guest=open('TeamGuest',versions[1])
  await until(() => [admin,guest].every(c => c.joined && c.chunks > 0),'team fixture join')
  await expectCounts([[admin,0],[guest,0]])
  await expect(guest,'/team add stolen','command.unknown.command')
  await expect(admin,'/team list','No teams.')
  await expect(admin,'/team add a {"text":"Alpha team"}','Team updated.')
  await expect(admin,'/team add b','Team updated.')
  await expect(admin,'/team join a @a','not a selector')
  await expect(admin,'/team join a LiteralMember','Team updated.')
  await expect(admin,'/team join a LiteralMember','Team updated.')
  await expect(admin,'/team join b LiteralMember','Team updated.')
  await expectCounts([[admin,5],[guest,5]])
  const ordered=[[0,'a',[]],[0,'b',[]],[3,'a',['LiteralMember']],[4,'a',['LiteralMember']],[3,'b',['LiteralMember']]]
  for (const c of [admin,guest]) {
    assert.deepEqual(shape(c.scoreEvents),ordered)
    assert(JSON.stringify(c.scoreEvents[0].name).includes('Alpha team'))
    assert.equal(c.scoreEvents[0].nameTagVisibility,'always')
    assert.equal(c.scoreEvents[0].collisionRule,'always')
    assert.equal(c.scoreEvents[0].friendlyFire,1)
  }
  const late=open('TeamLate',versions[2])
  await until(()=> late.joined && late.chunks > 0,'team late join')
  await expectCounts([[admin,5],[guest,5],[late,2]])
  assert.deepEqual(shape(late.scoreEvents),[[0,'a',[]],[0,'b',['LiteralMember']]])
  assert.equal(late.scoreEvents[0].nameTagVisibility,'always')
  assert.equal(late.scoreEvents[0].collisionRule,'always')
  await expect(admin,'/team leave LiteralMember','Team updated.')
  await expect(admin,'/team remove b','Team updated.')
  await expectCounts([[admin,7],[guest,7],[late,4]])
  for (const c of [admin,guest,late]) assert.deepEqual(shape(c.scoreEvents.slice(-2)),[[4,'b',['LiteralMember']],[1,'b',[]]])
  await expect(guest,'/team modify a color red','command.unknown.command')
  await expect(admin,'/team join a ExplicitHolder','Team updated.')
  await expect(admin,'/team modify a prefix {"text":"Prefix once"}','Team updated.')
  await expect(admin,'/team modify a suffix {"text":"Suffix once"}','Team updated.')
  await expect(admin,'/team modify a displayName {"text":"Latest team"}','Team updated.')
  await expect(admin,'/team modify a color red','Team updated.')
  await expect(admin,'/team modify a color red','Team updated.')
  await expect(admin,'/team modify a color invalid','Expected a supported named team color')
  await expectCounts([[admin,12],[guest,12],[late,9]])
  const checkCosmetic = packet => {
    assert.equal(packet.team,'a')
    assert(JSON.stringify(packet.name).includes('Latest team'))
    assert(JSON.stringify(packet.prefix).includes('Prefix once'))
    assert(JSON.stringify(packet.suffix).includes('Suffix once'))
    assert.equal(packet.formatting,12)
    assert.equal(packet.nameTagVisibility,'always')
    assert.equal(packet.collisionRule,'always')
  }
  for (const c of [admin,guest,late]) {
    const packet=c.scoreEvents.at(-1)
    assert.deepEqual(shape([packet]),[[2,'a',[]]])
    assert.equal(packet.players,undefined)
    checkCosmetic(packet)
  }
  const latest=open('TeamNew',versions[2])
  await until(()=> latest.joined && latest.chunks > 0,'latest cosmetic team join')
  await expectCounts([[admin,12],[guest,12],[late,9],[latest,1]])
  assert.deepEqual(shape(latest.scoreEvents),[[0,'a',['ExplicitHolder']]])
  checkCosmetic(latest.scoreEvents[0])
  const exact = [[admin,12],[guest,12],[late,9],[latest,1]]
  await expect(guest,'/team list a','command.unknown.command')
  await expect(guest,'/team empty a','command.unknown.command')
  await expect(admin,'/team list missing','No such team.')
  await expect(admin,'/team empty missing','No such team.')
  await expect(admin,'/team list a','Team a members (1): ExplicitHolder')
  await expectCounts(exact)
  await expect(admin,'/team join a AlphaHolder','Team updated.')
  await expect(admin,'/team list a','Team a members (2): AlphaHolder, ExplicitHolder')
  await expectCounts([[admin,13],[guest,13],[late,10],[latest,2]])
  await expect(admin,'/team empty a','Team updated.')
  await expect(admin,'/team list a','Team a has no members.')
  await expect(admin,'/team empty a','Team updated.')
  await expectCounts([[admin,14],[guest,14],[late,11],[latest,3]])
  for (const c of [admin,guest,late,latest]) {
    assert.deepEqual(shape(c.scoreEvents.slice(-1)),[[4,'a',['AlphaHolder','ExplicitHolder']]])
  }
  const emptied=open('TeamEmpty',versions[2])
  await until(() => emptied.joined && emptied.chunks > 0,'empty team snapshot')
  await expectCounts([[admin,14],[guest,14],[late,11],[latest,3],[emptied,1]])
  assert.deepEqual(shape(emptied.scoreEvents),[[0,'a',[]]])
  checkCosmetic(emptied.scoreEvents[0])
  const rootLabels = c => {
    const { nodes, rootIndex } = c.tree
    return new Map(nodes[rootIndex].children.map(index => {
      const node = nodes[index]
      return [node.extraNodeData.name, node]
    }))
  }
  await until(() => [admin,guest,late].every(c => c.tree),'namespace command trees')
  for (const c of [admin,guest,late]) {
    const commands = rootLabels(c)
    assert(commands.has('minecraft:list'))
    assert.deepEqual(commands.get('minecraft:list').children,commands.get('list').children)
    assert.equal(commands.get('minecraft:list').flags.has_command,commands.get('list').flags.has_command)
    assert(!commands.has('minecraft:tps'))
    assert(!commands.has('minecraft:morecore'))
    assert(!commands.has('minecraft:stop'))
    assert.equal(commands.has('minecraft:team'),c===admin)
    if (c===admin) assert.deepEqual(commands.get('minecraft:team').children,commands.get('team').children)
    await expect(c,'/minecraft:help list','/list')
    await expect(c,'/nonexistent:list','command.unknown.command')
  }
  await expect(guest,'/minecraft:team list','command.unknown.command')
  await expect(late,'/minecraft:team list','command.unknown.command')
  await expect(admin,'/minecraft:team list a','Team a has no members.')
  const counts = [[admin, 14], [guest, 14], [late, 11], [latest, 3], [emptied, 1]]
  const visPrefix = '/minecraft:team modify a nametagVisibility '
  await expect(guest, visPrefix + 'never', 'command.unknown.command')
  await expect(admin, visPrefix + 'hide_for_other_teams', 'Expected nametagVisibility')
  await expect(admin, '/team modify missing nametagVisibility never', 'No such team')
  await expect(admin, visPrefix + 'always', 'Team updated.')
  await expectCounts(counts)
  for (const value of ['never', 'hideForOtherTeams', 'hideForOwnTeam', 'always']) {
    await expect(admin, visPrefix + value, 'Team updated.')
    await expect(admin, visPrefix + value, 'Team updated.')
  }
  await expect(admin, visPrefix + 'hideForOwnTeam', 'Team updated.')
  await expectCounts(counts.map(([c, n]) => [c, n + 5]))
  const wireNames = ['never', 'hideForOtherTeams', 'hideForOwnTeam', 'always', 'hideForOwnTeam']
  const normalize = value => value.replaceAll('_', '').toLowerCase()
  for (const [c, n] of counts) {
    const updates = c.scoreEvents.slice(n)
    assert.deepEqual(shape(updates), wireNames.map(() => [2, 'a', []]))
    assert.deepEqual(updates.map(p => normalize(p.nameTagVisibility)), wireNames.map(normalize))
    for (const p of updates) {
      assert.equal(p.collisionRule, 'always', c.version)
      assert.equal(p.formatting, 12, c.version)
      if (c.version === '1.21.11') {
        assert.equal(p.flags.friendly_fire, true)
        assert.equal(p.flags.see_friendly_invisible, false)
      } else assert.equal(p.friendlyFire, 1, c.version)
    }
  }
  const visibleLate = open('TeamNametag', versions[2])
  await until(() => visibleLate.joined && visibleLate.chunks > 0 && visibleLate.scoreEvents.length === 1, 'nametag snapshot')
  assert.deepEqual(shape(visibleLate.scoreEvents), [[0, 'a', []]])
  assert.equal(visibleLate.scoreEvents[0].nameTagVisibility, 'hide_for_own_team')
  console.log('PASS 1.16.5/1.21.4/1.21.11: native nametag visibility change, no-op dedup, ACL and latest join state.')
  const flagCounts = [...counts.map(([c, n]) => [c, n + 5]), [visibleLate, 1]]
  const invisible = '/minecraft:team modify a seeFriendlyInvisibles '
  await expect(guest, invisible + 'true', 'command.unknown.command')
  await expect(admin, invisible + 'yes', 'Expected seeFriendlyInvisibles')
  await expect(admin, '/team modify missing seeFriendlyInvisibles true', 'No such team')
  await expect(admin, invisible + 'false', 'Team updated.')
  await expectCounts(flagCounts)
  await expect(admin, invisible + 'true', 'Team updated.')
  await expect(admin, invisible + 'true', 'Team updated.')
  await expectCounts(flagCounts.map(([c, n]) => [c, n + 1]))
  function checkInvisible (c, packet, enabled) {
    assert.equal(packet.team, 'a', c.version)
    assert.equal(packet.collisionRule, 'always', c.version)
    assert.equal(packet.formatting, 12, c.version)
    assert.equal(normalize(packet.nameTagVisibility), 'hideforownteam', c.version)
    if (c.version === '1.21.11') {
      assert.equal(packet.flags.friendly_fire, true)
      assert.equal(packet.flags.see_friendly_invisible, enabled)
    } else assert.equal(packet.friendlyFire, enabled ? 3 : 1, c.version)
  }
  for (const [c, n] of flagCounts) {
    assert.deepEqual(shape(c.scoreEvents.slice(n)), [[2, 'a', []]])
    checkInvisible(c, c.scoreEvents[n], true)
  }
  const invisibleLate = open('TeamInvisible', versions[2])
  await until(() => invisibleLate.joined && invisibleLate.chunks > 0 && invisibleLate.scoreEvents.length === 1,
    'friendly invisible snapshot')
  assert.deepEqual(shape(invisibleLate.scoreEvents), [[0, 'a', []]])
  checkInvisible(invisibleLate, invisibleLate.scoreEvents[0], true)
  await expect(admin, invisible + 'false', 'Team updated.')
  await expectCounts([...flagCounts.map(([c, n]) => [c, n + 2]), [invisibleLate, 2]])
  for (const [c] of [...flagCounts, [invisibleLate, 2]]) checkInvisible(c, c.scoreEvents.at(-1), false)
  console.log('PASS 1.16.5/1.21.4/1.21.11: native friendly invisibility flag, ACL, dedup and late snapshot.')
  if (process.env.MC_TEAM_COLLISION_RULE === '1') {
    const prefix = '/minecraft:team modify a collisionRule '
    const start = clients.map(c => [c, c.scoreEvents.length])
    await expect(guest, prefix + 'never', 'command.unknown.command')
    console.log('CONTROL team-collision scope=packet; prior team appearance, ACL and dedup checks passed.')
    await expect(admin, prefix + 'never', 'Team updated.')
    await expect(admin, prefix + 'never', 'Team updated.')
    await expect(admin, prefix + 'push_other_teams', 'Expected collisionRule')
    await expect(admin, '/team modify missing collisionRule always', 'No such team')
    for (const name of ['pushOtherTeams', 'pushOwnTeam', 'always', 'pushOwnTeam']) {
      await expect(admin, prefix + name, 'Team updated.')
    }
    const names = ['never', 'pushOtherTeams', 'pushOwnTeam', 'always', 'pushOwnTeam']
    await expectCounts(start.map(([c, n]) => [c, n + names.length]))
    for (const [c, n] of start) {
      const updates = c.scoreEvents.slice(n)
      assert.deepEqual(shape(updates), names.map(() => [2, 'a', []]))
      assert.deepEqual(updates.map(p => normalize(p.collisionRule)), names.map(normalize))
      assert.ok(updates.every(p => p.formatting === 12 && normalize(p.nameTagVisibility) === 'hideforownteam'))
    }
    for (const [i, version] of versions.entries()) {
      const late = open(`TeamCollide${i}`, version)
      await until(() => late.joined && late.chunks > 0 && late.scoreEvents.length === 1, 'collision snapshot')
      assert.deepEqual(shape(late.scoreEvents), [[0, 'a', []]])
      assert.equal(normalize(late.scoreEvents[0].collisionRule), 'pushownteam')
      console.log(`PASS ${version}: team-collision scope=packet; exact updates, dedup and late-join rule.`)
    }
  }
  console.log('PASS 1.16.5/1.21.4/1.21.11: native command trees share permission-filtered minecraft alias children with matching dispatch.')
  console.log('PASS 1.16.5/1.21.4/1.21.11: one sorted native mode 4 bulk leave; list/duplicate/missing silent on team wire; late snapshot preserves cosmetics.')
  console.log('PASS 1.16.5/1.21.4/1.21.11: exact native cosmetic mode 2, dedup and current Create with explicit members.')
  console.log('PASS 1.16.5/1.21.4/1.21.11: operator-only volatile teams, no default frames, ordered exact literal transfer, current explicit join snapshot, and no gameplay option changes.')

  const teammates = [admin, guest, late]
  const outsiders = [latest, emptied, visibleLate, invisibleLate]
  for (const c of teammates) {
    for (const label of ['teammsg', 'tm', 'minecraft:teammsg', 'minecraft:tm']) {
      assert(rootLabels(c).has(label), `${c.version} missing /${label}`)
    }
    assert.match(JSON.stringify(c.tree), /minecraft:message/, `${c.version} lacks native message argument`)
    await expect(c, '/teammsg nobody-should-see-this', 'commands.teammsg.failed.noteam')
  }
  server.stdin.write('teammsg no-console-team\n')
  await until(() => lines.some(line => line.includes('commands.teammsg.failed.noteam')),
    'team chat from console should be denied')
  await expect(admin, '/team add b {"text":"Latest team"}', 'Team updated.')
  await expect(admin, '/team join b TeamNew', 'Team updated.')
  for (const name of ['TeamOp', 'TeamGuest', 'TeamLate', 'OfflineHolder']) {
    await expect(admin, '/team join a ' + name, 'Team updated.')
  }
  async function checkTeamChat (sender, label, audience) {
    const marker = `team-private-${sender.version}-${label} @a`
    const starts = new Map([...teammates, ...outsiders].map(c => [c, c.chatLog.length]))
    const messages = c => c.chatLog.slice(starts.get(c)).filter(line => line.includes(marker))
    sender.client.chat(`/${label} ${marker}`)
    await until(() => audience.every(c => messages(c).length), 'Team message missed a current member')
    await sleep(120)
    for (const [c] of starts) {
      const expected = audience.includes(c)
      assert.equal(messages(c).length, Number(expected), `${c.version}: unexpected team chat delivery or duplicate`)
      if (!expected) continue
      const packet = messages(c)[0]
      assert.ok(packet.includes(c === sender ? 'chat.type.team.sent' : 'chat.type.team.text'), packet)
      assert.ok(packet.includes('Latest team'), packet)
    }
    assert.ok(lines.every(line => !line.includes(marker)), 'Team message leaked into console logs.')
  }
  for (const [i, label] of ['teammsg', 'tm', 'minecraft:tm'].entries()) {
    await checkTeamChat(teammates[i], label, teammates)
  }
  await expect(admin, '/team join b TeamLate', 'Team updated.')
  await checkTeamChat(guest, 'minecraft:teammsg', [admin, guest])
  await checkTeamChat(late, 'tm', [late, latest])
  console.log('PASS 1.16.5/1.21.4/1.21.11: public team chat commands send once to exact current teammates only, with distinct private replies and no payload logging.')
  auditLines = []
  for (const [sender, name] of [[admin, 'TeamOp'], [guest, 'TeamGuest'], [late, 'TeamLate']]) {
    for (const label of ['msg', 'tell', 'w', 'minecraft:msg', 'minecraft:tell', 'minecraft:w']) {
      const marker = `whisper-private-${sender.version}-${label} @a`
      const starts = new Map(clients.map(c => [c, c.chatLog.length]))
      const messages = c => c.chatLog.slice(starts.get(c)).filter(line => line.includes(marker))
      const stdoutFrom = auditLines.length
      sender.client.chat(`/${label} TeamNew ${marker}`)
      const alias = label.split(':').at(-1)
      const audit = `${name} issued server command: /${alias}`
      await until(() => messages(sender).length && messages(latest).length, 'whisper missed sender or recipient')
      await until(() => auditLines.slice(stdoutFrom).some(line => line.endsWith(audit)), 'redacted whisper audit missing')
      await sleep(120)
      for (const [c] of starts) {
        const expected = c === sender || c === latest
        assert.equal(messages(c).length, Number(expected), `${sender.version} ${label}: unexpected whisper delivery or duplicate`)
        if (expected) {
          assert.ok(messages(c)[0].includes(c === sender
            ? 'commands.message.display.outgoing'
            : 'commands.message.display.incoming'))
        }
      }
      assert.ok(auditLines.slice(stdoutFrom).every(line => !line.includes(marker)), 'whisper message leaked into console logs')
      assert.ok(auditLines.slice(stdoutFrom).every(line => !line.includes(`${audit} TeamNew`)),
        'whisper recipient leaked into command audit')
    }
    console.log(`PASS ${sender.version}: msg/tell/w aliases deliver exactly once and redact private command audit.`)
  }
  const publicMarker = 'public-audit-control'
  const publicFrom = auditLines.length
  await expect(admin, '/say ' + publicMarker, publicMarker)
  await until(() => auditLines.slice(publicFrom).some(line =>
    line.endsWith('TeamOp issued server command: /say ' + publicMarker)), 'public command audit was redacted')
  console.log('PASS public /say command audit retains payload.')
} finally {
  for (const c of clients) if (!c.ended) c.client.end('scoreboard test finished')
  if (server && !done) {
    server.stdin.end('stop\n')
    for (let i = 0; i < 30 && !done; i++) await sleep(100)
    if (!done) server.kill()
  }
  await rm(dir, { recursive: true, force: true })
}
