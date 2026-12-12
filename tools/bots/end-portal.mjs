// Build and activate an End portal using real loopback clients, no world editor.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { gunzipSync } from 'node:zlib'
import mineflayer from 'mineflayer'
import nbt from 'prismarine-nbt'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-end-portal-'))
const binary = process.env.MC_END_PORTAL_BINARY
  ? resolve(process.env.MC_END_PORTAL_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const profiles = versions.map((version, i) => ({ version, name: `EndPortalCheck${i}` }))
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
    server.error ?? (server.done ? new Error('Portal fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, respawns: [], dimensions: [], loads: 0, connections: 0 }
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

const overworld = 'minecraft:overworld'
const end = 'minecraft:the_end'
const edgeContact = process.env.MC_END_PORTAL_EDGE === '1'
const upperBody = edgeContact || process.env.MC_END_PORTAL_UPPER === '1'
const plane = upperBody ? 6 : 4
const above = [3.5, plane + 2, 3.5]
const contactY = upperBody ? 4.25 : plane
const marker = (x, z) => new Vec3(x, plane, z)
const sides = [
  { facing: 'south', yaw: 180, frames: [2, 3, 4].map(x => marker(x, 1)) },
  { facing: 'north', yaw: 0, frames: [2, 3, 4].map(x => marker(x, 5)) },
  { facing: 'east', yaw: 90, frames: [2, 3, 4].map(z => marker(1, z)) },
  { facing: 'west', yaw: -90, frames: [2, 3, 4].map(z => marker(5, z)) }
]
const interior = [2, 3, 4].flatMap(x => [2, 3, 4].map(z => marker(x, z)))
const frameSide = sides[0]
const last = frameSide.frames[0]

function props (state, pos) {
  const block = state.bot.blockAt(pos)
  return block?.name === 'end_portal_frame' ? block.getProperties() : {}
}

function look (state, yaw) {
  state.bot._client.write('look', {
    yaw, pitch: 0, onGround: true,
    flags: { onGround: true, hasHorizontalCollision: false }
  })
}

function click (state, position) {
  state.sequence = (state.sequence ?? 0) + 1
  state.bot._client.write('block_place', {
    hand: 0, location: position, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
    insideBlock: false, worldBorderHit: false, sequence: state.sequence
  })
}

async function inject (state, slot, name, count) {
  const Item = prismarineItem(state.bot.registry)
  await state.bot.creative.setInventorySlot(slot, new Item(state.bot.registry.itemsByName[name].id, count))
}

async function teleport (server, state, coords) {
  const old = state.positions
  state.bot.chat('/tp ' + coords.join(' '))
  await until(() => state.positions > old && coords.every((n, i) => n === state.position[i]),
    state.name + ': missing positioning teleport', () => problem(server, [state]))
  await sleep(150)
}

async function construct (server, state) {
  await teleport(server, state, [3.5, 4, 3.5])
  await inject(state, 36, 'end_portal_frame', 64)
  await inject(state, 37, 'ender_eye', 12)
  state.bot.setQuickBarSlot(0)
  if (upperBody) {
    for (const p of sides.flatMap(side => side.frames)) {
      const support = p.offset(0, -1, 0)
      state.bot.chat('/setblock ' + [support.x, support.y, support.z].join(' ') + ' stone')
      await until(() => state.bot.blockAt(support)?.name === 'stone',
        'Raised End frame support did not place at ' + support, () => problem(server, [state]))
    }
  }
  async function put (p, yaw, facing) {
    look(state, yaw)
    click(state, p.offset(0, -1, 0))
    await until(() => props(state, p).facing === facing && props(state, p).eye === false,
      `Cannot place empty End frame at ${p} facing ${facing}, got ${JSON.stringify(props(state, p))}`,
      () => problem(server, [state]))
  }
  async function eye (p) {
    click(state, p)
    await until(() => props(state, p).eye === true, 'Eye was not inserted at ' + p, () => problem(server, [state]))
  }
  for (const { facing, yaw, frames } of sides) {
    for (const p of frames) {
      // The final frame is deliberately placed outward for the negative case.
      if (p === last) await put(p, 0, 'north')
      else await put(p, yaw, facing)
    }
  }

  state.bot.setQuickBarSlot(1)
  for (const p of sides.flatMap(side => side.frames).filter(p => p !== last)) await eye(p)
  assert.ok(interior.every(p => state.bot.blockAt(p)?.name === 'air'),
    'Incomplete End frame activated before the twelfth eye')
  await eye(last)
  await sleep(200)
  assert.ok(interior.every(p => state.bot.blockAt(p)?.name === 'air'),
    'Ring with an outward-facing frame activated')

  state.bot.setQuickBarSlot(0)
  state.bot._client.write('block_dig', { status: 0, location: last, face: 1 })
  await until(() => state.bot.blockAt(last)?.name === 'air', 'Creative player could not replace the bad frame',
    () => problem(server, [state]))
  await put(last, frameSide.yaw, frameSide.facing)
  console.log('PASS eleven eyes do not activate; twelve eyes with an outward-facing frame do not activate.')
}

async function activate (server, state) {
  // Approach the edge from the outside so activation cannot trigger an unintended teleport.
  await teleport(server, state, [2.5, 4, 0.5])
  await inject(state, 37, 'ender_eye', 2)
  state.bot.setQuickBarSlot(1)
  state.bot.chat('/gamemode survival')
  await until(() => state.bot.game.gameMode === 'survival', 'Survival mode did not take effect',
    () => problem(server, [state]))
  click(state, last)
  await until(() => props(state, last).eye === true && interior.every(p => state.bot.blockAt(p)?.name === 'end_portal'),
    'The final inward eye did not fill all nine End portal blocks', () => problem(server, [state]))
  // The fixture sends raw packets and consumes nothing locally. Verify wire correction
  // as well as the durable server inventory after trying the same now-filled frame again.
  await until(() => state.bot.heldItem?.name === 'ender_eye' && state.bot.heldItem?.count === 1,
    'Survival insertion must synchronize consumption of exactly one eye', () => problem(server, [state]))
  click(state, last)
  await sleep(200)
  assert.equal(state.bot.heldItem?.count, 1, 'Clicking a filled frame consumed a second eye')
  console.log('PASS final inward eye opens all nine cells and synchronizes survival eye consumption.')
}

async function enterPortal (server, state, others) {
  await teleport(server, state, above)
  state.bot.setQuickBarSlot(2)
  const positions = state.positions
  const loads = state.loads
  const peers = others.map(s => s.respawns.length)
  assert.equal(state.respawns.length, 0, 'Above the End portal without touching it')
  function reportContact (x) {
    // Mineflayer can send position reports even with physics disabled.
    state.bot.entity.position.set(x, contactY, 3.5)
    state.bot._client.write('position', {
      x, y: contactY, z: 3.5, onGround: false,
      flags: { onGround: false, hasHorizontalCollision: false }
    })
  }
  if (edgeContact) {
    // Portal begins at X=2. At X=1.69 the 0.6-wide body stops before it.
    reportContact(1.69)
    await sleep(350)
    assert.equal(state.respawns.length, 0, 'Body outside the End portal must not transfer')
  }
  // At X=1.75 the center is still outside, but the upper body overlaps the portal.
  reportContact(edgeContact ? 1.75 : 3.5)
  await until(() => state.respawns.length && state.loads > loads && state.positions > positions &&
      state.bot.blockAt(new Vec3(8, 63, 8))?.name === 'end_stone',
    `${state.name}: ${edgeContact ? 'Upper-body End portal edge contact' : upperBody ? 'Upper-body End portal contact' : 'Portal contact'} did not transfer to fresh End terrain (${JSON.stringify(state.respawns)})`,
    () => problem(server, others))
  assert.deepEqual(state.respawns, [{ key: end, type: end, keep: state.version === '1.16.5' ? true : 3 }])
  await sleep(150)
  assert.equal(state.connections, 1)
  assert.equal(state.bot.heldItem?.name, 'apple')
  assert.equal(state.bot.heldItem?.count, 6)
  assert.deepEqual(others.map(s => s.respawns.length), peers.map((n, i) => n + (others[i] === state ? 1 : 0)))
  console.log(`PASS ${state.version}: End portal contact sends one Respawn, fresh End terrain and retained inventory; peers do not transfer.`)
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
  await writeFile(join(root, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n[world]\ndimension = "overworld"\nmultiworld = true\npersistent = true\n')
  server = launch()
  await until(() => server.port && server.ready, 'End portal fixture did not bind', () => problem(server))
  const states = profiles.map(p => enter(server, p))
  await until(() => states.every(s => s.connections && s.positions && s.loads &&
    s.loginWorld === overworld && s.bot.blockAt(new Vec3(0, 3, 0))?.name === 'grass_block'),
  'One or more clients did not arrive in the Overworld', () => problem(server, states))
  for (const state of states) await inject(state, 38, 'apple', 6)
  await construct(server, states[0])
  await teleport(server, states[0], above)
  await activate(server, states[1])
  for (const state of states) await enterPortal(server, state, states)
  await stop(server, true)
  const save = join(root, 'morecore-multiworld', 'morecore-world', 'playerdata', uuid(states[1].name) + '.dat')
  const profile = nbt.simplify(nbt.parseUncompressed(gunzipSync(await readFile(save))))
  const eyes = profile.Inventory.filter(stack => stack.id === 'minecraft:ender_eye')
  assert.equal(eyes.length, 1, 'Exactly one eye stack must remain in the survival player inventory')
  assert.equal(eyes[0].count, 1, 'Only the successful survival insertion may consume an eye')
  console.log('PASS saved survival inventory consumed exactly one eye despite repeating the click.')
} catch (error) {
  if (server) console.error(server.lines.slice(-20).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (server && !server.done) await stop(server, false)
  await rm(root, { recursive: true, force: true })
}
