// Exercise opt-in persistent vitals with real protocol clients on private loopback fixtures.
// Run: MC_VITALS_STORAGE_BINARY=/path/to/morecore node tools/bots/vitals-storage.mjs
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
import nbt from 'prismarine-nbt'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-vitals-storage-'))
const binary = process.env.MC_VITALS_STORAGE_BINARY
  ? resolve(process.env.MC_VITALS_STORAGE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `KeepVitals${index}`, level: 4 }))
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

async function configure (persistentVitals = true) {
  await writeFile(join(root, 'eula.txt'), 'eula=true\n')
  await writeFile(join(root, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=survival', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(root, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  await writeFile(join(root, 'morecore.toml'),
    '[world]\npersistent = true\nautosave-interval-seconds = 3600\n' +
    'experimental-vitals = true\n' +
    (persistentVitals ? 'experimental-persistent-vitals = true\n' : ''))
}

async function launch (label) {
  const cwd = root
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

async function stop (server, signal = null) {
  if (!server.done && !server.error) {
    if (!signal) server.proc.stdin.end('stop\n')
    else assert.equal(server.proc.kill(signal), true, 'could not signal owned fixture process')
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const result = await server.closed
    return result
  } finally {
    clearTimeout(timer)
  }
}

function problem (server, state) {
  return state?.error ?? server.error ?? (server.done ? new Error('Vitals fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, health: [], position: null }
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
  bot._client.on('position', p => { state.position = [p.x, p.y, p.z] })
  bot._client.on('update_health', p => state.health.push([p.health, p.food, p.foodSaturation]))
  return state
}

const equalVitals = (v, expected) => v?.length === 3 && expected.every((value, i) => value === v[i])
const world = join(root, 'morecore-world')
const lock = join(world, '.morecore-session.lock')

async function expectVitals (server, state, since, expected, message) {
  await until(() => state.health.slice(since).some(p => equalVitals(p, expected)),
    state.version + ': ' + message, () => problem(server, state))
  assert.deepEqual(state.health.slice(since), [expected], state.version + ': ' + message)
}

async function command (server, state, text, expected) {
  const before = state.health.length
  state.bot.chat('/morecore test-vitals ' + text)
  await expectVitals(server, state, before, expected, text)
}

async function diskVitals ({ name }) {
  const data = await readFile(join(world, 'playerdata', uuid(name) + '.dat'))
  const fields = nbt.simplify((await nbt.parse(data, 'big')).parsed)
  return [fields.Health, fields.foodLevel, fields.foodSaturationLevel, fields.foodExhaustionLevel]
}

try {
  await configure()
  const first = await launch('first boot')
  await Promise.all(profiles.map(async profile => {
    const state = enter(first, profile)
    await expectVitals(first, state, 0, [20, 20, 5], 'initial default vitals')
    await command(first, state, 'damage 7', [13, 20, 5])
    await command(first, state, 'exhaust 20', [13, 20, 0])
    await command(first, state, 'exhaust 6', [13, 19, 0])
  }))
  first.proc.stdin.write('save-all\n')
  await until(() => first.lines.some(line => /Save checkpoint completed: level, player and chunk writes acknowledged/i.test(line)),
    'save-all never confirmed completion', () => problem(first))
  for (const profile of profiles) {
    assert.deepEqual(await diskVitals(profile), [13, 19, 0, 2],
      'completed save-all did not encode exact vanilla vitals for ' + profile.version)
  }
  assert.deepEqual(await stop(first, 'SIGKILL'), { code: null, signal: 'SIGKILL' })
  // Remove only this disposable fixture's stale lock and only after the spawned
  // child has exited. Live server session locks must never be touched.
  assert.ok((await stat(lock)).isFile())
  await unlink(lock)

  const second = await launch('restart')
  await Promise.all(profiles.map(async profile => {
    const state = enter(second, profile)
    await expectVitals(second, state, 0, [13, 19, 0], 'restored health, hunger and saturation on join')
    await command(second, state, 'exhaust 2', [13, 18, 0])
    console.log(`PASS ${profile.version}: saved NBT and restored live health/hunger/saturation plus hidden exhaustion after SIGKILL.`)
  }))
  assert.deepEqual(await stop(second), { code: 0, signal: null })
  for (const profile of profiles) assert.deepEqual(await diskVitals(profile), [13, 18, 0, 0])

  await configure(false)
  const disabled = await launch('persistent-vitals disabled again')
  await Promise.all(profiles.map(async profile => {
    const state = enter(disabled, profile)
    await expectVitals(disabled, state, 0, [20, 20, 5], 'missing persistent opt-in uses default vitals')
    const position = [20.5 + profile.index * 16, 4, 5.5]
    // Force a normal pose write on shutdown while persistent vitals are disabled.
    state.bot.chat('/tp ' + position.join(' '))
    await until(() => equalVitals(state.position, position), 'disabled fixture did not teleport',
      () => problem(disabled, state))
  }))
  assert.deepEqual(await stop(disabled), { code: 0, signal: null })
  for (const profile of profiles) {
    assert.deepEqual(await diskVitals(profile), [13, 18, 0, 0], 'disabled pose save overwrote stored vitals')
  }
  console.log('PASS disabling persistent vitals restores default wire state but preserves all four saved NBT values.')
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, 'SIGTERM')))
  await rm(root, { recursive: true, force: true })
}
