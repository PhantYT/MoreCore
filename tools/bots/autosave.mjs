// Confirm that a managed world has durable checkpoints while players are still connected.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, stat, unlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import nbt from 'prismarine-nbt'
import { versions } from './local-client.mjs'

const cwd = await mkdtemp(join(tmpdir(), 'mc-local-autosave-'))
const binary = process.env.MC_AUTOSAVE_BINARY || process.env.MC_STORAGE_BINARY
  ? resolve(process.env.MC_AUTOSAVE_BINARY || process.env.MC_STORAGE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const world = join(cwd, 'morecore-world')
const level = join(world, 'level.dat')
const lock = join(world, '.morecore-session.lock')
const clients = new Set()
const day = 88_000
let running

function offlineUuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

const fixtures = versions.map((version, index) => {
  const name = `ChunkAuto${index}`
  const uuid = offlineUuid(name)
  return {
    version, name, uuid, filename: join(world, 'playerdata', uuid + '.dat'),
    position: [-35.5 - index * 64, 4, 17.5 + index * 64],
    selected: 2 + index, count: 6 + index, offhandCount: 9 + index
  }
})

async function until (ready, message, fail = () => undefined, timeout = 20_000) {
  const end = performance.now() + timeout
  while (performance.now() <= end) {
    const error = fail()
    if (error) throw error
    if (await ready()) return
    await sleep(30)
  }
  throw new Error(message)
}

function startChild () {
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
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
  const server = startChild()
  await until(() => server.port && server.ready, 'Autosave fixture did not bind', () => serverError(server))
  return server
}

function serverError (server) {
  return server.error ?? (server.done ? new Error('Autosave fixture stopped unexpectedly') : undefined)
}

async function closeChild (server, crash = false) {
  if (!server.done && !server.error) {
    if (crash) assert.equal(server.proc.kill('SIGKILL'), true, 'Could not stop the spawned test process')
    else server.proc.stdin.end('stop\n')
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const status = await server.closed
    if (running === server) running = undefined
    return status
  } finally {
    clearTimeout(timer)
  }
}

function botError (bot) {
  return bot.fixtureError ?? (bot.fixtureEnd ? new Error(`${bot.username}: ${bot.fixtureEnd}`) : undefined)
}

async function joinPlayer (server, f) {
  const bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version: f.version, username: f.name,
    auth: 'offline', logErrors: false, hideErrors: true, physicsEnabled: false
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    bot.fixtureEnd = reason ?? 'disconnected'
  })
  bot.on('error', error => { bot.fixtureError = error })
  bot.on('kicked', reason => { bot.fixtureError = new Error(`Kicked: ${JSON.stringify(reason)}`) })
  bot._client.on('position', packet => {
    bot.firstPosition ??= packet
    bot.lastPosition = packet
  })
  await until(() => bot.firstPosition && bot.entity &&
    bot.blockAt(bot.entity.position.floored().offset(0, -1, 0))?.name === 'grass_block',
  `${f.version}: no spawn chunks`, () => botError(bot) ?? serverError(server))
  return bot
}

async function readNbt (file) {
  const data = await readFile(file).catch(error => {
    if (error.code === 'ENOENT') return undefined
    throw error
  })
  if (!data) return undefined
  return nbt.simplify((await nbt.parse(data, 'big')).parsed)
}

async function dayTime () {
  const value = (await readNbt(level))?.Data?.DayTime
  if (value == null) return undefined
  if (Array.isArray(value)) return Number(BigInt.asIntN(64, (BigInt(value[0]) << 32n) | BigInt(value[1])))
  return Number(value)
}

function atPosition (p, f) {
  return p && p.x === f.position[0] && p.y === f.position[1] && p.z === f.position[2]
}

async function editOnlinePlayer (server, bot, f) {
  assert.equal(bot.game.gameMode, 'creative')
  const Item = prismarineItem(bot.registry)
  const item = (name, count) => new Item(bot.registry.itemsByName[name].id, count)
  await bot.creative.setInventorySlot(36 + f.selected, item('oak_log', f.count))
  bot.setQuickBarSlot(f.selected)
  // Mineflayer only exposes creative slots 0..44; slot 45 is the real off-hand packet slot.
  bot._client.write('set_creative_slot', { slot: 45, item: Item.toNotch(item('torch', f.offhandCount)) })
  bot.chat(`/tp ${f.position.join(' ')}`)
  await until(() => atPosition(bot.lastPosition, f), `${f.version}: teleport did not reach edited location`,
    () => botError(bot) ?? serverError(server))
}

