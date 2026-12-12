// Read actual retained Anvil metadata and exercise End gateway contact on loopback.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { deflateSync, inflateSync } from 'node:zlib'
import nbt from 'prismarine-nbt'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-end-gateway-'))
const binary = process.env.MC_END_GATEWAY_BINARY
  ? resolve(process.env.MC_END_GATEWAY_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const profile = { version: '1.21.11', name: 'GatewayTraveler' }
const upperBody = process.env.MC_END_GATEWAY_UPPER === '1'
const edgeContact = process.env.MC_END_GATEWAY_EDGE === '1'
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
      type: state.dimensions[d.dimension]?.key,
      keep: p.copyMetadata
    })
  })
  bot._client.on('map_chunk', p => {
    if (p.x === 0 && p.z === 0) state.loads++
    if (p.x === -1 && p.z === 0) state.edgeNeighborLoaded = true
  })
  return state
}

const end = 'minecraft:the_end'
const source = [edgeContact ? 0 : 4, upperBody ? 66 : 64, 4]
const nonExact = [6, 64, 4]
const unsafe = [8, 64, 4]
const destination = [11, upperBody ? 65 : 64, 11]
const unsafeDestination = [12, 63, 12]
const coords = p => [p[0] + 0.5, p[1], p[2] + 0.5]
const sourceFeet = [source[0], upperBody ? 64.25 : source[1], source[2]]
const sourceLanding = [source[0], 64, source[2]]
const destinationLanding = [destination[0], 64, destination[2]]

async function start () {
  const instance = launch()
  try {
    await until(() => instance.port && instance.ready, 'End gateway fixture did not bind', () => problem(instance))
    return instance
  } catch (error) {
    console.error(instance.lines.slice(-20).join('\n'))
    if (!instance.done) await stop(instance, false)
    throw error
  }
}

async function teleport (server, state, pos) {
  const old = state.positions
  state.bot.chat('/tp ' + pos.join(' '))
  await until(() => state.positions > old && pos.every((n, i) => n === state.position[i]),
    state.name + ': missing positioning teleport', () => problem(server, [state]))
  await sleep(175)
}

function move (state, pos) {
  state.bot.entity.position.set(...pos)
  state.bot._client.write('position', {
    x: pos[0], y: pos[1], z: pos[2], onGround: true, flags: { onGround: true, hasHorizontalCollision: false }
  })
}

async function seedFromGameplay (server, state) {
  await teleport(server, state, [6.5, 64, 2.5])
  const Item = prismarineItem(state.bot.registry)
  await state.bot.creative.setInventorySlot(36, new Item(state.bot.registry.itemsByName.diamond_block.id, 16))
  state.bot.setQuickBarSlot(0)
  for (const [i, p] of [source, nonExact, unsafe, destination].entries()) {
    if (edgeContact && i === 0) await teleport(server, state, [1.5, 64, 2.5])
    if (edgeContact && i === 1) await teleport(server, state, [6.5, 64, 2.5])
    if (i === 3) await teleport(server, state, [10.5, 64, 9.5])
    const support = new Vec3(p[0], p[1] - 1, p[2])
    if (p[1] > 64) {
      // The fixture uses an ordinary support to reach the upper cell.
      state.bot.chat('/setblock ' + [support.x, support.y, support.z].join(' ') + ' stone')
      await until(() => state.bot.blockAt(support)?.name === 'stone',
        'Could not place temporary gateway support', () => problem(server, [state]))
    }
    state.bot._client.write('block_place', {
      hand: 0, location: support, direction: 1,
      cursorX: 0.5, cursorY: 1, cursorZ: 0.5, insideBlock: false, worldBorderHit: false, sequence: i + 1
    })
    await until(() => state.bot.blockAt(new Vec3(...p))?.name === 'diamond_block',
      'Could not place fixture block ' + p, () => problem(server, [state]))
    if (p[1] > 64) {
      state.bot.chat('/setblock ' + [support.x, support.y, support.z].join(' ') + ' air')
      await until(() => state.bot.blockAt(support)?.name === 'air',
        'Could not clear temporary gateway support', () => problem(server, [state]))
    }
  }
  await state.bot.creative.setInventorySlot(37, new Item(state.bot.registry.itemsByName.apple.id, 6))
  state.bot.setQuickBarSlot(1)
  await teleport(server, state, [6.5, 64, 2.5])
}

function nativeGateway (source, target, exact) {
  return nbt.comp({
    id: nbt.string('minecraft:end_gateway'),
    x: nbt.int(source[0]), y: nbt.int(source[1]), z: nbt.int(source[2]),
    Age: nbt.long(420n),
    ExactTeleport: nbt.byte(exact ? 1 : 0),
    exit_portal: nbt.intArray(target)
  }).value
}

