// Real protocol clients verify optional block placement sounds on private loopback.
// Run: MC_PLACEMENT_SOUND_BINARY=/path/to/morecore node tools/bots/plain-placement-sound.mjs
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

const root = await mkdtemp(join(tmpdir(), 'mc-local-placement-sound-'))
const binary = process.env.MC_PLACEMENT_SOUND_BINARY
  ? resolve(process.env.MC_PLACEMENT_SOUND_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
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

async function initialize (label, experimental, profiles) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=4',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  await writeFile(join(cwd, 'morecore.toml'),
    '[world]\n' + (experimental ? 'experimental-placement-sound = true\n' : ''))
  return cwd
}

async function launch (cwd) {
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: process.env.MC_PLACEMENT_SOUND_RUST_LOG ?? 'info', NO_COLOR: '1' }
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
  await until(() => server.port && server.ready, `${cwd}: fixture did not bind`, () => problem(server))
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
  return state?.error ?? server.error ?? (server.done ? new Error('Placement sound fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], packets: [], fence: 0, sequence: 0, action: 0 }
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
  for (const name of ['named_sound_effect', 'sound_effect']) {
    bot._client.on(name, packet => state.packets.push({ name, ...packet }))
  }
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

const testPlacements = [
  { item: 'oak_planks', sound: 'wood', pos: [4, 4, 2] },
  { item: 'stone', sound: 'stone', pos: [5, 4, 2] },
  { item: 'glass', sound: 'glass', pos: [6, 4, 2] },
  { item: 'dirt', sound: null, pos: [4, 4, 3] },
  { item: 'oak_planks', sound: null, pos: [2, 4, 2], refused: true }
]

async function run (version, index, enabled) {
  const profiles = ['Actor', 'Near', 'Far'].map(role => ({ name: `Place${role}${index}`, version, level: 3 }))
  const cwd = await initialize(`${index}-${enabled ? 'on' : 'default'}`, enabled, profiles)
  const server = await launch(cwd)
  const peers = profiles.map(profile => enter(server, profile))
  const [actor, near, far] = peers
  const wait = (ready, message, state = actor) =>
    until(ready, `${version} ${state.name}: ${message}`, () => problem(server, state))
  const fence = async state => {
    const marker = `mcplacement_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(m => m.includes(marker)), 'server did not process packet fence', state)
  }
  for (const [i, state] of peers.entries()) {
    await wait(() => state.bot.entity && state.positions, 'client did not join', state)
    const at = [[2.5, 4, 2.5], [4.5, 4, 4.5], [22.5, 4, 2.5]][i]
    const previous = state.positions
    state.bot.chat('/tp ' + at.join(' '))
    await wait(() => state.positions > previous && equal(state.position, at), 'missing fixture teleport', state)
    assert.equal(state.bot.game.gameMode, 'creative')
    positionPacket(state, at, true)
    // All observers, including the distant one, have actually received this chunk.
    await wait(() => state.bot.blockAt(new Vec3(4, 3, 2))?.name === 'grass_block', 'target chunk not watched', state)
    await fence(state)
  }

  const Item = prismarineItem(actor.bot.registry)
  const matchesPosition = (packet, pos) =>
    equal([packet.x, packet.y, packet.z], pos.map(c => 8 * c + 4))
  for (const { item, sound, pos, refused } of testPlacements) {
    const selected = new Item(actor.bot.registry.itemsByName[item].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(selected) })
    await fence(actor)
    const offsets = peers.map(state => state.packets.length)
    const [x, y, z] = pos
    actor.bot._client.write('block_place', {
      hand: 0, location: new Vec3(x, y - 1, z), direction: 1,
      cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false,
      sequence: ++actor.sequence
    })
    await fence(actor)
    if (!refused) {
      await wait(() => peers.every(state => state.bot.blockAt(new Vec3(...pos))?.name === item),
        `authoritative placement of ${item} not observed`)
    } else {
      assert.ok(peers.every(state => state.bot.blockAt(new Vec3(...pos))?.name === 'air'),
        'refused placement changed terrain')
    }

    const matching = (state, i) => state.packets.slice(offsets[i]).filter(p => matchesPosition(p, pos))
    if (enabled && sound) await wait(() => matching(near, 1).length > 0, `missing ${sound} placement audio`, near)
    await fence(near)
    await fence(far)
    assert.equal(matching(actor, 0).length, 0, 'placer got a duplicate network sound')
    assert.equal(matching(far, 2).length, 0, 'observer outside the sound radius heard it')
    const heard = matching(near, 1)
    assert.equal(heard.length, enabled && sound ? 1 : 0, 'wrong number of placement sound packets')
    if (heard.length) {
      const expected = `minecraft:block.${sound}.place`
      assert.equal(heard[0].name, actor.legacy ? 'named_sound_effect' : 'sound_effect')
      assert.equal(actor.legacy ? heard[0].soundName : heard[0].sound.data.soundName, expected)
      assert.equal(heard[0].soundCategory, actor.legacy ? 4 : 'block')
      assert.equal(heard[0].volume, 1)
      assert.equal(heard[0].pitch, Math.fround(0.8))
      if (actor.legacy) assert.equal(heard[0].seed, undefined)
      else assert.ok(heard[0].seed, 'modern seed is missing')
    }
  }
  await stop(server, true)
  console.log(`PASS ${version} ${enabled ? 'opt-in' : 'default-off'}: exact near receiver audio, no actor/far/unsupported/refused sound.`)
}

try {
  for (const [index, version] of versions.entries()) {
    for (const enabled of [false, true]) await run(version, index, enabled)
  }
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
