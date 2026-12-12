// Regenerate a fresh managed save and check persisted in-session world travel on loopback.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, unlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import nbt from 'prismarine-nbt'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { gunzipSync } from 'node:zlib'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-multiworld-storage-'))
const binary = process.env.MC_MULTIWORLD_STORAGE_BINARY
  ? resolve(process.env.MC_MULTIWORLD_STORAGE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const profiles = versions.map((version, i) => ({ version, name: `MultiSave${i}`, i }))
const worlds = {
  overworld: { id: 'minecraft:overworld', ground: 'grass_block', y: 4, name: 'overworld', file: 'morecore-world/region/r.0.0.mca', block: 'glass' },
  nether: { id: 'minecraft:the_nether', ground: 'netherrack', y: 64, name: 'nether', file: 'morecore-world-nether/DIM-1/region/r.0.0.mca', block: 'glowstone' },
  end: { id: 'minecraft:the_end', ground: 'end_stone', y: 64, name: 'end', file: 'morecore-world-end/DIM1/region/r.0.0.mca', block: 'stone' }
}
const clients = new Set()
const negativeNether = process.env.MC_MULTIWORLD_STORAGE_NEGATIVE_NETHER === '1'
const signedMarkers = [
  { pos: new Vec3(-2, worlds.nether.y, -2), name: 'obsidian', file: 'r.-1.-1.mca', slot: 1023 },
  { pos: new Vec3(-514, worlds.nether.y, -514), name: 'gold_block', file: 'r.-2.-2.mca', slot: 1023 }
]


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
    await sleep(25)
  }
}