// The only gameplay writes were marker blocks in chunk 0,0. Replace their palette entry and
// attach four vanilla 1.21.11 gateway records, leaving all other document tags unchanged.
async function seedGatewayAnvil (path) {
  const data = await readFile(path)
  const header = Buffer.from(data.subarray(0, 8192))
  const location = header.readUInt32BE(0)
  assert.ok(location && header.subarray(4, 4096).every(b => b === 0),
    'Expected only the deliberately edited chunk in the test region')
  const pos = (location >>> 8) * 4096
  assert.equal(data[pos + 4], 2, 'Expected inline zlib Anvil')
  const rootNbt = nbt.parseUncompressed(inflateSync(data.subarray(pos + 5, pos + 4 + data.readUInt32BE(pos))))
  const section = rootNbt.value.sections.value.value.find(s => s.Y.value === 4)
  const marker = section.block_states.value.palette.value.value.find(b => b.Name.value === 'minecraft:diamond_block')
  assert.ok(marker)
  marker.Name = nbt.string('minecraft:end_gateway')
  rootNbt.value.block_entities = nbt.list(nbt.comp([
    nativeGateway(source, destinationLanding, true),
    nativeGateway(nonExact, destinationLanding, false),
    nativeGateway(unsafe, unsafeDestination, true),
    nativeGateway(destination, sourceLanding, true)
  ]))
  const encoded = deflateSync(nbt.writeUncompressed(rootNbt))
  const record = Buffer.alloc(Math.ceil((encoded.length + 5) / 4096) * 4096)
  header.writeUInt32BE(2 * 256 + record.length / 4096, 0)
  record.writeUInt32BE(encoded.length + 1, 0)
  record[4] = 2
  encoded.copy(record, 5)
  await writeFile(path, Buffer.concat([header, record]))
}

async function awaitEnd (server, state) {
  await until(() => state.loginWorld === end && state.positions && state.loads &&
    state.bot.blockAt(new Vec3(0, 63, 0))?.name === 'end_stone',
  'End client did not receive spawn terrain', () => problem(server, [state]))
  await sleep(175)
}

let server
try {
  await writeFile(join(root, 'eula.txt'), 'eula=true\n')
  await writeFile(join(root, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(root, 'ops.json'), JSON.stringify([{
    name: profile.name, uuid: uuid(profile.name), level: 3, bypassesPlayerLimit: false
  }]))
  await writeFile(join(root, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n[world]\ndimension = "end"\npersistent = true\n')
  server = await start()
  let traveler = enter(server, profile)
  await awaitEnd(server, traveler)
  await seedFromGameplay(server, traveler)
  await stop(server, true)

  const path = join(root, 'morecore-world-end', 'DIM1', 'region', 'r.0.0.mca')
  await seedGatewayAnvil(path)
  const expectedAnvil = await readFile(path)
  for (const version of versions) {
    server = await start()
    traveler = enter(server, { ...profile, version })
    await awaitEnd(server, traveler)
    for (const p of [source, nonExact, unsafe, destination]) {
      assert.equal(traveler.bot.blockAt(new Vec3(...p))?.name, 'end_gateway')
    }
    for (const p of [nonExact, unsafe]) {
      await teleport(server, traveler, coords([p[0], 64, 3]))
      const before = traveler.positions
      move(traveler, coords(p))
      await sleep(350)
      assert.equal(traveler.positions, before, 'Invalid gateway performed a teleport at ' + p)
    }
    if (edgeContact) {
      // The exact gateway is the first column of chunk (0,0). The player
      // remains centered in (-1,0) for both edge samples and does not request
      // a chunk crossing to make the destination trigger available.
      const [, y, z] = coords(sourceFeet)
      await teleport(server, traveler, [-0.31, y, z - 1])
      await until(() => traveler.edgeNeighborLoaded && traveler.loads &&
        traveler.bot.blockAt(new Vec3(...source))?.name === 'end_gateway' &&
        traveler.bot.blockAt(new Vec3(-1, 63, 4))?.name === 'end_stone',
      'Both loaded chunks are required before the gateway edge test', () => problem(server, [traveler]))
      const outside = traveler.positions
      move(traveler, [-0.31, y, z])
      await sleep(450)
      assert.equal(traveler.positions, outside, 'No-overlap body was teleported')
    } else {
      await teleport(server, traveler, coords([source[0], 64, 3]))
    }
    const before = traveler.positions
    const contact = coords(sourceFeet)
    if (edgeContact) contact[0] = -0.25
    move(traveler, contact)
    await until(() => traveler.positions > before && coords(destinationLanding).every((n, i) => n === traveler.position[i]),
      edgeContact ? 'Loaded cross-chunk body edge did not reach the exact gateway landing'
        : upperBody ? 'Upper-body gateway did not reach the exact head-cell landing' : 'Valid exact gateway did not teleport within the End',
      () => problem(server, [traveler]), 2500)
    await sleep(2350)
    assert.equal(traveler.positions, before + 1, 'Gateway bounced while standing on its return link')
    assert.equal(traveler.connections, 1)
    assert.deepEqual(traveler.respawns, [], 'Same-world contact must not send Respawn')
    assert.equal(traveler.bot.heldItem?.name, 'apple')
    assert.equal(traveler.bot.heldItem?.count, 6)
    await teleport(server, traveler, [6.5, 64, 2.5])
    await stop(server, true)
    assert.deepEqual(await readFile(path), expectedAnvil, 'Gateway reads modified the retained terrain document')
    if (edgeContact) console.log(`PASS ${version}: loaded cross-chunk body edge teleports; nearby non-overlapping body stays put.`)
    console.log(`PASS ${version}: same-End gateway preserves inventory and NBT, rejects non-exact and unsafe links, and avoids bouncing.`)
  }
} catch (error) {
  if (server) console.error(server.lines.slice(-20).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  if (server && !server.done) await stop(server, false)
  await rm(root, { recursive: true, force: true })
}
