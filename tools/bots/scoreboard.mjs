// Three supported native wire versions, temporary loopback world only.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { spawn } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import nbt from 'prismarine-nbt'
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
  for (const kind of ['scoreboard_objective', 'scoreboard_display_objective', 'scoreboard_score', 'reset_score']) {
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
  const operatorNames = ['ScoreOp', 'ScoreOpMid', 'ScoreOpNew']
  await writeFile(join(dir, 'ops.json'), JSON.stringify(operatorNames.map(name => ({
    name, uuid: offlineUuid(name), level: 2, bypassesPlayerLimit: false
  }))))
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
  await expect(first, '/scoreboard players list', 'command.unknown.command')
  await expect(admin, '/scoreboard players list', 'No scoreboard holders.')
  await expect(admin, '/scoreboard players list nobody', 'No scoreboard scores for nobody.')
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
  await expect(first, '/scoreboard players set guest missing 1', 'command.unknown.command')
  await expect(admin, '/scoreboard objectives add scores dummy', 'not displayed')
  await expect(admin, '/scoreboard objectives add other dummy', 'not displayed')
  await expect(admin, '/scoreboard players set Zed scores -2147483648', 'Scoreboard updated')
  await expect(admin, '/scoreboard players set Amy scores 2147483647', 'Scoreboard updated')
  await expect(admin, '/scoreboard players set Zed other 9', 'Scoreboard updated')
  await expect(admin, '/scoreboard players list', 'Scoreboard holders (2): Amy, Zed')
  await expect(admin, '/scoreboard players list Zed', 'Scoreboard scores for Zed: other=9, scores=-2147483648')
  await expect(admin, '/scoreboard players list @a', 'not a selector')
  await expect(admin, '/scoreboard players list *', 'not a selector')
  await expect(admin, '/scoreboard players set @a scores 0', 'not a selector')
  await expect(admin, '/scoreboard players set Zed scores 2147483648', 'signed 32-bit')
  await expectCounts([[admin, 6], [first, 6], [rejoin, 0]])
  await expect(admin, '/scoreboard objectives setdisplay sidebar scores', 'Scoreboard updated')
  await expectCounts([[admin, 10], [first, 10], [rejoin, 4]])
  const signedShape = (c, a) => c.scoreEvents.slice(a).map(p=>[p.kind,p.name ?? p.itemName,p.value])
  const snapshot = [
    ['scoreboard_objective','scores',undefined],['scoreboard_display_objective','scores',undefined],
    ['scoreboard_score','Amy',2147483647],['scoreboard_score','Zed',-2147483648]
  ]
  for (const [c, a] of [[admin,6],[first,6],[rejoin,0]]) assert.deepEqual(signedShape(c,a),snapshot)
  rejoin.client.end('active score rejoin')
  await until(() => lines.some(line => line.includes('active score rejoin')) || rejoin.ended, 'score session did not finish')
  await sleep(250)
  const scored = open('ScoreViewB', versions[2])
  await until(() => scored.joined && scored.chunks > 0, 'score snapshot rejoin did not complete')
  await expectCounts([[admin,10],[first,10],[scored,4]])
  assert.deepEqual(signedShape(scored,0),snapshot)
  await expect(admin, '/scoreboard players set Zed scores -2147483648', 'Scoreboard updated')
  await expectCounts([[admin,10],[first,10],[scored,4]])
  await expect(admin, '/scoreboard players reset Zed scores', 'Scoreboard updated')
  await expectCounts([[admin,11],[first,11],[scored,5]])
  const legacyReset=admin.scoreEvents.at(-1)
  assert.deepEqual([legacyReset.kind,legacyReset.action,legacyReset.itemName,legacyReset.scoreName],
    ['scoreboard_score',1,'Zed','scores'])
  for (const c of [first,scored]) {
    const p=c.scoreEvents.at(-1)
    assert.deepEqual([p.kind,p.entity_name,p.objective_name],['reset_score','Zed','scores'])
  }
  await expect(admin, '/scoreboard players get Zed other', 'Scoreboard score: 9')
  await expect(admin, '/scoreboard players get Zed scores', 'No such scoreboard score.')
  for (let n=1;n<64;n++) server.stdin.write(`scoreboard players set h${n} other 1\n`)
  server.stdin.write('scoreboard players set overflow other 2\n')
  await until(() => lines.some(line=>line.includes('Scoreboard holder capacity reached (64).')), 'scoreboard cap did not reject overflow')
  await expect(admin, '/scoreboard players get Zed other', 'Scoreboard score: 9')
  await expectCounts([[admin,11],[first,11],[scored,5]])
  await expect(first, '/scoreboard objectives modify scores rendertype hearts', 'command.unknown.command')
  await expect(admin, '/scoreboard objectives add styled dummy', 'not displayed')
  await expect(admin, '/scoreboard objectives modify styled displayname {"text":"Hidden title"}', 'Scoreboard updated')
  await expect(admin, '/scoreboard objectives modify styled rendertype hearts', 'Scoreboard updated')
  await expectCounts([[admin,11],[first,11],[scored,5]])
  await expect(admin, '/scoreboard objectives setdisplay list styled', 'Scoreboard updated')
  await expectCounts([[admin,13],[first,13],[scored,7]])
  for (const c of [admin,first,scored]) {
    const p=c.scoreEvents.at(-2)
    assert.deepEqual([p.kind,p.name,p.action,p.type],['scoreboard_objective','styled',0,1])
    assert(JSON.stringify(p.displayText).includes('Hidden title'))
  }
  await expect(admin, '/scoreboard objectives modify styled displayname {"text":"Latest title"}', 'Scoreboard updated')
  await expect(admin, '/scoreboard objectives modify styled rendertype integer', 'Scoreboard updated')
  await expectCounts([[admin,15],[first,15],[scored,9]])
  for (const c of [admin,first,scored]) {
    for (const [j,render] of [[-2,1],[-1,0]]) {
      const p=c.scoreEvents.at(j)
      assert.deepEqual([p.kind,p.name,p.action,p.type],['scoreboard_objective','styled',2,render])
      assert(JSON.stringify(p.displayText).includes('Latest title'))
    }
  }
  await expect(admin, '/scoreboard objectives modify styled rendertype integer', 'Scoreboard updated')
  await expect(admin, '/scoreboard objectives modify styled rendertype invalid', 'Expected scoreboard render type')
  await expectCounts([[admin,15],[first,15],[scored,9]])
  const styledJoin = open('ScoreStyled', versions[2])
  await until(() => styledJoin.joined && styledJoin.chunks > 0, 'styled objective join did not complete')
  await expectCounts([[admin,15],[first,15],[scored,9],[styledJoin,5]])
  const latest = styledJoin.scoreEvents.find(p => p.kind === 'scoreboard_objective' && p.name === 'styled')
  assert.equal(latest.action,0)
  assert.equal(latest.type,0)
  assert(JSON.stringify(latest.displayText).includes('Latest title'))
  await expect(first, '/scoreboard players add Amy scores 1', 'command.unknown.command')
  await expect(admin, '/scoreboard players add @a scores 1', 'not a selector')
  await expect(admin, '/scoreboard players add Amy scores -1', 'nonnegative 32-bit')
  await expect(admin, '/scoreboard players remove Amy scores 2147483648', 'nonnegative 32-bit')
  await expect(admin, '/scoreboard players remove overflow other 1', 'capacity reached')
  await expect(admin, '/scoreboard players add Zed other 2', 'Scoreboard updated')
  await expect(admin, '/scoreboard players get Zed other', 'Scoreboard score: 11')
  await expect(admin, '/scoreboard players add Amy scores 0', 'Scoreboard updated')
  await expectCounts([[admin,15],[first,15],[scored,9],[styledJoin,5]])
  await expect(admin, '/scoreboard players add Amy scores 1', 'Scoreboard updated')
  await expect(admin, '/scoreboard players remove Amy scores 1', 'Scoreboard updated')
  await expect(admin, '/scoreboard players remove NewScore scores 7', 'Scoreboard updated')
  await expect(admin, '/scoreboard players add ZeroScore scores 0', 'Scoreboard updated')
  const observers = [[admin,15],[first,15],[scored,9],[styledJoin,5]]
  await expectCounts(observers.map(([c,n]) => [c,n+4]))
  for (const [c,n] of observers) {
    assert.deepEqual(signedShape(c,n),[
      ['scoreboard_score','Amy',-2147483648],['scoreboard_score','Amy',2147483647],
      ['scoreboard_score','NewScore',-7],['scoreboard_score','ZeroScore',0]
    ])
  }
  const ops = [admin, open(operatorNames[1], versions[1]), open(operatorNames[2], versions[2])]
  await until(() => ops.every(c => c.joined && c.chunks > 0), 'Scoreboard list operators did not finish joining')
  await expectCounts([[ops[1], 7], [ops[2], 7]])
  const allCounts = [...new Set([...observers.map(([c]) => c), ...ops])].map(c => [c, c.scoreEvents.length])
  const browseHolders = ['Amy', 'NewScore', 'ZeroScore', 'Zed', ...Array.from({ length: 63 }, (_, i) => 'h' + (i + 1))].sort()
  for (const op of ops) {
    await expect(op, '/scoreboard players list Amy', 'Scoreboard scores for Amy: scores=2147483647')
    await expect(op, '/minecraft:scoreboard players list Zed', 'Scoreboard scores for Zed: other=11')
    await expect(op, '/scoreboard players list', 'Scoreboard holders (67, showing first 64): ' + browseHolders.slice(0, 64).join(', '))
  }
  assert.ok([first, scored, styledJoin].every(c => c.chatLog.every(text => !text.includes('showing first 64'))),
    'Read-only scoreboard list leaked to a player who did not request it')
  await expectCounts(allCounts)
  console.log('PASS 1.16.5/1.21.4/1.21.11: private read-only scoreboard lists, literal holders, stable ordering, precise cap and no scoreboard events.')

  await expect(first, '/scoreboard players reset Amy', 'command.unknown.command')
  await expect(admin, '/scoreboard players reset @a', 'not a selector')
  await expect(admin, '/scoreboard players reset *', 'not a selector')
  await expect(admin, '/scoreboard players reset missing', 'No such scoreboard score.')
  await expectCounts(allCounts)
  await expect(admin, '/scoreboard players set Amy styled 27', 'Scoreboard updated')
  await expect(admin, '/scoreboard players set Amy hiddenReset 1', 'No such scoreboard objective.')
  await expect(admin, '/scoreboard objectives add hiddenReset dummy', 'not displayed')
  await expect(admin, '/scoreboard players set Amy hiddenReset 1', 'Scoreboard updated')
  await expect(admin, '/scoreboard objectives setdisplay below_name scores', 'Scoreboard updated')
  const resetBase = allCounts.map(([c, n]) => [c, n + 2])
  await expectCounts(resetBase)
  await expect(ops[2], '/minecraft:scoreboard players reset Amy', 'Scoreboard updated')
  const resetDone = resetBase.map(([c,n]) => [c,n + 2])
  await expectCounts(resetDone)
  for (const [c, n] of resetBase) {
    const actual = c.scoreEvents.slice(n).map(p => c.version === '1.16.5'
      ? [p.kind, p.action, p.itemName, p.scoreName]
      : [p.kind, p.entity_name, p.objective_name])
    const expected = ['scores', 'styled'].map(objective => c.version === '1.16.5'
      ? ['scoreboard_score', 1, 'Amy', objective]
      : ['reset_score', 'Amy', objective])
    assert.deepEqual(actual, expected)
  }
  for (const op of ops) {
    await expect(op, '/scoreboard players list Amy', 'No scoreboard scores for Amy.')
    await expect(op, '/scoreboard players get NewScore scores', 'Scoreboard score: -7')
    await expect(op, '/scoreboard players reset Amy', 'No such scoreboard score.')
  }
  await expectCounts(resetDone)
  console.log('PASS 1.16.5/1.21.4/1.21.11: OP-only exact holder reset across all objectives, duplicate-display dedup, hidden silence and unrelated score preserved.')

  await expect(first, '/scoreboard players operation NewScore scores = ZeroScore scores', 'command.unknown.command')
  for (const [holder, value] of [['one', 1], ['two', 2], ['three', 3], ['negTwo', -2], ['negThree', -3], ['negOne', -1], ['signedMax', 2147483647]]) {
    await expect(admin, '/scoreboard players set ' + holder + ' hiddenReset ' + value, 'Scoreboard updated')
  }
  await expect(admin, '/scoreboard players operation NotCreated scores /= ZeroScore scores', 'Cannot divide a scoreboard score by zero.')
  await expect(admin, '/scoreboard players operation NotCreated scores %= ZeroScore scores', 'Cannot divide a scoreboard score by zero.')
  await expect(admin, '/scoreboard players operation NotCreated scores = Missing hiddenReset', 'No such scoreboard score.')
  await expect(admin, '/scoreboard players operation NotCreated scores = @a hiddenReset', 'not a selector')
  await expect(admin, '/scoreboard players operation * scores = one hiddenReset', 'not a selector')
  await expect(admin, '/scoreboard players operation NotCreated scores << one hiddenReset', 'Expected scoreboard operation')
  await expect(admin, '/scoreboard players get NotCreated scores', 'No such scoreboard score.')
  await expectCounts(resetDone)
  const arithmetic = [
    ['/=', 'three', -3], ['%=', 'negTwo', -1], ['=', 'signedMax', 2147483647], ['+=', 'one', -2147483648],
    ['-=', 'one', 2147483647], ['*=', 'two', -2], ['<', 'negThree', -3], ['>', 'negOne', -1]
  ]
  for (const [i, [symbol, source]] of arithmetic.entries()) {
    await expect(ops[i % ops.length], '/minecraft:scoreboard players operation NewScore scores ' + symbol + ' ' + source + ' hiddenReset', 'Scoreboard updated')
  }
  await expect(admin, '/scoreboard players operation NewScore scores > negThree hiddenReset', 'Scoreboard updated')
  const operationDone = resetDone.map(([c,n]) => [c,n + arithmetic.length])
  await expectCounts(operationDone)
  for (const [c, n] of resetDone) {
    assert.deepEqual(signedShape(c, n), arithmetic.map(([, , value]) => ['scoreboard_score','NewScore',value]))
  }
  await expect(admin, '/scoreboard players get signedMax hiddenReset', 'Scoreboard score: 2147483647')
  await expect(admin, '/scoreboard players get NewScore scores', 'Scoreboard score: -1')
  await expect(admin, '/scoreboard players operation copied hiddenReset = NewScore scores', 'Scoreboard updated')
  await expect(admin, '/scoreboard players get copied hiddenReset', 'Scoreboard score: -1')
  await expectCounts(operationDone)
  console.log('PASS 1.16.5/1.21.4/1.21.11: exact ordered signed scoreboard operations, source unchanged, bad inputs atomic, hidden and no-op silent.')

  await expect(first, '/scoreboard players operation NewScore scores >< ZeroScore scores', 'command.unknown.command')
  await expect(admin, '/scoreboard players operation absentFull other >< NewScore scores', 'capacity reached')
  await expect(admin, '/scoreboard players operation NewScore scores >< Unknown hiddenReset', 'No such scoreboard score.')
  await expect(admin, '/scoreboard players operation NewScore scores >< @a hiddenReset', 'not a selector')
  await expect(admin, '/scoreboard players get NewScore scores', 'Scoreboard score: -1')
  await expect(admin, '/scoreboard players get absentFull other', 'No such scoreboard score.')
  await expectCounts(operationDone)
  await expect(admin, '/scoreboard players set StyledSwap styled 37', 'Scoreboard updated')
  const swapBase = operationDone.map(([c,n]) => [c,n + 1])
  await expectCounts(swapBase)
  await expect(ops[2], '/minecraft:scoreboard players operation NewScore scores >< StyledSwap styled', 'Scoreboard updated')
  await expect(ops[1], '/scoreboard players operation NewScore scores >< ZeroScore scores', 'Scoreboard updated')
  await expect(ops[0], '/scoreboard players operation NewScore scores >< NewScore scores', 'Scoreboard updated')
  await expect(ops[0], '/scoreboard players operation NewSwapScore scores >< negThree hiddenReset', 'Scoreboard updated')
  const swapDone = swapBase.map(([c,n]) => [c,n + 5])
  await expectCounts(swapDone)
  for (const [c, n] of swapBase) {
    const actual = c.scoreEvents.slice(n).map(p => [p.scoreName, p.itemName, p.value])
    assert.deepEqual(actual, [
      ['scores', 'NewScore', 37], ['styled', 'StyledSwap', -1], ['scores', 'NewScore', 0],
      ['scores', 'ZeroScore', 37], ['scores', 'NewSwapScore', -3]
    ])
  }
  await expect(admin, '/scoreboard players get negThree hiddenReset', 'Scoreboard score: 0')
  await expect(admin, '/scoreboard players get StyledSwap styled', 'Scoreboard score: -1')
  await expect(admin, '/scoreboard players get ZeroScore scores', 'Scoreboard score: 37')
  await expectCounts(swapDone)
  console.log('PASS 1.16.5/1.21.4/1.21.11: atomic score swap, target-first updates, same-objective and hidden cases, self no-op and full-cap preservation.')



  await expect(first, '/scoreboard objectives setdisplay sidebar.team.red scores', 'command.unknown.command')
  await expect(admin, '/scoreboard objectives setdisplay sidebar.team.magenta scores', 'Expected scoreboard slot')
  await expect(admin, '/scoreboard objectives add colored dummy', 'not displayed')
  await expectCounts(swapDone)
  await expect(ops[2], '/minecraft:scoreboard objectives setdisplay sidebar.team.white colored', 'Scoreboard updated')
  await expect(ops[1], '/scoreboard objectives setdisplay sidebar.team.red colored', 'Scoreboard updated')
  await expect(admin, '/scoreboard objectives setdisplay sidebar.team.red colored', 'Scoreboard updated')
  const coloredBase = swapDone.map(([c, n]) => [c, n + 3])
  await expectCounts(coloredBase)
  for (const [c, n] of swapDone) {
    assert.deepEqual(shape(c.scoreEvents.slice(n)), [
      objectiveEvent(0, 'colored'), displayEvent(18, 'colored'), displayEvent(15, 'colored')
    ])
  }
  const colorJoin = open('ColorViewer', versions[0])
  await until(() => colorJoin.joined && colorJoin.chunks > 0 &&
    colorJoin.scoreEvents.filter(e => e.name === 'colored').length >= 3, 'Color slot join not delivered')
  assert.deepEqual(shape(colorJoin.scoreEvents.filter(e => e.name === 'colored')), [
    objectiveEvent(0, 'colored'), displayEvent(15, 'colored'), displayEvent(18, 'colored')
  ])
  const colorJoinBeforeRemoval = colorJoin.scoreEvents.length
  await expect(admin, '/scoreboard objectives remove colored', 'Scoreboard updated')
  await expectCounts(coloredBase.map(([c, n]) => [c, n + 3]))
  for (const [c, n] of coloredBase) {
    assert.deepEqual(shape(c.scoreEvents.slice(n)), [
      displayEvent(15, ''), displayEvent(18, ''), objectiveEvent(1, 'colored')
    ])
  }
  console.log('PASS 1.16.5/1.21.4/1.21.11: native color-sidebars, single tracking, dedup and sorted join/clear.')

  const format = '/minecraft:scoreboard objectives modify styled numberformat'
  const formatBase = [...coloredBase.map(([c, n]) => [c, n + 3]), [colorJoin, colorJoinBeforeRemoval + 3]]
  await expectCounts(formatBase)
  await expect(first, format + ' blank', 'command.unknown.command')
  await expect(ops[2], format + ' styled', 'Expected numberformat')
  await expect(ops[2], format, 'Scoreboard updated')
  await expectCounts(formatBase)
  await expect(ops[2], format + ' blank', 'Scoreboard updated')
  await expect(ops[1], format + ' blank', 'Scoreboard updated')
  await expectCounts(formatBase.map(([c, n]) => [c, n + 1]))
  function verifyFormat (c, packet, action, blank) {
    assert.deepEqual([packet.kind, packet.name, packet.action, packet.type],
      ['scoreboard_objective', 'styled', action, 0])
    assert.equal(packet.number_format, blank && c.version !== '1.16.5' ? 0 : undefined, c.version)
  }
  for (const [c, n] of formatBase) verifyFormat(c, c.scoreEvents[n], 2, true)
  const blankJoin = open('BlankViewer', versions[2])
  await until(() => blankJoin.joined && blankJoin.chunks > 0 &&
    blankJoin.scoreEvents.some(p => p.kind === 'scoreboard_objective' && p.name === 'styled'),
  'Blank objective snapshot not received')
  verifyFormat(blankJoin, blankJoin.scoreEvents.find(p => p.kind === 'scoreboard_objective' && p.name === 'styled'), 0, true)
  await expect(ops[2], format, 'Scoreboard updated')
  await expectCounts(formatBase.map(([c, n]) => [c, n + 2]))
  for (const [c, n] of formatBase) verifyFormat(c, c.scoreEvents[n + 1], 2, false)
  await expect(admin, '/scoreboard players get StyledSwap styled', 'Scoreboard score: -1')
  const fixedBase = formatBase.map(([c, n]) => [c, n + 2])
  await expect(first, format + ' fixed "Ready"', 'command.unknown.command')
  await expect(ops[2], format + ' fixed {"text":"Ready","bold":true}', 'Expected fixed numberformat')
  await expect(ops[2], format + ' fixed "with\\nline"', 'Expected fixed numberformat')
  await expectCounts(fixedBase)
  await expect(ops[2], format + ' fixed {"text":"Ready 一"}', 'Scoreboard updated')
  await expect(ops[2], format + ' fixed "Ready 一"', 'Scoreboard updated')
  await expectCounts(fixedBase.map(([c, n]) => [c, n + 1]))
  function verifyFixed (c, packet, action) {
    assert.deepEqual([packet.kind, packet.name, packet.action, packet.type],
      ['scoreboard_objective', 'styled', action, 0])
    if (c.version === '1.16.5') {
      assert.equal(packet.number_format, undefined)
      assert.equal(packet.styling, undefined)
    } else {
      assert.equal(packet.number_format, 2)
      assert(JSON.stringify(packet.styling).includes('Ready 一'))
    }
  }
  for (const [c, n] of fixedBase) verifyFixed(c, c.scoreEvents[n], 2)
  const fixedJoin = open('FixedViewer', versions[1])
  await until(() => fixedJoin.joined && fixedJoin.chunks > 0 &&
    fixedJoin.scoreEvents.some(p => p.kind === 'scoreboard_objective' && p.name === 'styled'),
  'Fixed objective snapshot not received')
  verifyFixed(fixedJoin, fixedJoin.scoreEvents.find(p => p.kind === 'scoreboard_objective' && p.name === 'styled'), 0)
  await expect(ops[2], format, 'Scoreboard updated')
  await expectCounts(fixedBase.map(([c, n]) => [c, n + 2]))
  for (const [c, n] of fixedBase) verifyFormat(c, c.scoreEvents[n + 1], 2, false)
  await expect(admin, '/scoreboard players get StyledSwap styled', 'Scoreboard score: -1')
  const row = '/minecraft:scoreboard players numberformat StyledSwap styled'
  const rowBase = fixedBase.map(([c, n]) => [c, n + 2])
  await expect(first, row + ' blank', 'command.unknown.command')
  await expect(ops[2], '/scoreboard players numberformat * styled blank', 'not a selector')
  await expect(ops[2], '/scoreboard players numberformat Unknown styled blank', 'No such scoreboard score.')
  await expect(ops[2], row + ' fixed {"text":"Unsafe","clickEvent":{}}', 'Expected fixed numberformat')
  await expect(ops[2], row, 'Scoreboard updated')
  await expectCounts(rowBase)
  await expect(ops[2], row + ' blank', 'Scoreboard updated')
  await expect(ops[2], row + ' blank', 'Scoreboard updated')
  await expect(ops[2], '/scoreboard players add StyledSwap styled 1', 'Scoreboard updated')
  await expectCounts(rowBase.map(([c, n]) => [c, n + 2]))
  function verifyRow (c, packet, value, blank) {
    assert.deepEqual([packet.kind, packet.itemName, packet.scoreName, packet.value],
      ['scoreboard_score', 'StyledSwap', 'styled', value])
    assert.equal(packet.number_format, blank && c.version !== '1.16.5' ? 0 : undefined, c.version)
  }
  for (const [c, n] of rowBase) {
    verifyRow(c, c.scoreEvents[n], -1, true)
    verifyRow(c, c.scoreEvents[n + 1], 0, true)
  }
  const rowJoin = open('RowViewer', versions[2])
  await until(() => rowJoin.joined && rowJoin.chunks > 0 &&
    rowJoin.scoreEvents.some(p => p.kind === 'scoreboard_score' && p.itemName === 'StyledSwap'),
  'Blank score-row snapshot not received')
  verifyRow(rowJoin, rowJoin.scoreEvents.find(p => p.kind === 'scoreboard_score' && p.itemName === 'StyledSwap'), 0, true)
  await expect(ops[2], row, 'Scoreboard updated')
  await expectCounts(rowBase.map(([c, n]) => [c, n + 3]))
  for (const [c, n] of rowBase) verifyRow(c, c.scoreEvents[n + 2], 0, false)
  const literalBase = rowBase.map(([c, n]) => [c, n + 3])
  const literal = 'Fixed row 一'
  const fixedRow = row + ' fixed {"text":"' + literal + '"}'
  await expect(first, fixedRow, 'command.unknown.command')
  await expect(ops[2], fixedRow, 'Scoreboard updated')
  await expect(ops[2], row + ' fixed "' + literal + '"', 'Scoreboard updated')
  await expect(ops[2], '/scoreboard players get StyledSwap styled', 'Scoreboard score: 0')
  await expect(ops[2], '/scoreboard players remove StyledSwap styled 1', 'Scoreboard updated')
  await expectCounts(literalBase.map(([c, n]) => [c, n + 2]))
  function verifyFixedRow (c, packet, value) {
    assert.deepEqual([packet.kind, packet.itemName, packet.scoreName, packet.value],
      ['scoreboard_score', 'StyledSwap', 'styled', value])
    if (c.version === '1.16.5') {
      assert.equal(packet.number_format, undefined)
      assert.equal(packet.styling, undefined)
    } else {
      assert.equal(packet.number_format, 2)
      assert(JSON.stringify(packet.styling).includes(literal))
    }
  }
  for (const [c, n] of literalBase) {
    verifyFixedRow(c, c.scoreEvents[n], 0)
    verifyFixedRow(c, c.scoreEvents[n + 1], -1)
  }
  const literalJoin = open('LiteralViewer', versions[1])
  await until(() => literalJoin.joined && literalJoin.chunks > 0 &&
    literalJoin.scoreEvents.some(p => p.kind === 'scoreboard_score' && p.itemName === 'StyledSwap'),
  'Fixed score-row snapshot not received')
  verifyFixedRow(literalJoin, literalJoin.scoreEvents.find(p => p.kind === 'scoreboard_score' && p.itemName === 'StyledSwap'), -1)
  await expect(ops[2], row + ' blank', 'Scoreboard updated')
  await expect(ops[2], row, 'Scoreboard updated')
  await expectCounts(literalBase.map(([c, n]) => [c, n + 4]))
  for (const [c, n] of literalBase) {
    verifyRow(c, c.scoreEvents[n + 2], -1, true)
    verifyRow(c, c.scoreEvents[n + 3], -1, false)
  }
  const nameBase = literalBase.map(([c, n]) => [c, n + 4])
  const rowName = '/scoreboard players display name StyledSwap styled'
  const label = 'Label only 一'
  const named = rowName + ' {"text":"' + label + '"}'
  await expect(first, named, 'command.unknown.command')
  await expect(ops[2], '/scoreboard players display name * styled "Label"', 'not a selector')
  await expect(ops[2], '/scoreboard players display name Unknown styled "Label"', 'No such scoreboard score.')
  await expect(ops[2], rowName + ' {"translate":"unsafe"}', 'Expected display name')
  await expect(ops[2], named, 'Scoreboard updated')
  await expect(ops[2], rowName + ' "' + label + '"', 'Scoreboard updated')
  await expect(ops[2], row + ' blank', 'Scoreboard updated')
  await expect(ops[2], '/scoreboard players get StyledSwap styled', 'Scoreboard score: -1')
  await expectCounts(nameBase.map(([c, n]) => [c, n + 2]))
  function verifyName (c, packet, blank, named) {
    verifyRow(c, packet, -1, blank)
    if (c.version === '1.16.5' || !named) assert.equal(packet.display_name, undefined)
    else assert(JSON.stringify(packet.display_name).includes(label))
  }
  for (const [c, n] of nameBase) {
    verifyName(c, c.scoreEvents[n], false, true)
    verifyName(c, c.scoreEvents[n + 1], true, true)
  }
  const nameJoin = open('LabelViewer', versions[2])
  await until(() => nameJoin.joined && nameJoin.chunks > 0 &&
    nameJoin.scoreEvents.some(p => p.kind === 'scoreboard_score' && p.itemName === 'StyledSwap'),
  'Named score-row snapshot not received')
  verifyName(nameJoin, nameJoin.scoreEvents.find(p => p.kind === 'scoreboard_score' && p.itemName === 'StyledSwap'), true, true)
  await expect(ops[2], rowName, 'Scoreboard updated')
  await expectCounts(nameBase.map(([c, n]) => [c, n + 3]))
  for (const [c, n] of nameBase) verifyName(c, c.scoreEvents[n + 2], true, false)
  const styledObserved = ops.map(c => [c, c.scoreEvents.length])
  const styledObjective = format + ' styled '
  const styledRow = row + ' styled '
  const objectiveStyle = '{"color":"gold","bold":true,"italic":false}'
  const rowStyle = '{"color":"#12ab34","underlined":true}'
  await expect(first, styledObjective + objectiveStyle, 'command.unknown.command')
  await expect(first, styledRow + rowStyle, 'command.unknown.command')
  await expect(ops[2], styledObjective + '{"click_event":{"action":"run_command"}}', 'Expected styled numberformat')
  await expect(ops[2], styledRow + '{"text":"not a numeric style"}', 'Expected styled numberformat')
  await expectCounts(styledObserved)
  await expect(ops[2], styledObjective + objectiveStyle, 'Scoreboard updated')
  await expect(ops[1], styledObjective + '{"italic":false,"bold":true,"color":"gold"}', 'Scoreboard updated')
  await expect(ops[2], styledRow + rowStyle, 'Scoreboard updated')
  await expect(ops[1], styledRow + '{"underlined":true,"color":"#12AB34"}', 'Scoreboard updated')
  await expect(ops[2], '/scoreboard players get StyledSwap styled', 'Scoreboard score: -1')
  await expectCounts(styledObserved.map(([c, n]) => [c, n + 2]))
  function verifyStyledNumber (c, packet, expectedStyle) {
    if (c.version === '1.16.5') {
      assert.equal(packet.number_format, undefined)
      assert.equal(packet.styling, undefined)
      return
    }
    assert.equal(packet.number_format, 1, c.version)
    assert.deepEqual(nbt.simplify(packet.styling), expectedStyle)
  }
  const expectObjectiveStyle = { color: 'gold', bold: 1, italic: 0 }
  const expectRowStyle = { color: '#12AB34', underlined: 1 }
  for (const [c, n] of styledObserved) {
    const [objectivePacket, rowPacket] = c.scoreEvents.slice(n)
    assert.deepEqual([objectivePacket.kind, objectivePacket.action, objectivePacket.name],
      ['scoreboard_objective', 2, 'styled'])
    assert.deepEqual([rowPacket.kind, rowPacket.scoreName, rowPacket.itemName, rowPacket.value],
      ['scoreboard_score', 'styled', 'StyledSwap', -1])
    verifyStyledNumber(c, objectivePacket, expectObjectiveStyle)
    verifyStyledNumber(c, rowPacket, expectRowStyle)
  }
  const styleJoin = open('StyleViewer', versions[2])
  const snapshotObjective = () => styleJoin.scoreEvents.find(e => e.kind === 'scoreboard_objective' && e.name === 'styled')
  const snapshotRow = () => styleJoin.scoreEvents.find(e => e.kind === 'scoreboard_score' &&
    e.scoreName === 'styled' && e.itemName === 'StyledSwap')
  await until(() => styleJoin.joined && styleJoin.chunks > 0 && snapshotObjective() && snapshotRow(),
    'Styled objective/row snapshot was not received')
  verifyStyledNumber(styleJoin, snapshotObjective(), expectObjectiveStyle)
  verifyStyledNumber(styleJoin, snapshotRow(), expectRowStyle)
  await expect(ops[2], row, 'Scoreboard updated')
  await expect(ops[2], format, 'Scoreboard updated')
  await expectCounts(styledObserved.map(([c, n]) => [c, n + 4]))
  for (const [c, n] of styledObserved) {
    verifyRow(c, c.scoreEvents[n + 2], -1, false)
    verifyFormat(c, c.scoreEvents[n + 3], 2, false)
  }
  const trigger = 'triggerVote'
  const triggerStart = ops.map(c => [c, c.scoreEvents.length])
  await expect(first, `/trigger ${trigger}`, 'commands.trigger.failed.invalid')
  await expect(first, `/scoreboard objectives add ${trigger} trigger`, 'command.unknown.command')
  await expect(admin, `/scoreboard objectives add ${trigger} trigger {"text":"Vote"}`, 'not displayed')
  await expect(first, `/trigger ${trigger}`, 'commands.trigger.failed.unprimed')
  await expect(admin, '/scoreboard players enable ScoreViewA styled', 'Expected a trigger scoreboard objective')
  await expect(admin, `/scoreboard players enable @a ${trigger}`, 'Expected one online trigger target')
  await expect(first, `/scoreboard players enable ScoreViewA ${trigger}`, 'command.unknown.command')
  await expectCounts(triggerStart)
  for (const [index, actor] of [admin, first, ops[2]].entries()) {
    await expect(admin, `/scoreboard players enable ${actor.username} ${trigger}`, 'Scoreboard updated')
    await expect(actor, `/trigger ${trigger} set 2147483648`, 'signed 32-bit value')
    const verb = ['', ' add -3', ' set 9'][index]
    const key = ['simple', 'add', 'set'][index]
    await expect(actor, `/minecraft:trigger ${trigger}${verb}`, `commands.trigger.${key}.success`)
    await expect(actor, `/trigger ${trigger}`, 'commands.trigger.failed.unprimed')
    await expect(admin, `/scoreboard players get ${actor.username} ${trigger}`, `Scoreboard score: ${[1, -3, 9][index]}`)
  }
  await expectCounts(triggerStart)
  await expect(admin, `/scoreboard objectives setdisplay sidebar.team.white ${trigger}`, 'Scoreboard updated')
  await expectCounts(triggerStart.map(([c, n]) => [c, n + 5]))
  await expect(admin, `/scoreboard players enable ScoreViewA ${trigger}`, 'Scoreboard updated')
  await expect(first, `/trigger ${trigger}`, 'commands.trigger.simple.success')
  await expectCounts(triggerStart.map(([c, n]) => [c, n + 6]))
  for (const [c] of triggerStart) {
    const event = c.scoreEvents.at(-1)
    assert.deepEqual([event.kind, event.itemName, event.scoreName, event.value],
      ['scoreboard_score', 'ScoreViewA', trigger, -2])
  }
  await expect(admin, `/scoreboard players enable ScoreViewA ${trigger}`, 'Scoreboard updated')
  await expect(admin, `/scoreboard players reset ScoreViewA ${trigger}`, 'Scoreboard updated')
  await expect(first, `/trigger ${trigger}`, 'commands.trigger.failed.unprimed')
  console.log('PASS 1.16.5/1.21.4/1.21.11: exact one-use self-trigger, literal OP enable, reset clears lock and visible updates are native.')
  console.log('PASS native styled scoreboard objective and row; exact style NBT, legacy fallback, dedup and snapshots.')
  console.log('PASS native displayed score row label, exact holder, independent numeric format, reset and snapshot.')
  console.log('PASS native fixed score row, unchanged score, dedup, legacy numeric fallback and modern snapshot.')
  console.log('PASS native per-holder blank override, signed updates, reset, legacy fallback and join.')
  console.log('PASS native fixed scoreboard text on 1.21.4/1.21.11, legacy fallback, dedup and snapshot.')
  console.log('PASS native blank scoreboard number format in 1.21.4/1.21.11, legacy fallback, reset, ACL and snapshot.')

  console.log('PASS 1.16.5/1.21.4/1.21.11: exact native score delta, wrapping both ways, zero dedup, capacity and hidden silence.')
  console.log('PASS 1.16.5/1.21.4/1.21.11: coherent native objective title/render, hidden update silence, dedup and current join state.')
  console.log('PASS 1.16.5/1.21.4/1.21.11: signed scoreboard values, exact objective reset, sorted active rejoin, and hidden capacity guard.')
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
