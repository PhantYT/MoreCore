// Exercise opt-in observer pulses with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_OBSERVERS_BINARY=/path/to/morecore node tools/bots/plain-observer-pulses.mjs
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import { Vec3 } from 'vec3'
import prismarineItem from 'prismarine-item'
import { versions } from './local-client.mjs'

const lampHandoffFixture = process.env.MC_PLAIN_OBSERVER_LAMP_HANDOFF === '1'
const lampFixture = process.env.MC_PLAIN_OBSERVER_LAMP === '1'
const gateFixture = process.env.MC_PLAIN_OBSERVER_GATE === '1'
const repeaterPulseFixture = process.env.MC_PLAIN_OBSERVER_REPEATER === '1'
const comparatorPulseFixture = process.env.MC_PLAIN_OBSERVER_COMPARATOR === '1'
const pistonFixture = process.env.MC_PLAIN_OBSERVER_PISTON === '1'
const hopperFixture = process.env.MC_PLAIN_OBSERVER_HOPPER === '1'
const bellFixture = process.env.MC_PLAIN_OBSERVER_BELL === '1'
const bulbFixture = process.env.MC_PLAIN_OBSERVER_COPPER_BULB === '1'
const noteFixture = process.env.MC_PLAIN_OBSERVER_NOTE === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-observers-'))
const binary = process.env.MC_PLAIN_OBSERVERS_BINARY
  ? resolve(process.env.MC_PLAIN_OBSERVERS_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `ObsActor${index}`, level: 3 },
  { version, index, name: `ObsViewer${index}`, level: 3 }
])
function uuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

async function until (ready, message, fail = () => undefined, timeout = 15_000) {
  const end = performance.now() + timeout
  for (;;) {
    const error = fail()
    if (error) throw error
    if (await ready()) return
    if (performance.now() > end) throw new Error(message)
    await sleep(20)
  }
}

async function launch (label, experimental, persistent) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-block-use = true\nexperimental-direct-redstone = true\n' +
    ((experimental || bellFixture || hopperFixture || gateFixture || pistonFixture || comparatorPulseFixture || repeaterPulseFixture) ? 'experimental-observer-pulses = true\n' : '') +
    (experimental && gateFixture ? 'experimental-direct-fence-gates = true\n' : '') +
    (comparatorPulseFixture || repeaterPulseFixture ? 'experimental-flat-wire = true\n' : '') +
    (experimental && comparatorPulseFixture ? 'experimental-comparators = true\n' : '') +
    (experimental && repeaterPulseFixture ? 'experimental-repeaters = true\n' : '') +
    (experimental && pistonFixture ? 'experimental-empty-pistons = true\n' : '') +
    (experimental && hopperFixture ? 'experimental-direct-hopper-lock = true\n' : '') +
    (experimental && bellFixture ? 'experimental-floor-bell-ring = true\n' : '') +
    (lampFixture || lampHandoffFixture ? 'experimental-observer-lamps = true\n' : '') +
    (persistent ? 'persistent = true\n' : ''))
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
  servers.push(server)
  server.closed = new Promise(resolve => {
    proc.once('close', (code, signal) => {
      server.done = true
      resolve({ code, signal })
    })
  })
  proc.once('error', error => { server.error = error })
  proc.stdin.on('error', error => { server.error ??= error })
  for (const stream of [proc.stdout, proc.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      server.lines.push(line)
      if (server.lines.length > 100) server.lines.shift()
      const port = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && port) server.port = Number(port[1])
      if (line.includes('Done (')) server.ready = true
    })
  }
  await until(() => server.port && server.ready, `${label}: fixture did not bind`, () => problem(server))
  return server
}

async function stop (server, graceful) {
  if (!server.done && !server.error) {
    if (graceful) server.proc.stdin.end('stop\n')
    else server.proc.kill()
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const result = await server.closed
    if (graceful) assert.deepEqual(result, { code: 0, signal: null })
  } finally {
    clearTimeout(timer)
  }
}

