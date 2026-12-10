// Exercise saved Nether and End across restarts without sharing state across dimension roots.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import nbt from 'prismarine-nbt'
import { gunzipSync } from 'node:zlib'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const cwd = await mkdtemp(join(tmpdir(), 'mc-local-dimension-storage-'))
const binary = process.env.MC_DIMENSION_STORAGE_BINARY || process.env.MC_STORAGE_BINARY
  ? resolve(process.env.MC_DIMENSION_STORAGE_BINARY || process.env.MC_STORAGE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const clients = new Set()
let running

function uuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

const cases = [
  { config: 'nether', id: 'minecraft:the_nether', ground: 'netherrack', folder: 'DIM-1', marker: 'oak_log', item: 'torch', sign: -1 },
  { config: 'end', id: 'minecraft:the_end', ground: 'end_stone', folder: 'DIM1', marker: 'stone', item: 'apple', sign: 1 }
]
const profiles = versions.map((version, i) => ({ version, username: `DimSave${i}`, i }))
const edits = new Vec3(2, 64, 2)
const rootFor = test => join(cwd, `morecore-world-${test.config}`)
const pose = (test, p) => [test.sign * (5.5 + p.i * 3), 64, -test.sign * 5.5]
const selected = p => 3 + p.i
const quantity = p => 7 + p.i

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

function launch (working = cwd) {
  const proc = spawn(binary, [], {
    cwd: working,
    stdio: ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
  running = server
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

async function start () {
  const server = launch()
  await until(() => server.port && server.ready, 'Dimension storage fixture did not bind',
    () => server.error ?? (server.done ? new Error('Fixture stopped during startup') : undefined))
  return server
}

async function stop (server, graceful = true) {
  if (!server.done && !server.error) {
    if (graceful) server.proc.stdin.end('stop\n')
    else server.proc.kill()
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const result = await server.closed
    if (graceful) assert.deepEqual(result, { code: 0, signal: null }, 'Server did not stop cleanly')
    if (running === server) running = undefined
  } finally {
    clearTimeout(timer)
  }
}

function botError (bot) {
  return bot.fixtureError ?? (bot.fixtureEnd ? new Error(`${bot.username}: ${bot.fixtureEnd}`) : undefined)
}

async function joinPlayer (server, test, f) {
  const bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version: f.version, username: f.username,
    auth: 'offline', logErrors: false, hideErrors: true, physicsEnabled: false
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    bot.fixtureEnd = reason ?? 'disconnected'
  })
  bot.on('error', error => { bot.fixtureError = error })
  bot.on('kicked', reason => { bot.fixtureError = new Error(`Kicked: ${JSON.stringify(reason)}`) })
  bot._client.once('login', p => {
    bot.fixtureDimension = p.worldState?.name ?? p.worldName
  })
  bot._client.on('position', packet => {
    bot.firstPosition ??= packet
    bot.lastPosition = packet
  })
  await until(() => bot.firstPosition && bot.entity &&
    bot.blockAt(bot.entity.position.floored().offset(0, -1, 0))?.name === test.ground,
  `${f.version}: no spawn chunks`, () => botError(bot))
  assert.equal(bot.fixtureDimension, test.id, `${f.version}: wrong dimension login`)
  return bot
}

async function config (dimension, working = cwd) {
  await writeFile(join(working, 'morecore.toml'),
    `[threading]\ntick-threads = 2\n[world]\ndimension = "${dimension}"\npersistent = true\n`)
}

async function setup (working = cwd) {
  await writeFile(join(working, 'eula.txt'), 'eula=true\n')
  await writeFile(join(working, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(working, 'ops.json'), JSON.stringify(profiles.map(p => ({
    name: p.username, uuid: uuid(p.username), level: 4, bypassesPlayerLimit: false
  }))))
}

async function snapshots (path) {
  const all = {}
  for (const entry of await readdir(path, { withFileTypes: true, recursive: true })) {
    if (!entry.isFile()) continue
    const absolute = join(entry.parentPath, entry.name)
    all[absolute.slice(path.length + 1)] = createHash('sha256').update(await readFile(absolute)).digest('hex')
  }
  return all
}

async function setItem (bot, slot, name, count) {
  const Item = prismarineItem(bot.registry)
  await bot.creative.setInventorySlot(slot, new Item(bot.registry.itemsByName[name].id, count))
}

async function editAndSave (test) {
  await config(test.config)
  const server = await start()
  const bots = await Promise.all(profiles.map(p => joinPlayer(server, test, p)))
  const builder = bots.at(-1)
  await until(() => builder.blockAt(edits)?.name === 'air' &&
    builder.blockAt(edits.offset(0, -1, 0))?.name === test.ground,
  'Could not reach edit at same coordinates in both dimensions', () => botError(builder))
  await setItem(builder, 36, test.marker, 1)
  builder.setQuickBarSlot(0)
  await builder.placeBlock(builder.blockAt(edits.offset(0, -1, 0)), new Vec3(0, 1, 0))
  await until(() => bots.every(bot => bot.blockAt(edits)?.name === test.marker),
    'Creative edit did not reach all clients', () => bots.map(botError).find(Boolean))
  for (const [i, p] of profiles.entries()) {
    const bot = bots[i]
    await setItem(bot, 36 + selected(p), test.item, quantity(p))
    bot.setQuickBarSlot(selected(p))
    await until(() => bot.quickBarSlot === selected(p), 'Fixture hotbar selection missing')
    bot.chat(`/tp ${pose(test, p).join(' ')}`)
    await until(() => pose(test, p).every((n, k) => [bot.lastPosition?.x, bot.lastPosition?.y, bot.lastPosition?.z][k] === n),
      'Fixture teleport not visible', () => botError(bot))
  }
  await stop(server)
}

async function verifyDisk (test) {
  const root = rootFor(test)
  const level = nbt.simplify(nbt.parseUncompressed(gunzipSync(await readFile(join(root, 'level.dat'))))).Data
  const dimensions = level.WorldGenSettings.dimensions
  assert.equal(dimensions[test.id]?.type, test.id, `${test.config}: level.dat does not describe the chosen dimension`)
  const marker = level.MoreCoreManaged
  const ownerId = (await readFile(join(root, '.morecore-owner-v1'), 'utf8')).trim()
  assert.deepEqual([marker.id, marker.dimension, marker.min_y, marker.height], [ownerId, test.id, 0, 256])
  const region = join(root, test.folder, 'region')
  assert.ok((await readdir(region)).includes('r.0.0.mca'), 'Edited terrain not in proper dimension region folder')
  assert.ok(!(await readdir(root)).includes('region'), 'Non-Overworld terrain leaked into root/region')
  for (const p of profiles) {
    const path = join(root, 'playerdata', uuid(p.username) + '.dat')
    const data = nbt.simplify(nbt.parseUncompressed(gunzipSync(await readFile(path))))
    assert.equal(data.Dimension, test.id, 'Persistent player NBT dimension')
    assert.deepEqual(data.Pos, pose(test, p))
    assert.equal(data.SelectedItemSlot, selected(p))
  }
}

async function verifyRestart (test) {
  await config(test.config)
  const server = await start()
  const bots = await Promise.all(profiles.map(p => joinPlayer(server, test, p)))
  for (const [i, p] of profiles.entries()) {
    const bot = bots[i]
    const first = bot.firstPosition
    assert.deepEqual([first.x, first.y, first.z], pose(test, p), `${p.version}: incorrect first spawn on restart`)
    const slot = 36 + selected(p)
    await until(() => bot.quickBarSlot === selected(p) && bot.inventory.slots[slot],
      `${p.version}: stored inventory or selected slot not sent`, () => botError(bot))
    assert.equal(bot.inventory.slots[slot].name, test.item)
    assert.equal(bot.inventory.slots[slot].count, quantity(p))
    await until(() => bot.blockAt(edits)?.name === test.marker,
      `${p.version}: edited block missing from chunk on restart`, () => botError(bot))
    console.log(`PASS ${p.version} ${test.id}: restarted in exact saved world, position, inventory, and restored edit.`)
  }
  await stop(server)
}

async function unowned (test) {
  const working = join(cwd, 'unowned-' + test.config)
  await mkdir(working)
  await setup(working)
  await config(test.config, working)
  const folder = join(working, `morecore-world-${test.config}`)
  const sentinel = Buffer.from('Keep this unrelated world intact.\n')
  await mkdir(folder)
  await writeFile(join(folder, 'sentinel'), sentinel)
  const server = launch(working)
  await until(() => server.done, `${test.config} accepted an unowned destination`, () => server.error)
  assert.notEqual((await server.closed).code, 0)
  assert.equal(server.port, undefined)
  assert.match(server.lines.join('\n'), /owner|owned|managed|nonempty|not empty/i)
  assert.deepEqual(await readdir(folder), ['sentinel'])
  assert.deepEqual(await readFile(join(folder, 'sentinel')), sentinel)
  running = undefined
}

try {
  await setup()
  const overworld = join(cwd, 'morecore-world')
  await config('overworld')
  await stop(await start())
  const original = await snapshots(overworld)
  assert.ok(Object.hasOwn(original, 'level.dat'), 'Existing Overworld fixture not initialized')

  const [nether, end] = cases
  await editAndSave(nether)
  await verifyDisk(nether)
  await verifyRestart(nether)
  const netherBeforeEnd = await snapshots(rootFor(nether))
  await editAndSave(end)
  await verifyDisk(end)
  await verifyRestart(end)
  assert.deepEqual(await snapshots(rootFor(nether)), netherBeforeEnd, 'Using End rewrote the Nether')
  const endBeforeNether = await snapshots(rootFor(end))
  await verifyRestart(nether)
  assert.deepEqual(await snapshots(rootFor(end)), endBeforeNether, 'Using Nether rewrote the End')
  assert.deepEqual(await snapshots(overworld), original, 'Non-Overworld runs modified the old Overworld')
  for (const test of cases) await unowned(test)
  console.log('PASS byte-for-byte world isolation, correct disk slots, and unowned destination rejection.')
} catch (error) {
  if (running) console.error(running.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (running && !running.done) await stop(running, false)
  await rm(cwd, { recursive: true, force: true })
}