function launch (cwd = root) {
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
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

function problem (server, states = []) {
  return states.map(s => s.error).find(Boolean) ??
    server.error ?? (server.done ? new Error('Multiworld fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, respawns: [], dimensions: [], loads: 0, connections: 0 }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${name} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked ${name}: ${JSON.stringify(reason)}`) })
  bot._client.on('registry_data', p => {
    if (p.id === 'minecraft:dimension_type') state.dimensions = p.entries
  })
  bot._client.on('login', p => {
    state.connections++
    state.login = p
    const d = p.worldState || p
    state.loginWorld = d.name ?? d.worldName
  })
  bot._client.on('position', p => {
    state.positions = (state.positions ?? 0) + 1
    state.position = [p.x, p.y, p.z]
    state.firstPosition ??= state.position
  })
  bot._client.on('respawn', p => {
    const d = p.worldState || p
    state.respawns.push({
      key: d.name ?? d.worldName,
      type: version === '1.16.5' ? nbt.simplify(d.dimension).effects : state.dimensions[d.dimension]?.key,
      keep: p.copyMetadata
    })
  })
  bot._client.on('map_chunk', p => {
    if (p.x === 0 && p.z === 0) state.loads++
  })
  return state
}

function groundIs (state, world) {
  return state.bot.blockAt(new Vec3(0, world.y - 1, 0))?.name === world.ground
}

function command (server, text) {
  server.proc.stdin.write(text + '\n')
}

async function transfer (server, state, world, issue) {
  const old = state.respawns.length
  const loads = state.loads
  const positions = state.positions ?? 0
  issue()
  await until(() => state.respawns.length > old && state.loads > loads && state.positions > positions && groundIs(state, world),
    `${state.name}: no respawn and terrain in ${world.id}; got ${JSON.stringify(state.respawns)}`,
    () => problem(server, [state]))
  assert.equal(state.respawns.length, old + 1, 'Expected exactly one Respawn packet')
  assert.deepEqual(state.respawns.at(-1), { key: world.id, type: world.id, keep: state.version === '1.16.5' ? true : 3 })
  assert.equal(state.connections, 1, 'Transfer must not reconnect or send a second login')
  // The client confirms SyncPlayerPosition; let the tick consume its acknowledgement.
  await sleep(150)
}

async function inject (state, slot, name, count) {
  const Item = prismarineItem(state.bot.registry)
  await state.bot.creative.setInventorySlot(slot, new Item(state.bot.registry.itemsByName[name].id, count))
}

const grouped = join(root, 'morecore-multiworld')
const standalone = join(root, 'morecore-world')
const destinations = [worlds.nether, worlds.end, worlds.overworld]
const marker = w => new Vec3(2, w.y, 0)
const pose = (w, i) => [5.5 + i * 2, w.y, 5.5 + i]
const item = i => ['apple', 'potato', 'torch'][i]
const count = i => 7 + i

async function snapshots (path) {
  const values = {}
  for (const entry of await readdir(path, { withFileTypes: true, recursive: true })) {
    if (!entry.isFile()) continue
    const absolute = join(entry.parentPath, entry.name)
    values[absolute.slice(path.length + 1)] = createHash('sha256').update(await readFile(absolute)).digest('hex')
  }
  return values
}

async function start (multiworld) {
  await writeFile(join(root, 'morecore.toml'),
    `[threading]\ntick-threads = 2\n[world]\ndimension = "overworld"\nmultiworld = ${multiworld}\npersistent = true\n`)
  const server = launch()
  try {
    await until(() => server.port && server.ready, 'Multiworld storage fixture did not bind',
      () => problem(server))
  } catch (error) {
    console.error(server.lines.slice(-18).join('\n'))
    if (!server.done) await stop(server, false)
    throw error
  }
  return server
}

async function waitForWorld (server, state, world) {
  await until(() => state.login && state.positions && state.loads && groundIs(state, world),
    `${state.name}: missing login or saved terrain in ${world.id} (${state.loginWorld})`,
    () => problem(server, [state]))
}

async function goToSignedMarker (server, state, p) {
  const x = p.x + 0.5
  const y = p.y
  const z = p.z + 2.5
  const old = state.positions
  state.bot.chat(`/tp ${x} ${y} ${z}`)
  await until(() => state.positions > old && state.position?.[0] === x &&
    state.position?.[1] === y && state.position?.[2] === z &&
    state.bot.blockAt(p.offset(0, -1, 0))?.name === 'netherrack',
  `Missing signed Nether terrain at ${p}`, () => problem(server, [state]))
  await sleep(150)
}

async function checkSignedNether (server, state, edit) {
  for (const { pos, name } of signedMarkers) {
    await goToSignedMarker(server, state, pos)
    if (edit) {
      assert.equal(state.bot.blockAt(pos)?.name, 'air')
      await inject(state, 36, name, 1)
      state.bot.setQuickBarSlot(0)
      state.bot._client.write('block_place', {
        hand: 0, location: pos.offset(0, -1, 0), direction: 1,
        cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false, sequence: 10
      })
    }
    await until(() => state.bot.blockAt(pos)?.name === name,
      `Missing ${name} at signed Nether coordinate ${pos}`, () => problem(server, [state]))
  }
}

async function signedRegionDigests () {
  const result = []
  for (const { file, slot } of signedMarkers) {
    const dir = join(grouped, 'morecore-world-nether', 'DIM-1', 'region')
    const bytes = await readFile(join(dir, file))
    const record = bytes.readUInt32BE(slot * 4)
    assert.ok((record >>> 8) >= 2 && (record & 255) > 0, `Invalid Anvil location for ${file} slot ${slot}`)
    assert.ok((record >>> 8) * 4096 + (record & 255) * 4096 <= bytes.length,
      `Anvil location outside ${file}`)
    await assert.rejects(readFile(join(grouped, 'morecore-world', 'region', file)), { code: 'ENOENT' })
    await assert.rejects(readFile(join(grouped, 'morecore-world-end', 'DIM1', 'region', file)), { code: 'ENOENT' })
    result.push(createHash('sha256').update(bytes).digest('hex'))
  }
  return result
}

async function rejectUnownedGroup () {
  const working = join(root, 'unowned-fixture')
  const target = join(working, 'morecore-multiworld')
  await mkdir(target, { recursive: true })
  await writeFile(join(target, 'sentinel.txt'), 'Do not adopt this unowned group.\n')
  await writeFile(join(working, 'eula.txt'), 'eula=true\n')
  await writeFile(join(working, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\n')
  await writeFile(join(working, 'morecore.toml'),
    '[world]\ndimension = "overworld"\nmultiworld = true\npersistent = true\n')
  const expected = await snapshots(target)
  const server = launch(working)
  try {
    await until(() => server.done, 'Server did not reject the unowned group', () => server.error)
    assert.notEqual((await server.closed).code, 0)
    assert.equal(server.port, undefined)
    assert.deepEqual(await snapshots(target), expected)
    assert.deepEqual(await readdir(target), ['sentinel.txt'])
  } finally {
    if (!server.done) await stop(server, false)
  }
}

const lockPaths = ['morecore-world', 'morecore-world-nether', 'morecore-world-end']
  .map(dir => join(grouped, dir, '.morecore-session.lock'))

async function rejectSameWorld () {
  const contender = launch()
  try {
    await until(() => contender.done, 'Conflicting grouped world owner did not exit', () => contender.error)
    const result = await contender.closed
    assert.ok(result.code > 0 && result.signal === null, 'Expected a controlled refusal')
    assert.equal(contender.port, undefined, 'Contender listened with a conflicting save')
    assert.equal(contender.ready, false)
    assert.ok(contender.lines.some(line => /MoreCore world is locked/.test(line)),
      `Unexpected error: ${contender.lines.join('\n')}`)
  } finally {
    if (!contender.done) await stop(contender, false)
  }
}

async function checkLiveOwnership (owner) {
  const original = await Promise.all(lockPaths.map(path => readFile(path, 'utf8')))
  for (const token of original) assert.ok(token.startsWith(`${owner.proc.pid} `))
  await rejectSameWorld()
  assert.deepEqual(await Promise.all(lockPaths.map(path => readFile(path, 'utf8'))), original)
  assert.equal(owner.done, false)
  console.log('PASS grouped lock: a second process cannot bind, alter the live owner locks or stop the owner.')
}

async function checkPartialAcquire () {
  for (const path of lockPaths) await assert.rejects(readFile(path), { code: 'ENOENT' })
  // This is a deliberately inserted lock only in the private fixture, after the owner exited.
  // End is opened last, so startup must release its earlier Overworld and Nether reservations.
  const endLock = lockPaths.at(-1)
  await writeFile(endLock, 'pre-existing fixture lock\n', { flag: 'wx' })
  const original = await snapshots(grouped)
  try {
    await rejectSameWorld()
    assert.deepEqual(await snapshots(grouped), original,
      'A refused startup changed the save or leaked one of its earlier locks')
    for (const path of lockPaths.slice(0, -1)) await assert.rejects(readFile(path), { code: 'ENOENT' })
  } finally {
    await unlink(endLock)
  }
  console.log('PASS grouped lock: refusal at the End released the earlier locks and left every save file and pre-existing lock unchanged.')
}

let server
try {
  await writeFile(join(root, 'eula.txt'), 'eula=true\n')
  await writeFile(join(root, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(root, 'ops.json'), JSON.stringify(profiles.map(p => ({
    name: p.name, uuid: uuid(p.name), level: 3, bypassesPlayerLimit: false
  }))))

  // A real standalone save exists before the grouped world; it must not be used by it.
  server = await start(false)
  await stop(server, true)
  const standaloneBaseline = await snapshots(standalone)
  assert.ok(standaloneBaseline['level.dat'])
  assert.ok(standaloneBaseline['.morecore-owner-v1'])

  server = await start(true)
  let states = profiles.map(p => enter(server, p))
  await Promise.all(states.map(s => waitForWorld(server, s, worlds.overworld)))
  for (const [i, state] of states.entries()) {
    assert.equal(state.loginWorld, worlds.overworld.id)
    const world = destinations[i]
    if (world !== worlds.overworld) {
      await transfer(server, state, world, () => command(server, `morecore dimension ${world.name} ${state.name}`))
    }
    const p = marker(world)
    assert.equal(state.bot.blockAt(p)?.name, 'air')
    await inject(state, 36, world.block, 1)
    state.bot.setQuickBarSlot(0)
    // Send a real top-face interaction without depending on Mineflayer's look/physics
    // animation, which may pause while a dimension is loading.
    state.bot._client.write('block_place', {
      hand: 0, location: p.offset(0, -1, 0), direction: 1,
      cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false, sequence: 1
    })
    await until(() => state.bot.blockAt(p)?.name === world.block, `${state.name}: could not place world marker in ${world.id}`,
      () => problem(server, states))
    if (negativeNether && world === worlds.nether) await checkSignedNether(server, state, true)
    await inject(state, 37, item(i), count(i))
    state.bot.setQuickBarSlot(1)
    // Use this same client connection to order the slot update before the position update.
    state.bot.chat(`/tp ${pose(world, i).join(' ')}`)
    await until(() => pose(world, i).every((n, k) => state.position?.[k] === n),
      `${state.name}: did not receive target position before shutdown`, () => problem(server, states))
  }
  if (process.env.MC_MULTIWORLD_STORAGE_LOCKS === '1') await checkLiveOwnership(server)
  await stop(server, true)
  if (process.env.MC_MULTIWORLD_STORAGE_LOCKS === '1') await checkPartialAcquire()

  for (const [i, p] of profiles.entries()) {
    const world = destinations[i]
    const path = join(grouped, 'morecore-world', 'playerdata', uuid(p.name) + '.dat')
    const data = nbt.simplify(nbt.parseUncompressed(gunzipSync(await readFile(path))))
    assert.equal(data.Dimension, world.id)
    assert.deepEqual(data.Pos, pose(world, i))
    assert.equal(data.SelectedItemSlot, 1)
    const region = await readFile(join(grouped, world.file))
    assert.ok(region.readUInt32BE(0) > 0, 'Expected a persisted chunk at 0,0')
  }

  const signedBefore = negativeNether ? await signedRegionDigests() : []

  server = await start(true)
  states = profiles.map(p => enter(server, p))
  await Promise.all(states.map((state, i) => waitForWorld(server, state, destinations[i])))
  for (const [i, state] of states.entries()) {
    const world = destinations[i]
    assert.equal(state.loginWorld, world.id, 'Login must directly name the saved dimension')
    assert.deepEqual(state.firstPosition, pose(world, i))
    assert.deepEqual(state.respawns, [], 'No temporary join in configured default before loading saved data')
    assert.equal(state.bot.quickBarSlot, 1)
    assert.equal(state.bot.heldItem?.name, item(i))
    assert.equal(state.bot.heldItem?.count, count(i))
    assert.equal(state.bot.blockAt(marker(world))?.name, world.block)
    console.log(`PASS ${state.version}: direct login to ${world.id} after restart, restored block/pose/selected inventory.`)
  }
  // Inspect the other realm in the same live session after reopening; x/z is identical.
  if (negativeNether) await checkSignedNether(server, states[0], false)
  const visitor = states[0]
  await transfer(server, visitor, worlds.end, () => visitor.bot.chat('/morecore dimension end'))
  assert.equal(visitor.bot.blockAt(marker(worlds.end))?.name, worlds.end.block, 'Nether edit leaked into End')
  assert.equal(visitor.bot.heldItem?.name, item(0))
  assert.equal(visitor.bot.heldItem?.count, count(0))
  assert.deepEqual(states[1].respawns, [], 'Already present End client should not be moved')
  await stop(server, true)
  if (negativeNether) {
    assert.deepEqual(await signedRegionDigests(), signedBefore, 'Read-only reboot changed signed Nether regions')
    console.log('PASS signed Nether regions: two exact negative Anvil slots, original states after restart, unchanged region bytes and no leakage to other dimensions.')
  }
  assert.deepEqual(await snapshots(standalone), standaloneBaseline, 'Grouped run modified standalone world bytes')
  console.log('PASS isolated terrain roots, shared player profiles and byte-identical standalone save.')
  await rejectUnownedGroup()
  console.log('PASS unowned grouped directory rejected without touching its contents.')
} catch (error) {
  if (server) console.error(server.lines.slice(-20).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (server && !server.done) await stop(server, false)
  await rm(root, { recursive: true, force: true })
}