async function matchesCheckpoint (f) {
  const p = await readNbt(f.filename)
  const hotbar = p?.Inventory?.find(entry => entry.Slot === f.selected)
  const offhand = p?.equipment?.offhand
  return p?.Pos?.every((value, i) => value === f.position[i]) && p.SelectedItemSlot === f.selected &&
    hotbar?.id === 'minecraft:oak_log' && hotbar.count === f.count &&
    offhand?.id === 'minecraft:torch' && offhand.count === f.offhandCount
}

function sameFileVersion (a, b) {
  return a.ino === b.ino && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs
}

try {
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n[world]\npersistent = true\nautosave-interval-seconds = 1\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(fixtures.map(f => ({
    name: f.name, uuid: f.uuid, level: 4, bypassesPlayerLimit: false
  }))))

  let server = await start()
  const originalClients = []
  for (const f of fixtures) {
    const bot = await joinPlayer(server, f)
    originalClients.push(bot)
    await editOnlinePlayer(server, bot, f)
  }
  server.proc.stdin.write(`time set ${day}\n`)
  await until(async () =>
    (await Promise.all(fixtures.map(matchesCheckpoint))).every(Boolean) &&
    (await dayTime()) >= day,
  'Expected world and player NBT did not appear before disconnect/shutdown',
  () => serverError(server) ?? originalClients.map(botError).find(Boolean))

  const playerStats = await Promise.all(fixtures.map(f => stat(f.filename, { bigint: true })))
  const savedDay = await dayTime()
  // Let at least two further checkpoints happen while everybody stays connected but unchanged.
  await until(async () => (await dayTime()) >= savedDay + 42,
    'World time did not advance through later checkpoints',
    () => serverError(server) ?? originalClients.map(botError).find(Boolean))
  const laterStats = await Promise.all(fixtures.map(f => stat(f.filename, { bigint: true })))
  for (const [i, f] of fixtures.entries()) {
    assert.ok(sameFileVersion(playerStats[i], laterStats[i]), `${f.version}: AFK file was needlessly replaced`)
  }
  assert.ok(originalClients.every(bot => !bot.fixtureEnd), 'Client disconnected before crash')
  console.log('PASS online checkpoints: world time and three player records appeared without disconnect; unchanged players were not rewritten.')

  const recoveredDay = await dayTime()
  assert.deepEqual(await closeChild(server, true), { code: null, signal: 'SIGKILL' })
  // The process has exited via its own ChildProcess close event above; never touch a live lock.
  const staleLock = await stat(lock)
  assert.ok(staleLock.isFile())
  await unlink(lock)

  server = await start()
  for (const f of fixtures) {
    const bot = await joinPlayer(server, f)
    assert.ok(atPosition(bot.firstPosition, f), `${f.version}: restored first position after kill`)
    assert.equal(bot.quickBarSlot, f.selected, `${f.version}: restored hotbar selection after kill`)
    assert.equal(bot.inventory.slots[36 + f.selected]?.name, 'oak_log')
    assert.equal(bot.inventory.slots[36 + f.selected]?.count, f.count)
    assert.equal(bot.inventory.slots[45]?.name, 'torch')
    assert.equal(bot.inventory.slots[45]?.count, f.offhandCount)
    assert.ok(bot.time.time >= recoveredDay && bot.time.time < recoveredDay + 1_000,
      `${f.version}: expected restored world time >= ${recoveredDay}, got ${bot.time.time}`)
    console.log(`PASS ${f.version}: restored autosaved world time, pose and slots after SIGKILL.`)
  }
  assert.deepEqual(await closeChild(server), { code: 0, signal: null })
  await assert.rejects(stat(lock), { code: 'ENOENT' })
} catch (error) {
  if (running) console.error(running.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) bot.quit()
  if (running && !running.done) await closeChild(running, true)
  await rm(cwd, { recursive: true, force: true })
}
