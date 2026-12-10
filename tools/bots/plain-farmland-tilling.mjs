// Exercise opt-in hoe tilling in Creative with real loopback clients.
// Run: MC_PLAIN_FARMLAND_TILLING_BINARY=/path/to/morecore node tools/bots/plain-farmland-tilling.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-farmland-tilling-'))
const binary = process.env.MC_PLAIN_FARMLAND_TILLING_BINARY
  ? resolve(process.env.MC_PLAIN_FARMLAND_TILLING_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `TillActor${index}`, level: 3 },
  { version, index, name: `TillViewer${index}`, level: 3 }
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
  await writeFile(join(cwd, 'morecore.toml'), '[world]\n' +
    (experimental ? 'experimental-farmland-tilling = true\n' : ''))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Farmland tilling fixture unexpectedly stopped') : undefined)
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
    const marker = `mctill_${state.name}_${++state.fence}`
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
  const path = actor.legacy ? 'grass_path' : 'dirt_path'
  const dirt = corner
  const grass = corner.offset(1, 0, 0)
  const pathAt = corner.offset(2, 0, 0)
  const coarse = corner.offset(3, 0, 0)
  const covered = corner.offset(0, 0, 1)
  const stone = corner.offset(1, 0, 1)
  const underside = corner.offset(2, 1, 1)
  const side = corner.offset(3, 0, 1)
  const cap = covered.offset(0, 1, 0)
  const temporary = underside.offset(0, -1, 0)
  const Item = prismarineItem(actor.bot.registry)
  const participants = [actor, viewer]
  const has = (pos, name) => participants.every(state => state.bot.blockAt(pos)?.name === name)
  const farmland = pos => has(pos, 'farmland') && participants.every(state =>
    Number(state.bot.blockAt(pos)?.getProperties()?.moisture) === 0)
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const provision = (itemName, slot) => {
    const item = new Item(actor.bot.registry.itemsByName[itemName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    select(slot)
  }
  const use = (support, direction = 1) => actor.bot._client.write('block_place', {
    hand: 0, location: support, direction, cursorX: 0.5,
    cursorY: direction === 1 ? 1 : direction === 0 ? 0 : 0.5,
    cursorZ: direction === 2 ? 0 : 0.5,
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const dig = location => actor.bot._client.write('block_dig', {
    status: 0, location, face: 1, sequence: ++actor.sequence
  })

  for (const [pos, name] of [[dirt, 'dirt'], [grass, 'grass_block'], [pathAt, path],
    [coarse, 'coarse_dirt'], [covered, 'dirt'], [stone, 'stone'],
    [temporary, 'stone'], [underside, 'dirt'], [side, 'grass_block'], [cap, 'stone']]) {
    provision(name, 0)
    use(pos.offset(0, -1, 0))
    await wait(() => has(pos, name), `did not place ${name} at ${pos}`)
  }
  dig(temporary)
  await wait(() => has(temporary, 'air') && has(underside, 'dirt'), 'did not expose underside of dirt')

  const toolSlot = 40
  const updateAfterUse = []
  actor.bot._client.on('set_slot', p => {
    if (p.windowId === 0 && p.slot === toolSlot) updateAfterUse.push(p.item)
  })
  actor.bot._client.on('window_items', p => {
    if (p.windowId === 0 && p.items.length > toolSlot) updateAfterUse.push(p.items[toolSlot])
  })
  provision('wooden_hoe', toolSlot - 36)
  await sendFence()
  updateAfterUse.length = 0

  if (!enabled) {
    for (const pos of [dirt, grass, pathAt, coarse, side]) use(pos)
    await sendFence()
    assert.ok(has(dirt, 'dirt') && has(grass, 'grass_block') && has(pathAt, path) &&
      has(coarse, 'coarse_dirt') && has(side, 'grass_block'), 'default-off tilling changed the terrain')
    console.log(`PASS ${actor.version}: actual hoe stays inert by default.`)
    return
  }

  for (const pos of [dirt, grass, pathAt]) {
    use(pos)
    await wait(() => farmland(pos), `top-face hoe did not make dry farmland at ${pos}`)
  }
  use(coarse)
  await wait(() => has(coarse, 'dirt'), 'coarse dirt must become ordinary dirt first')
  use(coarse)
  await wait(() => farmland(coarse), 'second coarse-dirt action did not make dry farmland')
  use(side, 2)
  await wait(() => farmland(side), 'side-face hoe did not make dry farmland')

  use(covered)
  use(stone)
  use(underside, 0)
  await sendFence()
  assert.ok(has(covered, 'dirt') && has(cap, 'stone') && has(stone, 'stone') && has(underside, 'dirt'),
    'hoe incorrectly changed covered dirt, stone or a down-face target')
  const hoeId = actor.bot.registry.itemsByName.wooden_hoe.id
  for (const item of updateAfterUse) {
    assert.equal(item?.itemId, hoeId, 'Creative interaction removed or replaced the hoe')
    assert.equal(item.itemCount, 1, 'Creative interaction consumed the hoe')
    const damage = actor.legacy
      ? item.nbtData?.value?.Damage?.value ?? 0
      : item.components?.find(component => component.type === 'damage')?.data ?? 0
    assert.equal(damage, 0, 'Creative tilling produced a damage update')
  }

  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival for provenance refusal')
  await sendFence()
  use(underside)
  await sendFence()
  assert.ok(has(underside, 'dirt'), 'untrusted Creative-origin hoe unexpectedly tilled in Survival')
  console.log(`PASS ${actor.version}: top dirt/grass/path and side grass till dry; coarse→dirt→farmland; cover/down/stone and untrusted Survival refuse; Creative reuses tool with no damage update; observer agrees.`)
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
