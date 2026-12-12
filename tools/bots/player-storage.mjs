// Exercise live playerdata on all supported client protocols in a private loopback world.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import { openClient, versions } from './local-client.mjs'

const cwd = await mkdtemp(join(tmpdir(), 'mc-local-player-storage-'))
const binary = process.env.MC_PLAYER_STORAGE_BINARY || process.env.MC_STORAGE_BINARY
  ? resolve(process.env.MC_PLAYER_STORAGE_BINARY || process.env.MC_STORAGE_BINARY)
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

const fixture = versions.map((version, i) => ({
  version, username: `SavePlayer${i}`, pos: [-40.5 - i * 32, 4, 17.5 + i * 32],
  newPos: [40.5 + i * 32, 4, -17.5 - i * 32], yaw: 40 + i * 30, pitch: -18 + i * 9
}))
const save = p => join(cwd, 'morecore-world', 'playerdata', uuid(p.username) + '.dat')
const state = (p, phase) => ({
  mode: phase === 1 ? 'adventure' : 'survival',
  position: phase === 1 ? p.pos : p.newPos,
  yaw: phase === 1 ? p.yaw : p.yaw + 15,
  pitch: phase === 1 ? p.pitch : p.pitch + 15,
  selected: phase === 1 ? 3 : 6,
  hotbar: phase === 1 ? 'oak_log' : 'oak_planks',
  hotbarCount: phase === 1 ? 5 : 6,
  main: phase === 1 ? 'cobblestone' : 'stone',
  mainCount: phase === 1 ? 7 : 12,
  offhand: phase === 1 ? 'torch' : 'apple',
  offhandCount: phase === 1 ? 11 : 13
})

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