function problem (server, state) {
  return state?.error ?? server.error ?? (server.done ? new Error('Observer fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], fence: 0, sequence: 0 }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true, physicsEnabled: false
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${name} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked ${name}: ${JSON.stringify(reason)}`) })
  bot._client.on('position', p => {
    state.positions++
    state.position = [p.x, p.y, p.z]
  })
  bot.on('messagestr', text => state.messages.push(text))
  return state
}

function positionPacket (state, at, onGround) {
  const [x, y, z] = at
  state.bot.entity.position.set(x, y, z)
  state.bot.entity.onGround = onGround
  const flags = state.legacy ? { onGround } : { flags: { onGround, hasHorizontalCollision: false } }
  state.bot._client.write('position', { x, y, z, ...flags })
}

const equal = (a, b) => a?.length === b.length && b.every((value, i) => value === a[i])


async function check (server, actor, viewer, enabled, persistent) {
  const x = 5.5 + Number(actor.name.at(-1)) * 160
  const states = [actor, viewer]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const fence = async (client = actor) => {
    const marker = `mcobserver_${client.name}_${++client.fence}`
    client.bot.chat('/me ' + marker)
    await wait(() => client.messages.some(m => m.includes(marker)), 'packet fence missing')
  }
  await Promise.all(states.map(async (client, i) => {
    const at = [x + 3 * i, 4, 5.5 + 2 * i]
    await wait(() => client.bot.entity && client.positions, 'client did not join')
    const previous = client.positions
    client.bot.chat('/tp ' + at.join(' '))
    await wait(() => client.positions > previous && equal(client.position, at), 'fixture teleport missing')
    await wait(() => client.bot.blockAt(new Vec3(Math.floor(at[0]), 3, Math.floor(at[2])))?.name === 'grass_block',
      'flat terrain missing')
    positionPacket(client, at, true)
    await fence(client)
  }))
  const observer = new Vec3(Math.floor(x), 4, 7)
  const front = observer.offset(0, 0, 1)
  const back = observer.offset(0, 0, -1)
  const side = observer.offset(1, 0, 0)
  const unrelated = observer.offset(-1, 0, 0)
  const block = (state, pos) => state.bot.blockAt(pos)
  const has = (pos, name) => states.every(state => block(state, pos)?.name === name)
  const prop = (pos, key, expected) => states.every(state =>
    String(block(state, pos)?.getProperties()?.[key]) === String(expected))
  const Item = prismarineItem(actor.bot.registry)
  const use = (item, target) => {
    actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(new Item(actor.bot.registry.itemsByName[item].id, 1)) })
    actor.bot._client.write('held_item_slot', { slotId: 0 })
    actor.bot._client.write('block_place', {
      hand: 0, location: target.offset(0, -1, 0), direction: 1, cursorX: 0.5,
      cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
    })
  }
  const place = async (item, target) => {
    use(item, target)
    await wait(() => has(target, item), 'placement missing for ' + item)
  }
  const dig = location => actor.bot._client.write('block_dig', {
    status: 0, location, face: 1, sequence: ++actor.sequence
  })
  const ground = actor.legacy ? { onGround: true } :
    { flags: { onGround: true, hasHorizontalCollision: false } }
  actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
  if (lampHandoffFixture) {
    await place('redstone_lamp', back)
    await place('redstone_lamp', side)
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    // Use a western source so there is no redstone-block adjacent to the
    // observer itself or to the side lamp.
    const source = back.offset(-1, 0, 0)
    await place('redstone_block', source)
    if (persistent) {
      // The persistent control disables ordinary power as well.
      await sleep(350)
      assert.ok(prop(back, 'lit', false) && prop(side, 'lit', false))
      return
    }
    await wait(() => prop(back, 'lit', true), 'direct source did not light lamp')
    const seen = states.map(() => [])
    for (const [i, state] of states.entries()) {
      state.bot.on('blockUpdate', (_old, next) => {
        if (!next) return
        const part = next.position.equals(observer) && next.name === 'observer' ? 'observer'
          : next.position.equals(back) && next.name === 'redstone_lamp' ? 'rear'
          : next.position.equals(side) && next.name === 'redstone_lamp' ? 'side' : undefined
        if (part) seen[i].push([part, String(next.getProperties()[part === 'observer' ? 'powered' : 'lit'])])
      })
    }
    // Same actor, ordered edits. The replacement front edge rises two ticks
    // into the ordinary lamp's four-tick off timer.
    dig(source)
    use('stone', front)
    await wait(() => has(source, 'air') && has(front, 'stone'), 'handoff edits missing')
    await wait(() => prop(back, 'lit', false), 'handoff did not release its lamp')
    await sleep(350)
    const expected = enabled
      ? [['observer', 'true'], ['observer', 'false'], ['rear', 'false']]
      : [['rear', 'false']]
    for (const events of seen) assert.deepEqual(events, expected,
      'ordinary off must hand over before fall without a light rewrite or premature darkness')
    assert.ok(prop(side, 'lit', false))
    console.log(`PASS ${actor.version}: pending ordinary lamp off transfers to observer when admitted (flag ${enabled}).`)
    return
  }
  if (lampFixture) {
    await place('redstone_lamp', back)
    await place('redstone_lamp', side)
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    const continued = back.offset(-1, 0, 0)
    const seen = states.map(() => [])
    let repower = false
    for (const [i, state] of states.entries()) {
      state.bot.on('blockUpdate', (_old, next) => {
        if (!next) return
        const part = next.position.equals(observer) && next.name === 'observer' ? 'observer'
          : next.position.equals(back) && next.name === 'redstone_lamp' ? 'rear'
          : next.position.equals(side) && next.name === 'redstone_lamp' ? 'side' : undefined
        if (!part) return
        const on = String(next.getProperties()[part === 'observer' ? 'powered' : 'lit'])
        seen[i].push([part, on])
        if (i === 0 && part === 'observer' && on === 'false' && repower) {
          repower = false
          use('redstone_block', continued)
        }
      })
    }
    await place('stone', front)
    if (!enabled) {
      await sleep(600)
      assert.ok(seen.every(e => e.length === 0) && prop(back, 'lit', false) && prop(side, 'lit', false),
        'disabled or persistent observer powered a lamp')
      return
    }
    await wait(() => seen.every(e => e.filter(([part]) => part === 'observer').length >= 2),
      'observer failed to pulse')
    await sleep(350)
    const first = [['observer', 'true'], ['rear', 'true'], ['observer', 'false'], ['rear', 'false']]
    for (const events of seen) assert.deepEqual(events, first, 'wrong rear lamp pulse or premature fall')

    repower = true
    dig(front)
    await wait(() => has(continued, 'redstone_block'), 'continuing source was not installed at pulse fall')
    await sleep(450)
    for (const events of seen) {
      assert.deepEqual(events.slice(4), first.slice(0, 3), 'continuing source did not cancel delayed darkness')
    }
    assert.ok(prop(back, 'lit', true) && prop(side, 'lit', false), 'wrong post-pulse lamps')
    dig(continued)
    await wait(() => prop(back, 'lit', false), 'lamp did not release after final source removal')
    for (const events of seen) assert.deepEqual(events.slice(4), first, 'lamp emitted duplicate transitions')
    console.log(`PASS ${actor.version}: rear observer lamp delays darkness; continued direct source cancels off until removed.`)
    return
  }
  if (gateFixture) {
    await place('oak_fence_gate', back)
    await place('oak_fence_gate', side)
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    assert.ok([back, side].every(pos => prop(pos, 'facing', 'south') &&
      prop(pos, 'in_wall', false) && prop(pos, 'powered', false) && prop(pos, 'open', false)))
    const events = states.map(() => [])
    for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_old, next) => {
      if (!next) return
      const part = next.position.equals(observer) && next.name === 'observer' ? 'observer'
        : next.position.equals(back) && next.name === 'oak_fence_gate' ? 'rear'
        : next.position.equals(side) && next.name === 'oak_fence_gate' ? 'side' : undefined
      if (part) {
        const { powered, open, facing, in_wall } = next.getProperties()
        events[i].push(part === 'observer' ? [part, powered] : [part, powered, open, facing, in_wall])
      }
    })
    await place('stone', unrelated)
    await sleep(350)
    assert.ok(events.every(e => e.length === 0), 'side edit armed observer')
    await place('stone', front)
    if (persistent) {
      await sleep(400)
      assert.ok(events.every(e => e.length === 0), 'persistent observer reached the gate')
      return
    }
    const observerEdges = n => events.every(e => e.filter(([part]) => part === 'observer').length >= n)
    await wait(() => observerEdges(2), 'native observer did not finish its first pulse')
    await fence()
    await sleep(120)
    console.log(`CONTROL ${actor.version}: actual observer finished both edges beside a rear and side gate (gate flag ${enabled}).`)
    const pair = enabled
      ? [['observer', true], ['rear', true, true, 'south', false], ['observer', false], ['rear', false, false, 'south', false]]
      : [['observer', true], ['observer', false]]
    for (const applied of events) assert.deepEqual(applied, pair, 'incorrect exact rear gate open/close')
    dig(front)
    await wait(() => observerEdges(4), 'native observer did not finish its second pulse')
    await fence()
    await sleep(120)
    for (const applied of events) assert.deepEqual(applied, [...pair, ...pair])
    assert.ok([back, side].every(pos => prop(pos, 'powered', false) && prop(pos, 'open', false)))
    console.log(`PASS ${actor.version}: only rear gate opens during exact active observer pulse (gate flag ${enabled}).`)
    return
  }
  if (repeaterPulseFixture) {
    actor.bot._client.write('look', { yaw: 180, pitch: 0, ...ground })
    await place('repeater', back)
    await place('repeater', side)
    const lamp = back.offset(0, 0, -1)
    positionPacket(actor, [x - 2, 4, 5.5], true)
    await fence()
    await place('redstone_lamp', lamp)
    // Select four redstone ticks, longer than the observer's two game ticks.
    actor.bot._client.write('held_item_slot', { slotId: 1 })
    for (let delay = 2; delay <= 4 && enabled; ++delay) {
      actor.bot._client.write('block_place', {
        hand: 0, location: back, direction: 1, cursorX: 0.5, cursorY: 0.1, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
      })
      await wait(() => prop(back, 'delay', delay), 'repeater delay did not cycle')
    }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(back, 'facing', 'south') &&
      prop(side, 'facing', 'south') && prop(lamp, 'lit', false))
    const events = states.map(() => [])
    for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_prev, next) => {
      if (!next) return
      const { name, position: at } = next
      const { powered, lit } = next.getProperties()
      if (at.equals(observer) && name === 'observer') events[i].push(['observer', powered])
      else if (at.equals(back) && name === 'repeater') events[i].push(['rear', powered])
      else if (at.equals(side) && name === 'repeater') events[i].push(['side', powered])
      else if (at.equals(lamp) && name === 'redstone_lamp') events[i].push(['lamp', lit])
    })
    await place('stone', front)
    if (enabled) {
      await wait(() => events.every(e => e.some(([part, lit]) => part === 'lamp' && !lit)),
        'delayed repeater pulse did not light and release its lamp')
    } else {
      await sleep(1150)
    }
    await fence()
    for (const seen of events) assert.deepEqual(seen, enabled
      ? [['observer', true], ['observer', false], ['rear', true], ['lamp', true], ['rear', false], ['lamp', false]]
      : persistent ? [] : [['observer', true], ['observer', false]])
    console.log(`PASS ${actor.version}: direct rear observer latches a short delayed repeater pulse (flag ${enabled}, persistent ${persistent}).`)
    return
  }
  if (comparatorPulseFixture) {
    const dust = back.offset(0, 0, -1)
    actor.bot._client.write('look', { yaw: 180, pitch: 0, ...ground })
    await place('comparator', back)
    await place('comparator', side)
    use('redstone', dust)
    await wait(() => has(dust, 'redstone_wire'), 'comparator output dust did not deploy')
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    assert.ok(prop(back, 'facing', 'south') && prop(side, 'facing', 'south') && prop(dust, 'power', 0))
    const events = states.map(() => [])
    for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_prev, next) => {
      if (!next) return
      const { position: at, name } = next
      const { powered, power } = next.getProperties()
      if (at.equals(observer) && name === 'observer') events[i].push(['observer', powered])
      else if (at.equals(back) && name === 'comparator') events[i].push(['rear', powered])
      else if (at.equals(side) && name === 'comparator') events[i].push(['side', powered])
      else if (at.equals(dust) && name === 'redstone_wire') events[i].push(['dust', Number(power)])
    })
    await place('stone', front)
    if (persistent) await sleep(350)
    else await wait(() => events.every(e => e.filter(([part]) => part === 'observer').length >= 2),
      'actual observer did not finish its pulse')
    await fence()
    await sleep(200)
    for (const seen of events) {
      assert.deepEqual(seen.filter(([part]) => part === 'observer'), persistent ? [] : [['observer', true], ['observer', false]])
      assert.deepEqual(seen.filter(([part]) => part === 'rear'), enabled ? [['rear', true], ['rear', false]] : [])
      assert.deepEqual(seen.filter(([part]) => part === 'dust'), enabled ? [['dust', 15], ['dust', 0]] : [])
      assert.ok(!seen.some(([part]) => part === 'side'), 'perpendicular comparator changed')
    }
    assert.ok(prop(back, 'powered', false) && prop(side, 'powered', false) && prop(dust, 'power', 0))
    console.log(`PASS ${actor.version}: direct rear observer comparator pulse and exact dust (flag ${enabled}, persistent ${persistent}).`)
    return
  }
  if (pistonFixture) {
    const head = back.offset(0, 0, -1)
    await place('piston', back)
    await place('piston', side)
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    assert.ok(prop(back, 'facing', 'north') && prop(side, 'facing', 'north') && has(head, 'air'))
    // Free the rear piston head cell before starting a real pulse.
    positionPacket(actor, [x - 1, 4, 5.5], true)
    await fence(actor)
    const events = states.map(() => [])
    for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_prev, next) => {
      if (!next) return
      const { position: at, name } = next
      const { powered, extended, facing, type } = next.getProperties()
      if (at.equals(observer) && name === 'observer') events[i].push(['observer', powered])
      else if (at.equals(back) && name === 'piston') events[i].push(['base', extended, facing])
      else if (at.equals(head)) events[i].push(['head', name, facing, type])
      else if (at.equals(side) && name === 'piston') events[i].push(['side', extended])
    })
    await place('stone', front)
    if (persistent) await sleep(350)
    else await wait(() => events.every(e => e.filter(([part]) => part === 'observer').length >= 2),
      'actual observer did not commit both edges')
    await fence()
    await sleep(200)
    for (const seen of events) {
      assert.deepEqual(seen.filter(([part]) => part === 'observer'), persistent ? [] : [['observer', true], ['observer', false]])
      assert.deepEqual(seen.filter(([part]) => part === 'base'), enabled ? [['base', true, 'north'], ['base', false, 'north']] : [])
      assert.deepEqual(seen.filter(([part]) => part === 'head'), enabled ? [['head', 'piston_head', 'north', 'normal'], ['head', 'air', undefined, undefined]] : [])
      assert.ok(!seen.some(([part]) => part === 'side'), 'perpendicular piston changed')
    }
    assert.ok(prop(back, 'extended', false) && prop(side, 'extended', false) && has(head, 'air'))
    console.log(`PASS ${actor.version}: exact rear observer pulse and empty piston stroke (flag ${enabled}, persistent ${persistent}).`)
    return
  }
  if (hopperFixture) {
    await place('hopper', back)
    await place('hopper', side)
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    const events = states.map(() => [])
    for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_old, next) => {
      if (!next) return
      const part = next.position.equals(observer) && next.name === 'observer' ? 'observer'
        : next.position.equals(back) && next.name === 'hopper' ? 'rear'
        : next.position.equals(side) && next.name === 'hopper' ? 'side' : undefined
      if (part) {
        const { powered, enabled, facing } = next.getProperties()
        events[i].push(part === 'observer' ? [part, powered] : [part, enabled, facing])
      }
    })
    await place('stone', unrelated)
    await sleep(350)
    assert.ok(events.every(e => e.length === 0), 'side edit armed observer')
    await place('stone', front)
    if (persistent) {
      await sleep(400)
      assert.ok(events.every(e => e.length === 0), 'persistent observer reached the hopper')
      return
    }
    const observerEdges = n => events.every(e => e.filter(([part]) => part === 'observer').length >= n)
    await wait(() => observerEdges(2), 'native observer did not finish its first pulse')
    await fence()
    await sleep(120)
    console.log(`CONTROL ${actor.version}: actual observer finished both edges beside a rear and side hopper (lock flag ${enabled}).`)
    const pair = enabled
      ? [['observer', true], ['rear', false, 'down'], ['observer', false], ['rear', true, 'down']]
      : [['observer', true], ['observer', false]]
    for (const applied of events) assert.deepEqual(applied, pair, 'incorrect exact rear hopper lock/unlock')
    dig(front)
    await wait(() => observerEdges(4), 'native observer did not finish its second pulse')
    await fence()
    await sleep(120)
    for (const applied of events) assert.deepEqual(applied, [...pair, ...pair])
    assert.ok(prop(back, 'enabled', true) && prop(side, 'enabled', true))
    console.log(`PASS ${actor.version}: only rear hopper locks during exact active observer pulse (lock flag ${enabled}).`)
    return
  }
  if (bellFixture) {
    for (const bell of [back, side]) {
      const floor = bell.offset(0, -1, 0)
      dig(floor)
      await wait(() => has(floor, 'air'), 'could not expose stone bell footing')
      await place('stone', floor)
      await place('bell', bell)
      assert.ok(prop(bell, 'attachment', 'floor') && prop(bell, 'facing', 'south'))
    }
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    const actions = states.map(() => [])
    const sounds = states.map(() => [])
    const edges = states.map(() => [])
    for (const [i, state] of states.entries()) {
      state.bot._client.on('block_action', event => {
        if (back.equals(event.location) || side.equals(event.location)) actions[i].push(event)
      })
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') sounds[i].push(event)
        })
      }
      state.bot.on('blockUpdate', (_prev, next) => {
        if (!next) return
        const part = next.position.equals(observer) && next.name === 'observer' ? 'observer'
          : next.position.equals(back) && next.name === 'bell' ? 'rear'
          : next.position.equals(side) && next.name === 'bell' ? 'side' : undefined
        if (part) edges[i].push([part, String(next.getProperties().powered)])
      })
    }
    const rings = n => actions.every(list => list.length === n) && sounds.every(list => list.length === n)
    await place('stone', unrelated)
    await sleep(350)
    assert.ok(edges.every(list => list.length === 0) && rings(0), 'side edit armed observer')
    await place('stone', front)
    if (persistent) {
      await sleep(350)
      assert.ok(edges.every(list => list.length === 0) && rings(0), 'persistent guard let a pulse through')
      return
    }
    const settled = n => edges.every(list => list.filter(([part]) => part === 'observer').length >= n)
    await wait(() => settled(2), 'native observer did not finish its first pulse')
    console.log(`CONTROL ${actor.version}: actual observer pulse completed behind the mounted bell (bell flag ${enabled}).`)
    await wait(() => rings(enabled ? 1 : 0), 'committed observer pulse did not ring precisely one rear bell')
    dig(front)
    await wait(() => settled(4) && rings(enabled ? 2 : 0), 'second pulse did not produce the exact rear bell result')
    await fence()
    await sleep(250)
    const one = enabled
      ? [['observer', 'true'], ['rear', 'true'], ['observer', 'false'], ['rear', 'false']]
      : [['observer', 'true'], ['observer', 'false']]
    for (const list of edges) assert.deepEqual(list, [...one, ...one])
    assert.ok(actions.every(list => list.every(packet => back.equals(packet.location) && packet.byte1 === 1 && packet.byte2 === 3)))
    assert.ok(rings(enabled ? 2 : 0), 'extra ring on fall or side')
    console.log(`PASS ${actor.version}: exact scheduled rear observer pulse rings once per rise (bell flag ${enabled}).`)
    return
  }
  if (bulbFixture) {
    const item = 'waxed_oxidized_copper_bulb'
    const hasBulb = !!actor.bot.registry.itemsByName[item]
    if (hasBulb) {
      await place(item, back)
      await place(item, side)
    } else assert.equal(actor.version, '1.16.5')
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    const events = states.map(() => [])
    for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_old, next) => {
      if (!next) return
      const part = next.position.equals(observer) && next.name === 'observer' ? 'observer'
        : next.position.equals(back) && next.name === item ? 'rear'
        : next.position.equals(side) && next.name === item ? 'side' : undefined
      if (part) {
        const { powered, lit } = next.getProperties()
        events[i].push(part === 'observer' ? [part, powered] : [part, powered, lit])
      }
    })
    await place('stone', unrelated)
    await sleep(350)
    assert.ok(events.every(e => e.length === 0), 'side edit armed observer')
    await place('stone', front)
    if (!enabled) {
      await sleep(400)
      assert.ok(events.every(e => e.length === 0), 'disabled or persistent observer reached a bulb')
      console.log(`PASS ${actor.version}: unset or persistent pulse leaves copper bulbs untouched.`)
      return
    }
    const observerEdges = n => events.every(e => e.filter(([part]) => part === 'observer').length >= n)
    await wait(() => observerEdges(2), 'native observer did not finish its first pulse')
    await fence()
    await sleep(120)
    console.log(`CONTROL ${actor.version}: real observer completed both edges toward the rear cell.`)
    const pair = lit => hasBulb
      ? [['observer', true], ['rear', true, lit], ['observer', false], ['rear', false, lit]]
      : [['observer', true], ['observer', false]]
    for (const applied of events) assert.deepEqual(applied, pair(true), 'only rear bulb should latch and retain light after first pulse')
    dig(front)
    await wait(() => observerEdges(4), 'native observer did not finish its second pulse')
    await fence()
    await sleep(120)
    for (const applied of events) assert.deepEqual(applied, [...pair(true), ...pair(false)], 'second pulse should turn off retained rear light only')
    if (hasBulb) assert.ok(prop(back, 'lit', false) && prop(back, 'powered', false) &&
      prop(side, 'lit', false) && prop(side, 'powered', false), 'rear or side bulb did not settle to dark/idle')
    console.log(`PASS ${actor.version}: exactly the rear copper bulb responds once per confirmed observer pulse.`)
    return
  }
  if (noteFixture) {
    await place('note_block', back)
    await place('note_block', side)
    await place('observer', observer)
    assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
    const events = states.map(() => [])
    const heard = states.map(() => [])
    for (const [i, state] of states.entries()) {
      state.bot.on('blockUpdate', (_old, next) => {
        if (!next) return
        const part = next.position.equals(observer) && next.name === 'observer' ? 'observer'
          : next.position.equals(back) && next.name === 'note_block' ? 'rear'
          : next.position.equals(side) && next.name === 'note_block' ? 'side' : undefined
        if (part) events[i].push([part, String(next.getProperties().powered)])
      })
      for (const name of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(name, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.note_block.harp') {
            heard[i].push(event)
          }
        })
      }
    }
    const expected = [['observer', 'true'], ['rear', 'true'], ['observer', 'false'], ['rear', 'false']]
    await place('stone', unrelated)
    await sleep(350)
    assert.ok(events.every(e => e.length === 0), 'side edit armed observer')
    await place('stone', front)
    if (!enabled) {
      await sleep(400)
      assert.ok(events.every(e => e.length === 0) && heard.every(sounds => sounds.length === 0),
        'disabled or persistent observer powered a note')
      return
    }
    await wait(() => events.every(e => e.filter(([part]) => part === 'observer').length >= 2),
      'observer failed to pulse')
    await fence()
    await sleep(120)
    for (const [i, applied] of events.entries()) {
      assert.deepEqual(applied, expected, 'only rear note should follow both ordered observer edges')
      assert.equal(heard[i].length, 1, 'rear note did not play exactly once')
      assert.equal(heard[i][0].pitch, Math.fround(0.5))
    }
    assert.ok(prop(back, 'note', 0) && prop(back, 'powered', false) && prop(side, 'powered', false))
    // Replacement before the scheduled rise must retire the original event.
    dig(front)
    dig(observer)
    use('observer', observer)
    await fence()
    await wait(() => has(front, 'air') && has(observer, 'observer'), 'replacement was not committed')
    await sleep(350)
    assert.ok(heard.every(sounds => sounds.length === 1), 'canceled pulse replayed the note')
    console.log(`PASS ${actor.version}: only in-chunk rear note sees both observer edges, sounds once and ignores canceled pulse.`)
    return
  }
  await place('redstone_lamp', back)
  await place('redstone_lamp', side)
  await place('observer', observer)
  assert.ok(prop(observer, 'facing', 'south') && prop(observer, 'powered', false))
  const events = new Map()
  for (const state of states) {
    const seen = []
    events.set(state, seen)
    state.bot.on('blockUpdate', (_old, next) => {
      if (!next) return
      const { position: p } = next
      const kind = p.equals(observer) && next.name === 'observer' ? 'observer'
        : p.equals(back) && next.name === 'redstone_lamp' ? 'back'
        : p.equals(side) && next.name === 'redstone_lamp' ? 'side' : undefined
      if (kind) seen.push([kind, String(next.getProperties()[kind === 'observer' ? 'powered' : 'lit'])])
    })
  }
  const phase = 'observer'
  const only = (view, kind) => events.get(view).filter(([seen]) => seen === kind).map(([, value]) => value)
  const sidesNeverLit = () => states.every(view => !only(view, 'side').includes('true'))
  await place('stone', unrelated)
  await sleep(350)
  assert.ok(states.every(view => only(view, phase).length === 0), 'side edit armed observer')
  await place('stone', front)
  if (!enabled) {
    await sleep(400)
    assert.ok(states.every(view => only(view, phase).length === 0 && !only(view, 'back').includes('true')))
    console.log(`PASS ${actor.version}: observer remains dormant when unset or persistent.`)
    return
  }
  await wait(() => states.every(view => only(view, phase).length >= 2),
    'front placement did not finish one pulse')
  for (const view of states) {
    assert.deepEqual(only(view, phase), ['true', 'false'])
    assert.ok(!only(view, 'back').includes('true'))
  }
  assert.ok(sidesNeverLit())
  // Three packets in one write sequence: front removal arms, observer removal
  // invalidates, and same-facing replacement must not inherit the stale pulse.
  dig(front)
  dig(observer)
  use('observer', observer)
  await fence()
  await wait(() => has(front, 'air') && has(observer, 'observer'), 'ABA setup was not committed')
  await sleep(400)
  for (const view of states) {
    assert.equal(only(view, phase).filter(value => value === 'true').length, 1, 'stale observer pulse fired')
  }
  await place('stone', front)
  await wait(() => states.every(view => only(view, phase).filter(value => value === 'true').length === 2)
    && prop(observer, 'powered', false), 'observer did not re-arm and settle after replacement')
  assert.ok(sidesNeverLit())
  assert.ok(states.every(view => !only(view, 'back').includes('true')))
  console.log(`PASS ${actor.version}: front only, no lamp output, ordered pulse, no stale edge after replacement.`)

  // Both chunks were already streamed to actor and viewer; real commands edit
  // immediately adjacent cells across x=15/16 in the same owned region.
  const cross = new Vec3(Math.floor(x / 16) * 16 + 15, 4, 9)
  const nextChunk = cross.offset(1, 0, 0)
  const wrongSide = cross.offset(0, 0, 1)
  await wait(() => [cross, nextChunk].every(p => has(p.offset(0, -1, 0), 'grass_block')),
    'both seam chunks were not streamed')
  const cmdSet = (p, value) => actor.bot.chat(`/setblock ${p.x} ${p.y} ${p.z} minecraft:${value}`)
  const seamActor = [cross.x - 1.5, 4, cross.z + 0.5]
  const beforeSeam = actor.positions
  actor.bot.chat('/tp ' + seamActor.join(' '))
  await wait(() => actor.positions > beforeSeam && equal(actor.position, seamActor), 'seam teleport missing')
  positionPacket(actor, seamActor, true)
  actor.bot._client.write('look', { yaw: -90, pitch: 0, ...ground })
  await fence()
  await place('observer', cross)
  assert.ok(prop(cross, 'facing', 'east'), 'seam observer did not face east')
  const seamEvents = new Map(states.map(view => [view, []]))
  for (const view of states) {
    view.bot.on('blockUpdate', (_old, next) => {
      if (next?.name === 'observer' && next.position.equals(cross)) {
        seamEvents.get(view).push(String(next.getProperties().powered))
      }
    })
  }
  cmdSet(wrongSide, 'stone')
  await wait(() => has(wrongSide, 'stone'), 'seam side edit missing')
  await sleep(350)
  assert.ok(states.every(view => seamEvents.get(view).length === 0), 'side edit armed seam observer')
  cmdSet(nextChunk, 'stone')
  await wait(() => has(nextChunk, 'stone') && states.every(view => seamEvents.get(view).length >= 2),
    'cross-chunk front edit did not settle')
  for (const view of states) assert.deepEqual(seamEvents.get(view), ['true', 'false'])
  cmdSet(nextChunk, 'stone')
  await fence()
  await sleep(350)
  for (const view of states) assert.deepEqual(seamEvents.get(view), ['true', 'false'])
  console.log(`PASS ${actor.version}: loaded chunk seam front-only pulse, exact actor/viewer states, no-op suppressed.`)
  const rear = cross.offset(-1, 0, 0)
  const perpendicular = cross.offset(0, 0, -1)
  await place('observer', rear)
  actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
  await fence()
  await place('observer', perpendicular)
  assert.ok(prop(rear, 'facing', 'east') && prop(perpendicular, 'facing', 'south'))
  const chain = new Map(states.map(view => [view, []]))
  for (const view of states) {
    view.bot.on('blockUpdate', (_old, next) => {
      if (next?.name !== 'observer') return
      const position = next.position
      const part = position.equals(cross) ? 'source' : position.equals(rear) ? 'rear'
        : position.equals(perpendicular) ? 'side' : undefined
      if (part) chain.get(view).push([part, String(next.getProperties().powered)])
    })
  }
  cmdSet(nextChunk, 'air')
  await wait(() => has(nextChunk, 'air') && states.every(view =>
    chain.get(view).some(([part, powered]) => part === 'rear' && powered === 'false')),
  'rear observer did not settle')
  await sleep(350)
  for (const view of states) {
    const seen = chain.get(view)
    assert.deepEqual(seen.filter(([part]) => part === 'source').map(([, p]) => p), ['true', 'false'])
    assert.deepEqual(seen.filter(([part]) => part === 'rear').map(([, p]) => p), ['true', 'false'])
    assert.ok(!seen.some(([part]) => part === 'side'))
    assert.equal(seen[0][0], 'source', 'rear got a pulse before source')
  }
  console.log(`PASS ${actor.version}: straight rear observer pulses once; perpendicular observer untouched.`)
}

try {
  for (const [label, feature, persistent] of [
    ['default-off', false, false],
    ['persistent-guard', true, true],
    ['volatile-on', true, false]
  ]) {
    const server = await launch(label, feature, persistent)
    await Promise.all(versions.map((_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), feature && !persistent, persistent)))
    await stop(server, true)
  }
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
