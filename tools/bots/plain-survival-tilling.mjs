// Exercise opt-in trusted Survival hoe durability with real loopback clients.
// Run: MC_PLAIN_SURVIVAL_TILLING_BINARY=/path/to/morecore node tools/bots/plain-survival-tilling.mjs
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

const offhand = process.env.MC_PLAIN_SURVIVAL_TILLING_OFFHAND === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-survival-tilling-'))
const binary = process.env.MC_PLAIN_SURVIVAL_TILLING_BINARY
  ? resolve(process.env.MC_PLAIN_SURVIVAL_TILLING_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `SurHoeActor${index}`, level: 3 },
  { version, index, name: `SurHoeViewer${index}`, level: 3 }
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

async function launch (label, experimental) {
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\nexperimental-farmland-tilling = true\n' +
    (experimental ? 'experimental-survival-farmland-tilling = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Survival hoe fixture unexpectedly stopped') : undefined)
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

async function check (server, actor, viewer, enabled) {
  const x = 15.5 + Number(actor.name.at(-1)) * 160
  const anchor = [x, 4, 5.5]
  const wait = (ready, message, timeout) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer), timeout)
  const sendFence = async (state = actor) => {
    const marker = `mcsurhoe_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(m => m.includes(marker)), 'server never processed packet fence')
    await sleep(120)
  }
  const teleport = async (state, at) => {
    await wait(() => state.bot.entity && state.positions, 'client did not join')
    const previous = state.positions
    state.bot.chat('/tp ' + at.join(' '))
    await wait(() => state.positions > previous && equal(state.position, at), state.name + ': missing fixture teleport')
    const [x, y, z] = at
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === 'grass_block',
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 5, 4, 9.5])])
  const corner = new Vec3(Math.floor(x), 4, 7)
  const dirt = corner
  const coarse = corner.offset(1, 0, 0)
  const covered = corner.offset(2, 0, 0)
  const stone = corner.offset(3, 0, 0)
  const cropped = corner.offset(0, 0, 1)
  const last = corner.offset(1, 0, 1)
  const cap = covered.offset(0, 1, 0)
  const wheat = cropped.offset(0, 1, 0)
  const hidden = corner.offset(0, 0, -4)
  const wallBase = hidden.offset(0, 0, 1)
  const wall = wallBase.offset(0, 1, 0)
  const Item = prismarineItem(actor.bot.registry)
  const participants = [actor, viewer]
  const has = (pos, name) => participants.every(state => state.bot.blockAt(pos)?.name === name)
  const farmland = pos => has(pos, 'farmland') && participants.every(state =>
    Number(state.bot.blockAt(pos)?.getProperties()?.moisture) === 0)
  const hoeId = actor.bot.registry.itemsByName.wooden_hoe.id
  const slots = []
  const events = []
  actor.bot._client.on('set_slot', p => {
    if (p.windowId === 0 || p.windowId === -2) {
      slots[p.slot] = p.item
      events.push(p)
    }
  })
  actor.bot._client.on('window_items', p => {
    if (p.windowId === 0) for (const [i, item] of p.items.entries()) slots[i] = item
  })
  const damage = item => actor.legacy
    ? item?.nbtData?.value?.Damage?.value ?? 0
    : item?.components?.find(component => component.type === 'damage')?.data ?? 0
  const heldAt = (slot, expected) => slots[slot]?.itemId === hoeId && slots[slot].itemCount === 1 &&
    damage(slots[slot]) === expected
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const provision = (itemName, slot) => {
    const item = new Item(actor.bot.registry.itemsByName[itemName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    select(slot)
  }
  const use = (support, direction = 1, hand = 0) => actor.bot._client.write('block_place', {
    hand, location: support, direction, cursorX: 0.5,
    cursorY: direction === 1 ? 1 : direction === 0 ? 0 : 0.5,
    cursorZ: direction === 2 ? 0 : direction === 3 ? 1 : 0.5,
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  for (const [pos, name] of [[dirt, 'dirt'], [coarse, 'coarse_dirt'], [covered, 'dirt'], [stone, 'stone'],
    [cropped, 'farmland'], [last, 'dirt'], [cap, 'stone'], [hidden, 'dirt'],
    [wallBase, 'stone'], [wall, 'stone']]) {
    provision(name, 0)
    use(pos.offset(0, -1, 0))
    await wait(() => has(pos, name), `did not place ${name} at ${pos}`)
  }
  provision('wheat_seeds', 1)
  use(cropped)
  await wait(() => has(wheat, 'wheat'), 'planted farmland test did not replicate')
  provision('wooden_hoe', 4)
  await sendFence()
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival')
  await sendFence()

  use(dirt)
  await sendFence()
  assert.ok(has(dirt, 'dirt'), 'an unattested Creative hoe altered the soil after switching to Survival')
  assert.ok(events.filter(p => p.slot === 40).every(p => damage(p.item) === 0),
    'an unattested Creative hoe took wear on refusal')

  const trusted = 41
  select(trusted - 36)
  actor.bot.chat('/morecore test-hoe wooden_hoe')
  await sendFence()
  if (!enabled) {
    assert.notEqual(slots[trusted]?.itemId, hoeId, 'test hoe issued when Survival hoe feature is off')
    use(dirt)
    await sendFence()
    assert.ok(has(dirt, 'dirt'))
    console.log(`PASS ${actor.version}: Creative tilling alone cannot issue/use trusted Survival hoes.`)
    return
  }
  await wait(() => heldAt(trusted, 0), 'trusted Survival hoe did not arrive in the selected empty slot')
  use(hidden)
  use(dirt, 3) // The south face points away from the player at z = 5.5.
  await sendFence()
  assert.ok(has(hidden, 'dirt') && has(dirt, 'dirt') && heldAt(trusted, 0),
    'an occluded target or opposite face changed soil or spent the hoe')
  const accepted = events.length
  use(dirt)
  await wait(() => farmland(dirt) && heldAt(trusted, 1), 'valid Survival action did not produce both farmland and damage1')
  await sendFence()
  assert.deepEqual(events.slice(accepted).filter(p => p.slot === trusted).map(p => damage(p.item)), [1],
    'one accepted action did not produce one exact durability update')

  const denied = events.length
  for (const pos of [covered, stone, cropped, wheat]) use(pos)
  use(last, 0)
  await sendFence()
  assert.ok(has(covered, 'dirt') && has(cap, 'stone') && has(stone, 'stone') &&
    farmland(cropped) && has(wheat, 'wheat') && has(last, 'dirt'),
  'refused Survival tilling changed terrain')
  assert.ok(heldAt(trusted, 1) &&
    events.slice(denied).filter(p => p.slot === trusted).every(p => p.item?.itemId === hoeId && damage(p.item) === 1),
  'refused Survival tilling spent durability')

  use(coarse)
  await wait(() => has(coarse, 'dirt') && heldAt(trusted, 2), 'trusted tool lost its authority between actions')
  use(coarse)
  await wait(() => farmland(coarse) && heldAt(trusted, 3), 'coarse second accepted action did not take exactly one wear')
  if (offhand) {
    actor.bot._client.write('block_dig', {
      status: 6, location: new Vec3(0, 0, 0), face: 0, sequence: ++actor.sequence
    })
    await wait(() => heldAt(45, 3) && !heldAt(trusted, 3), 'trusted hoe did not move to offhand')
    select(4)
    use(last, 1, 1)
    await sendFence()
    assert.ok(has(last, 'dirt') && heldAt(45, 3), 'nonempty main allowed offhand terrain or wear')
    select(trusted - 36)
    use(last, 0, 1)
    use(last, 1, 0)
    await sendFence()
    assert.ok(has(last, 'dirt') && heldAt(45, 3), 'wrong face or hand spent offhand hoe')
    use(last, 1, 1)
    await wait(() => farmland(last) && heldAt(45, 4), 'offhand did not till and wear exactly its own slot')
    use(last, 1, 1)
    await sendFence()
    assert.ok(heldAt(45, 4) && !heldAt(trusted, 4), 'repeat on farmland spent or moved the hoe')
    console.log(`PASS ${actor.version}: verified offhand tilling changes both views and debits exactly one point in slot 45.`)
  }
  console.log(`PASS ${actor.version}: trusted Survival hoe exact damage0→1→2→3 via real wire; refusals preserve terrain/item, generic Creative input denied; observer agrees.`)
}

try {
  for (const experimental of [false, true]) {
    const server = await launch(experimental ? 'opt-in' : 'default-off', experimental)
    await Promise.all(versions.map((_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), experimental)))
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