async function start () {
  const proc = spawn(binary, [], {
    cwd,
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
  await until(() => server.port && server.ready, 'Playerdata fixture did not bind',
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

async function joinPlayer (server, f) {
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
  bot._client.on('position', packet => {
    bot.firstPosition ??= packet
    bot.lastPosition = packet
  })
  await until(() => bot.firstPosition && bot.entity &&
    bot.blockAt(bot.entity.position.floored().offset(0, -1, 0))?.name === 'grass_block',
  `${f.version}: no spawn chunks`, () => botError(bot))
  return bot
}

async function quit (bot) {
  bot.quit()
  await until(() => bot.fixtureEnd, `${bot.version}: client did not disconnect`)
}

async function setMode (server, bot, mode) {
  server.proc.stdin.write(`gamemode ${mode} ${bot.username}\n`)
  await until(() => bot.game.gameMode === mode, `${bot.version}: did not switch to ${mode}`, () => botError(bot))
}

async function prepare (server, bot, s) {
  await setMode(server, bot, 'creative')
  const Item = prismarineItem(bot.registry)
  const item = (name, count) => new Item(bot.registry.itemsByName[name].id, count)
  await bot.creative.setInventorySlot(36 + s.selected, item(s.hotbar, s.hotbarCount))
  await bot.creative.setInventorySlot(9, item(s.main, s.mainCount))
  // Mineflayer's creative API only accepts 0..44; use the standard wire slot for the off hand.
  bot._client.write('set_creative_slot', { slot: 45, item: Item.toNotch(item(s.offhand, s.offhandCount)) })
  bot.setQuickBarSlot(s.selected)
  const turn = bot.version === '1.16.5' ? { onGround: true } : {
    flags: { onGround: true, hasHorizontalCollision: false }
  }
  bot._client.write('look', { yaw: s.yaw, pitch: s.pitch, ...turn })
  bot.chat(`/tp ${s.position.join(' ')}`)
  await until(() => {
    const p = bot.lastPosition
    return p && p.x === s.position[0] && p.y === s.position[1] && p.z === s.position[2] &&
      p.yaw === s.yaw && p.pitch === s.pitch
  }, `${bot.version}: setup teleport did not acknowledge position and view`, () => botError(bot))
  await setMode(server, bot, s.mode)
}

async function verify (bot, s) {
  await until(() => bot.inventory.slots[45] && bot.quickBarSlot !== null,
    `${bot.version}: inventory or selected slot not sent`, () => botError(bot))
  const p = bot.firstPosition
  assert.deepEqual([p.x, p.y, p.z, p.yaw, p.pitch], [...s.position, s.yaw, s.pitch],
    `${bot.version}: restored first teleport pose`)
  assert.equal(bot.game.gameMode, s.mode, `${bot.version}: restored game mode`)
  assert.equal(bot.quickBarSlot, s.selected, `${bot.version}: selected hotbar slot`)
  const item = i => [bot.inventory.slots[i]?.name, bot.inventory.slots[i]?.count]
  assert.deepEqual(item(36 + s.selected), [s.hotbar, s.hotbarCount], `${bot.version}: selected item`)
  assert.deepEqual(item(9), [s.main, s.mainCount], `${bot.version}: ordinary inventory slot`)
  assert.deepEqual(item(45), [s.offhand, s.offhandCount], `${bot.version}: offhand slot`)
}

try {
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'morecore.toml'), '[threading]\ntick-threads = 2\n[world]\npersistent = true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(fixture.map(p => ({
    name: p.username, uuid: uuid(p.username), level: 4, bypassesPlayerLimit: false
  }))))

  const profileDir = dirname(save(fixture[0]))
  let server = await start()
  await assert.rejects(stat(profileDir), { code: 'ENOENT' }, 'Starting the world must not create playerdata until a save')
  for (const f of fixture) {
    const before = await joinPlayer(server, f)
    await prepare(server, before, state(f, 1))
    await quit(before)
    await until(async () => (await stat(save(f)).catch(() => undefined))?.size > 0,
      `${f.version}: no playerdata file after disconnect`)
    if (f === fixture[0] && process.platform !== 'win32') {
      assert.equal((await stat(profileDir)).mode & 0o077, 0, 'First save should create a private profile directory')
      assert.equal((await stat(save(f))).mode & 0o077, 0, 'First profile ought to be private')
    }
    const after = await joinPlayer(server, f)
    await verify(after, state(f, 1))
    console.log(`PASS ${f.version}: reconnect restored position, rotation, game mode, hotbar, inventory and off hand.`)
    // Leave the updated session connected: its final changes must be flushed by server shutdown.
    await prepare(server, after, state(f, 2))
  }
  await stop(server)
  server = await start()
  for (const f of fixture) {
    const bot = await joinPlayer(server, f)
    await verify(bot, state(f, 2))
    console.log(`PASS ${f.version}: restart restored the last online player's changes, including selected hotbar.`)
    if (f === fixture[1]) {
      // The persisted record is phase 2. A second connection must receive the newer live phase 1
      // state, not the old on-disk snapshot, even though the original client never logged out.
      await prepare(server, bot, state(f, 1))
      const replacement = await joinPlayer(server, f)
      await until(() => bot.fixtureEnd, 'Duplicate login did not disconnect the original client')
      assert.match(bot.fixtureError?.message ?? '', /duplicate_login|another location/i,
        'Original client did not receive the duplicate-login kick')
      await verify(replacement, state(f, 1))
      console.log(`PASS ${f.version}: duplicate-login takeover restored the just-replaced live player's newest state.`)
    }
  }
  await stop(server)

  const f = fixture.at(-1)
  const original = await readFile(save(f))
  assert.ok(original.length > 16)
  const broken = original.subarray(0, 8)
  await writeFile(save(f), broken)
  server = await start()
  const rejected = openClient(server.port, f.version, f.username)
  try {
    await until(() => rejected.ended, 'Corrupt playerdata login was not rejected', () => server.error ??
      (server.done ? new Error('Corrupt player file stopped the server') : undefined))
    assert.ok(!rejected.joined && rejected.chunks === 0, 'Corrupt playerdata fell back to a fresh character')
    assert.match(rejected.error ?? '', /player|save|data|corrupt|storage/i, 'Missing playerdata rejection reason')
    const unaffected = await joinPlayer(server, fixture[0])
    await verify(unaffected, state(fixture[0], 2))
  } finally {
    if (!rejected.ended) rejected.client.end('playerdata test finished')
  }
  await stop(server)
  assert.deepEqual(await readFile(save(f)), broken, 'Corrupt playerdata was overwritten')
  console.log('PASS protection: corrupt playerdata was left unchanged, login denied, other players unaffected.')
} catch (error) {
  if (running) console.error(running.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) bot.quit()
  if (running && !running.done) await stop(running, false)
  await rm(cwd, { recursive: true, force: true })
}
