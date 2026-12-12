// Verify the running server's opt-in persistence, using only private loopback fixtures.
import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import { mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { deflateSync, gunzipSync, gzipSync, inflateSync } from 'node:zlib'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import nbt from 'prismarine-nbt'
import { Vec3 } from 'vec3'
import { openClient, versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-storage-'))
const binary = process.env.MC_STORAGE_BINARY
  ? resolve(process.env.MC_STORAGE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const worldDir = 'morecore-world'
const spot = new Vec3(-2, 4, 0)
const fixtureTime = 17300
const clients = new Set()
let running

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

async function setup (label, persistent = false) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  // No world section here for the second fixture: exercise the opt-out default, not an override.
  await writeFile(join(cwd, 'morecore.toml'),
    '[threading]\ntick-threads = 2\n' + (persistent ? '[world]\npersistent = true\n' : ''))
  return cwd
}

function launch (cwd) {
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
  return server
}

async function start (cwd) {
  const server = launch(cwd)
  await until(() => server.port && server.ready, 'Fixture did not bind',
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
    if (running === server) running = undefined
    if (graceful) assert.deepEqual(result, { code: 0, signal: null }, 'Server did not stop cleanly')
    return result
  } finally {
    clearTimeout(timer)
  }
}

async function joinPlayer (server, version, suffix) {
  const bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: `Save${suffix}`, auth: 'offline',
    logErrors: false, hideErrors: true
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    bot.storageEnd = reason ?? 'disconnected'
  })
  bot.on('error', error => { bot.storageError = error })
  bot.on('kicked', reason => { bot.storageError = new Error(`Kicked: ${JSON.stringify(reason)}`) })
  await until(() => bot.entity && bot.blockAt(spot.offset(0, -1, 0))?.name === 'grass_block',
    `${version} didn't receive the target chunk after login`, () => bot.storageError ??
    (bot.storageEnd ? new Error(bot.storageEnd) : undefined))
  return bot
}

async function placeLog (bot) {
  assert.equal(bot.game.gameMode, 'creative')
  assert.equal(bot.blockAt(spot)?.name, 'air')
  const Item = prismarineItem(bot.registry)
  await bot.creative.setInventorySlot(36, new Item(bot.registry.itemsByName.oak_log.id, 1))
  bot.setQuickBarSlot(0)
  await sleep(100)
  await bot.placeBlock(bot.blockAt(spot.offset(0, -1, 0)), new Vec3(0, 1, 0))
  await until(() => bot.blockAt(spot)?.name === 'oak_log', 'Server did not accept the creative block placement')
  assert.equal(bot.blockAt(spot).getProperties().axis, 'y')
}

async function setTime (server, bot) {
  server.proc.stdin.write(`time set ${fixtureTime}\n`)
  await until(() => inFixtureTime(bot), 'Client did not receive configured time')
}

function inFixtureTime (bot) {
  return bot.time.timeOfDay >= fixtureTime && bot.time.timeOfDay < fixtureTime + 700
}

// Each pair straddles both region axes and the boundary between two vertical sections.
const boundaryColumns = [
  { x: -1, z: -1, blocks: ['andesite', 'glass'], file: 'r.-1.-1.mca', slot: 1023 },
  { x: 0, z: -1, blocks: ['diorite', 'stone'], file: 'r.0.-1.mca', slot: 992 },
  { x: -1, z: 0, blocks: ['granite', 'cobblestone'], file: 'r.-1.0.mca', slot: 31 },
  { x: 0, z: 0, blocks: ['glass', 'dirt'], file: 'r.0.0.mca', slot: 0 }
]

function regionRecord (bytes, slot) {
  const location = bytes.readUInt32BE(slot * 4)
  const start = (location >>> 8) * 4096
  const count = location & 255
  const length = bytes.readUInt32BE(start)
  assert.ok(start >= 8192 && count > 0 && length > 1 && length + 4 <= count * 4096)
  return { start, count, length, marker: bytes[start + 4] }
}

async function javaLz4Writer (cwd) {
  const binary = process.env.MC_STORAGE_JAVA_BIN
  const jar = process.env.MC_STORAGE_LZ4_JAR
  assert.ok(binary && jar, 'Set MC_STORAGE_JAVA_BIN and MC_STORAGE_LZ4_JAR to an existing JDK and lz4-java library')
  // Only the standalone codec library runs; no Minecraft server or EULA is involved.
  const source = join(cwd, 'EncodeAnvilLz4.java')
  await writeFile(source, `import java.util.zip.InflaterInputStream;
import net.jpountz.lz4.LZ4BlockOutputStream;
class EncodeAnvilLz4 {
  public static void main(String[] args) throws Exception {
    try (var raw = new InflaterInputStream(System.in);
         var target = new LZ4BlockOutputStream(System.out, 65536)) {
      raw.transferTo(target);
    }
  }
}
`)
  return async encoded => {
    const proc = spawn(binary, ['-cp', resolve(jar), source], { stdio: ['pipe', 'pipe', 'pipe'] })
    const output = []
    const errors = []
    let size = 0
    const completed = new Promise((resolve, reject) => {
      proc.once('error', reject)
      proc.once('close', (code, signal) => code === 0
        ? resolve(Buffer.concat(output, size))
        : reject(new Error(`lz4-java fixture failed: ${code ?? signal}: ${Buffer.concat(errors)}`)))
      proc.stdin.on('error', reject)
      proc.stdout.on('data', data => {
        size += data.length
        if (size > 255 * 4096) {
          proc.kill()
          reject(new Error('lz4-java fixture exceeded inline Anvil size'))
        } else output.push(data)
      })
      proc.stderr.on('data', data => { if (errors.length < 16) errors.push(data) })
    })
    const timer = setTimeout(() => proc.kill(), 15_000)
    try {
      proc.stdin.end(encoded)
      return await completed
    } finally { clearTimeout(timer) }
  }
}

async function replaceWithLz4 (bytes, slot, encode) {
  const { start, count, length, marker } = regionRecord(bytes, slot)
  assert.equal(marker, 2, 'MoreCore originally writes zlib')
  const payload = await encode(bytes.subarray(start + 5, start + 4 + length))
  assert.equal(payload.subarray(0, 8).toString('ascii'), 'LZ4Block')
  assert.equal(payload[8] & 0xf0, 0x20, 'Fixture must use an actually compressed Java block')
  assert.ok(payload.length + 5 <= count * 4096, 'Compressed fixture needs more Anvil sectors')
  const lz4 = Buffer.from(bytes)
  lz4.fill(0, start, start + count * 4096)
  lz4.writeUInt32BE(payload.length + 1, start)
  lz4[start + 4] = 4
  payload.copy(lz4, start + 5)
  return lz4
}

async function externalizeRecord (bytes, entry, regions) {
  const { start, count, length, marker } = regionRecord(bytes, entry.slot)
  assert.equal(marker, 2, 'The fixture should externalize zlib bytes')
  // An external record uses a length of one, the high marker bit and raw compressed
  // sidecar contents. Name coordinates are in chunks, not blocks.
  const path = join(regions, `c.${Math.floor(entry.x / 16)}.${Math.floor(entry.z / 16)}.mcc`)
  const payload = bytes.subarray(start + 5, start + 4 + length)
  await writeFile(path, payload, { flag: 'wx' })
  const record = Buffer.from(bytes)
  record.fill(0, start, start + count * 4096)
  record.writeUInt32BE(1, start)
  record[start + 4] = 0x80 | marker
  return { path, payload, record }
}

function addDuplicateChunkTag (bytes, slot) {
  const { start, count, length, marker } = regionRecord(bytes, slot)
  assert.equal(marker, 2)
  const raw = inflateSync(bytes.subarray(start + 5, start + 4 + length))
  assert.equal(raw.at(-1), 0)
  const repeated = Buffer.from('0300045465737400000001030004546573740000000200', 'hex')
  const payload = deflateSync(Buffer.concat([raw.subarray(0, -1), repeated]))
  assert.ok(payload.length + 5 <= count * 4096)
  const changed = Buffer.from(bytes)
  changed.fill(0, start, start + count * 4096)
  changed.writeUInt32BE(payload.length + 1, start)
  changed[start + 4] = marker
  payload.copy(changed, start + 5)
  return changed
}

async function boundaryStorage (mode = 'inline') {
  const lz4 = mode === 'lz4' || mode === 'inspect'
  const external = (mode === 'external' || mode === 'external-inspect') ? boundaryColumns[1] : undefined
  const duplicated = mode === 'duplicate-keys' ? boundaryColumns[1] : undefined
  const cwd = await setup(`boundaries-${mode}`, true)
  let server = await start(cwd)
  await joinPlayer(server, '1.21.11', 'Bounds')
  for (const { x, z, blocks } of boundaryColumns) {
    for (const [dy, block] of blocks.entries()) {
      server.proc.stdin.write(`setblock ${x} ${15 + dy} ${z} ${block}\n`)
    }
  }
  await stop(server)

  const regions = join(cwd, worldDir, 'region')
  const baseline = new Map()
  const codec = lz4 ? await javaLz4Writer(cwd) : undefined
  let sidecar
  for (const [i, entry] of boundaryColumns.entries()) {
    const { file, slot } = entry
    const path = join(regions, file)
    let bytes = await readFile(path)
    regionRecord(bytes, slot)
    if (codec && i < 2) {
      bytes = await replaceWithLz4(bytes, slot, codec)
      await writeFile(path, bytes)
    } else if (entry === external) {
      sidecar = await externalizeRecord(bytes, entry, regions)
      bytes = sidecar.record
      await writeFile(path, bytes)
    } else if (entry === duplicated) {
      bytes = addDuplicateChunkTag(bytes, slot)
      await writeFile(path, bytes)
    }
    baseline.set(file, bytes)
  }

  if (mode === 'inspect') {
    const world = join(cwd, worldDir)
    const savedLevel = await readFile(join(world, 'level.dat'))
    const { stdout } = await promisify(execFile)(binary, ['world-inspect', '--deep', world], { timeout: 15_000 })
    assert.match(stdout, /4 valid payloads, 0 skipped/)
    assert.match(stdout, /DataVersions \{4671: 4\}/)
    assert.deepEqual(await readFile(join(world, 'level.dat')), savedLevel)
    for (const [file, bytes] of baseline) assert.deepEqual(await readFile(join(regions, file)), bytes)
    console.log('PASS deep inspect: two records compressed by lz4-java and two zlib records count as valid; source bytes unchanged.')
    return
  }

  if (mode === 'external-inspect') {
    const world = join(cwd, worldDir)
    const savedLevel = await readFile(join(world, 'level.dat'))
    async function inspectExternal (decoded, expected) {
      const { stdout } = await promisify(execFile)(binary, ['world-inspect', '--deep', world], { timeout: 15_000 })
      assert.ok(stdout.includes(`${3 + decoded} valid payloads, ${1 - decoded} skipped`), stdout)
      assert.ok(stdout.includes(`external sidecars: ${expected}`), stdout)
      assert.deepEqual(await readFile(join(world, 'level.dat')), savedLevel)
      for (const [file, bytes] of baseline) assert.deepEqual(await readFile(join(regions, file)), bytes)
    }
    await inspectExternal(1, '1 present, 1 decoded, 0 missing, 0 invalid/unreadable')
    assert.deepEqual(await readFile(sidecar.path), sidecar.payload)
    await rm(sidecar.path)
    await inspectExternal(0, '0 present, 0 decoded, 1 missing, 0 invalid/unreadable')
    await assert.rejects(stat(sidecar.path), { code: 'ENOENT' })
    await writeFile(sidecar.path, Buffer.alloc(0), { flag: 'wx' })
    await inspectExternal(0, '0 present, 0 decoded, 0 missing, 1 invalid/unreadable')
    assert.equal((await stat(sidecar.path)).size, 0)
    console.log('PASS deep inspect: referenced external sidecar decoded, missing or invalid as appropriate; no inspected files modified.')
    return
  }

  async function checkClients (server, replaced) {
    for (const [i, version] of versions.entries()) {
      const bot = await joinPlayer(server, version, `Edge${i}`)
      await until(() => boundaryColumns.every(({ x, z }) => bot.blockAt(new Vec3(x, 15, z))),
        `${version}: did not receive all four boundary chunks`, () => bot.storageError)
      for (const [j, { x, z, blocks }] of boundaryColumns.entries()) {
        for (const [dy, original] of blocks.entries()) {
          const expected = replaced && j === 0 && dy === 1 ? 'air' : original
          assert.equal(bot.blockAt(new Vec3(x, 15 + dy, z))?.name, expected,
            `${version}: wrong state at ${x},${15 + dy},${z}`)
        }
        for (const y of [14, 17]) {
          assert.equal(bot.blockAt(new Vec3(x, y, z))?.name, 'air',
            `${version}: an edit crossed into an untouched cell at ${x},${y},${z}`)
        }
      }
      bot.quit()
    }
  }

  server = await start(cwd)
  const editor = await joinPlayer(server, '1.21.11', 'Bounds')
  await checkClients(server, false)
  const protectedColumn = external ?? duplicated
  if (protectedColumn) {
    const pos = new Vec3(protectedColumn.x, 15, protectedColumn.z)
    assert.equal(editor.blockAt(pos)?.name, protectedColumn.blocks[0], 'Editor received the protected block')
    server.proc.stdin.write(`setblock ${pos.x} ${pos.y} ${pos.z} air\n`)
    await until(() => server.lines.some(line => line.includes('Block is not in a loaded, writable chunk.')),
      'Protected block edit was not explicitly refused', () => editor.storageError, 3000)
    assert.equal(editor.blockAt(pos)?.name, protectedColumn.blocks[0], 'Protected block changed in the live view')
  }
  server.proc.stdin.write('setblock -1 16 -1 air\n')
  await until(() => editor.blockAt(new Vec3(-1, 16, -1))?.name === 'air',
    'Server did not accept replacement of an existing section palette cell', () => editor.storageError)
  await stop(server)
  for (const { file } of boundaryColumns.slice(1)) {
    assert.deepEqual(await readFile(join(regions, file)), baseline.get(file),
      `${file}: editing another region rewrote this region`)
  }
  const revised = await readFile(join(regions, boundaryColumns[0].file))
  assert.notDeepEqual(revised, baseline.get(boundaryColumns[0].file), 'Replaced palette cell was not written')
  if (lz4) assert.equal(regionRecord(revised, boundaryColumns[0].slot).marker, 2, 'Edited record should be rewritten as zlib')
  server = await start(cwd)
  await checkClients(server, true)
  await stop(server)
  if (sidecar) {
    assert.deepEqual(await readFile(sidecar.path), sidecar.payload, 'Sidecar bytes changed')
    assert.deepEqual(await readFile(join(regions, external.file)), sidecar.record, 'External marker or its region changed')
    console.log('PASS external Anvil: all three clients read the sidecar; rejected edit and neighboring save leave both files unchanged.')
    return
  }
  if (duplicated) {
    const { stdout } = await promisify(execFile)(binary, ['world-inspect', '--deep', join(cwd, worldDir)],
      { timeout: 15_000 })
    assert.match(stdout, /1 restricted inline FULL \{"duplicate NBT key": 1\}/)
    assert.deepEqual(await readFile(join(regions, duplicated.file)), baseline.get(duplicated.file))
    console.log('PASS duplicate chunk NBT: all three clients read terrain; edit refused, original region unchanged, neighboring edit persisted.')
    return
  }
  console.log(lz4
    ? 'PASS Java LZ4 region interop: all three clients read exact blocks from two Java-coded records; the edit used zlib, and untouched region bytes stayed exact.'
    : 'PASS Anvil boundary rewrite: all three clients read four signed region/slot combinations and both sections; only the edited region changed.')
}

async function emptyRegionStorage () {
  const cwd = await setup('empty-region', true)
  let server = await start(cwd)
  await stop(server)
  const region = join(cwd, worldDir, 'region')
  await mkdir(region, { recursive: true })
  const file = join(region, 'r.-1.0.mca')
  await writeFile(file, Buffer.alloc(0), { flag: 'wx' })

  server = await start(cwd)
  for (const [i, version] of versions.entries()) {
    const bot = await joinPlayer(server, version, `EmptyRegion${i}`)
    await until(() => bot.blockAt(spot)?.name === 'air', `${version}: empty region did not generate normal terrain`,
      () => bot.storageError)
    assert.equal((await stat(file)).size, 0, 'Viewing an empty placeholder must not initialize its file')
    if (i !== versions.length - 1) bot.quit()
  }
  server.proc.stdin.write(`setblock ${spot.x} ${spot.y} ${spot.z} glass\n`)
  await stop(server)
  const edited = await readFile(file)
  assert.equal(regionRecord(edited, 31).marker, 2, 'A real edit initializes the zero-byte Anvil placeholder')

  server = await start(cwd)
  for (const [i, version] of versions.entries()) {
    const bot = await joinPlayer(server, version, `ReopenEmpty${i}`)
    await until(() => bot.blockAt(spot)?.name === 'glass', `${version}: initializer did not persist`,
      () => bot.storageError)
    bot.quit()
  }
  await stop(server)
  assert.deepEqual(await readFile(file), edited, 'Read-only reopen changed the edited region')
  console.log('PASS empty region: reads leave its zero-byte file unchanged; real edit creates one record all three clients can reopen.')
}

async function importPlaceholderStorage (seed = null) {
  const cwd = await setup('import-placeholder-source', true)
  let server = await start(cwd)
  const point = new Vec3(1, 16, 1)
  const author = await joinPlayer(server, '1.21.11', 'ImportWriter')
  server.proc.stdin.write('setblock 1 16 1 glass\n')
  await until(() => author.blockAt(point)?.name === 'glass', 'Import seed edit missing', () => author.storageError)
  await stop(server)

  // Build a synthetic unmanaged source from actual flat terrain and vanilla-shaped
  // level metadata. This does not start or impersonate an official Java server.
  const source = join(cwd, worldDir)
  const levelPath = join(source, 'level.dat')
  const vanilla = nbt.parseUncompressed(gunzipSync(await readFile(levelPath)))
  delete vanilla.value.Data.value.MoreCoreManaged
  if (seed !== null) vanilla.value.Data.value.WorldGenSettings.value.seed = nbt.long(seed)
  const level = gzipSync(nbt.writeUncompressed(vanilla))
  await writeFile(levelPath, level)
  const realRegion = join(source, 'region', 'r.0.0.mca')
  const record = await readFile(realRegion)
  const emptyRegion = join(source, 'region', 'r.-1.-1.mca')
  if (seed === null) await writeFile(emptyRegion, Buffer.alloc(0), { flag: 'wx' })

  const destination = join(root, 'import-placeholder-copy')
  const { stdout } = await promisify(execFile)(binary, ['world-import', source, destination], { timeout: 15_000 })
  assert.match(stdout, /Imported 1 Overworld terrain chunks/)
  if (seed === null) {
    assert.equal((await stat(join(destination, worldDir, 'region', 'r.-1.-1.mca'))).size, 0,
      'The importer initialized a zero-byte placeholder without a real edit')
  }
  await assert.rejects(stat(join(destination, 'eula.txt')), { code: 'ENOENT' })
  await writeFile(join(destination, 'eula.txt'), 'eula=true\n')
  await writeFile(join(destination, 'server.properties'), await readFile(join(cwd, 'server.properties')))
  server = await start(destination)
  const visitor = await joinPlayer(server, '1.21.11', 'ImportView')
  await until(() => visitor.blockAt(point)?.name === 'glass', 'Imported region did not reopen',
    () => visitor.storageError)
  if (seed !== null) {
    server.proc.stdin.write('seed\n')
    await until(() => server.lines.some(line => line.includes(`commands.seed.success ${seed}`)),
      'Imported world did not report the exact signed seed', () => server.error, 3000)
    server.proc.stdin.write('setblock 2 16 1 glass\n')
    const edited = new Vec3(2, 16, 1)
    await until(() => visitor.blockAt(edited)?.name === 'glass', 'Managed terrain edit did not arrive',
      () => visitor.storageError)
    await stop(server)
    server = await start(destination)
    const returning = await joinPlayer(server, '1.21.11', 'ImportView')
    await until(() => returning.blockAt(point)?.name === 'glass' && returning.blockAt(edited)?.name === 'glass',
      'Original and edited blocks did not both survive restart', () => returning.storageError)
    server.proc.stdin.write('seed\n')
    await until(() => server.lines.some(line => line.includes(`commands.seed.success ${seed}`)),
      'Signed seed did not survive the managed restart', () => server.error, 3000)
  }
  await stop(server)
  if (seed !== null) {
    const saved = nbt.parseUncompressed(gunzipSync(await readFile(join(destination, worldDir, 'level.dat'))))
    const savedSeed = saved.value.Data.value.WorldGenSettings.value.seed
    assert.equal(savedSeed.type, 'long')
    assert.equal(String(savedSeed.value), String(seed))
    console.log('PASS flat import: exact signed seed and supported terrain edit survive save and restart.')
  }
  assert.deepEqual(await readFile(realRegion), record, 'Importer modified original region bytes')
  assert.deepEqual(await readFile(levelPath), level, 'Importer modified original level.dat')
  if (seed === null) {
    assert.equal((await stat(emptyRegion)).size, 0, 'Importer modified original zero-byte placeholder')
    assert.equal((await stat(join(destination, worldDir, 'region', 'r.-1.-1.mca'))).size, 0,
      'Viewing the imported world initialized its empty placeholder')
    console.log('PASS flat import: one real record is readable and the copied empty placeholder stays byte-identical through import and play.')
  }
}

async function legacyUpgradeStaging () {
  const cmd = promisify(execFile)
  for (const [version, dataVersion] of [['1.16.5', 2586], ['1.21.4', 4189]]) {
    const source = join(root, `upgrade-source-${version}`)
    const dest = join(root, `upgrade-staging-${version}`)
    const nested = join(source, 'DIM-1', 'region')
    await mkdir(nested, { recursive: true })
    await mkdir(join(source, 'empty'))
    const level = gzipSync(nbt.writeUncompressed({
      type: 'compound',
      name: '',
      value: { Data: { type: 'compound', value: { DataVersion: { type: 'int', value: dataVersion } } } }
    }))
    const lock = Buffer.from('source only')
    const region = Buffer.alloc(8192)
    await writeFile(join(source, 'level.dat'), level)
    await writeFile(join(source, 'session.lock'), lock)
    await writeFile(join(nested, 'r.-1.2.mca'), region)
    const { stdout } = await cmd(binary, ['world-upgrade-prepare', source, dest], { timeout: 15_000 })
    assert.ok(stdout.includes(`Copied Java ${version} world`))
    const world = join(dest, 'world')
    assert.deepEqual(await readdir(dest), ['world'])
    assert.deepEqual(await readdir(join(world, 'empty')), [])
    assert.deepEqual(await readFile(join(world, 'level.dat')), level)
    assert.deepEqual(await readFile(join(world, 'DIM-1', 'region', 'r.-1.2.mca')), region)
    await assert.rejects(stat(join(world, 'session.lock')), { code: 'ENOENT' })
    assert.deepEqual(await readFile(join(source, 'session.lock')), lock)
    assert.deepEqual(await readFile(join(source, 'level.dat')), level)
    assert.deepEqual(await readFile(join(nested, 'r.-1.2.mca')), region)
  }
  console.log('PASS legacy upgrade staging: CLI copied both synthetic legacy worlds, including nested and empty directories, without modifying the source or starting Java.')
}

async function persistedSpawnRotation () {
  const cwd = await setup('spawn-rotation', true)
  let server = await start(cwd)
  await stop(server)
  const levelPath = join(cwd, worldDir, 'level.dat')
  async function setAngles (yaw, pitch) {
    const level = nbt.parseUncompressed(gunzipSync(await readFile(levelPath)))
    const spawn = level.value.Data.value.spawn.value
    spawn.yaw = { type: 'float', value: yaw }
    spawn.pitch = { type: 'float', value: pitch }
    await writeFile(levelPath, gzipSync(nbt.writeUncompressed(level)))
  }

  async function watch (version, username, spawnAngles, playerAngles) {
    const visitor = openClient(server.port, version, username)
    let spawn, position
    visitor.client.once('spawn_position', packet => { spawn = packet })
    visitor.client.once('position', packet => { position = packet })
    try {
      await until(() => spawn && position && visitor.centerChunkReady,
        `${version}: did not receive spawn state and terrain`, () => visitor.error && new Error(visitor.error))
      const [yaw, pitch] = spawnAngles
      assert.deepEqual([position.yaw, position.pitch], playerAngles, `${version}: player rotation`)
      if (version === '1.16.5') {
        assert.ok(spawn.location)
        assert.equal(spawn.angle, undefined)
      } else if (version === '1.21.4') {
        assert.equal(spawn.angle, yaw)
        assert.equal(spawn.pitch, undefined)
      } else {
        assert.equal(spawn.globalPos.dimensionName, 'minecraft:overworld')
        assert.deepEqual([spawn.yaw, spawn.pitch], [yaw, pitch])
      }
    } finally { visitor.client.end('spawn fixture finished') }
  }

  const original = [67.5, -12.25]
  await setAngles(...original)
  server = await start(cwd)
  for (const [i, version] of versions.entries()) await watch(version, `Spawn${i}`, original, original)
  await stop(server)
  const revised = [-91.25, 30]
  await setAngles(...revised)
  server = await start(cwd)
  await watch('1.21.11', 'Spawn2', revised, original)
  await watch('1.21.11', 'SpawnFresh', revised, revised)
  await stop(server)
  const saved = nbt.parseUncompressed(gunzipSync(await readFile(levelPath))).value.Data.value.spawn.value
  assert.deepEqual([saved.yaw.value, saved.pitch.value], revised)
  console.log('PASS spawn rotation: managed level.dat drives each version’s spawn packet and new-player pose; returning profile keeps its own pose.')
}

async function staleSavePlaceholder () {
  const cwd = await setup('stale-save-placeholder', true)
  let server = await start(cwd)
  const point = new Vec3(1, 16, 1)
  let bot = await joinPlayer(server, '1.21.11', 'StaleWriter')
  server.proc.stdin.write('setblock 1 16 1 glass\n')
  await until(() => bot.blockAt(point)?.name === 'glass', 'Seed edit missing', () => bot.storageError)
  await stop(server)

  const path = join(cwd, worldDir, 'region', 'r.0.0.mca')
  regionRecord(await readFile(path), 0)
  server = await start(cwd)
  bot = await joinPlayer(server, '1.21.11', 'StaleWriter')
  await until(() => bot.blockAt(point)?.name === 'glass', 'Seed was not loaded from disk', () => bot.storageError)

  // Simulate an out-of-band replacement on disposable test data. That is not
  // a supported way to administer a running world; the writer must fail closed.
  await writeFile(path, Buffer.alloc(0))
  server.proc.stdin.write('setblock 1 16 1 air\n')
  await until(() => server.done, 'Server did not stop after the stale save', () => server.error)
  assert.ok((await server.closed).code > 0)
  assert.ok(server.lines.some(line => /changed on disk; reload it instead of overwriting/.test(line)),
    'Expected the controlled stale-revision storage error')
  assert.equal((await stat(path)).size, 0, 'A refused save initialized the replacement placeholder')
  console.log('PASS stale save: controlled conflict leaves the replacement zero-byte region untouched.')
}

async function verticalStorage () {
  const cwd = await setup('vertical', true)
  let server = await start(cwd)
  await joinPlayer(server, '1.21.11', 'HeightWriter')
  const x = spot.x
  const z = spot.z
  const edited = [[-64, 'andesite'], [254, 'diorite'], [255, 'granite'], [256, 'glass'], [319, 'stone']]
  for (const [y, name] of [[-65, 'glass'], [320, 'glass'], ...edited]) {
    server.proc.stdin.write(`setblock ${x} ${y} ${z} ${name}\n`)
  }
  await until(() => server.lines.filter(line => line.includes("outside this world's build height")).length === 2,
    'Commands at both out-of-bounds heights must be refused', () => server.error)
  await stop(server)

  server = await start(cwd)
  for (const [i, version] of versions.entries()) {
    const bot = await joinPlayer(server, version, `Height${i}`)
    const cases = version === '1.16.5' ? edited.filter(([y]) => y >= 0 && y <= 255) : edited
    for (const [y, name] of cases) {
      assert.equal(bot.blockAt(new Vec3(x, y, z))?.name, name,
        `${version}: edited world height ${y} was omitted or shifted after disk reload`)
    }
    for (const [y, expected] of [[0, 'bedrock'], [252, 'air'], [253, 'air']]) {
      assert.equal(bot.blockAt(new Vec3(x, y, z))?.name, expected,
        `${version}: invisible/out-of-range states aliased into untouched height ${y}`)
    }
    bot.quit()
  }
  await stop(server)
  console.log('PASS height bounds: modern clients restore both legal extremes, legacy sees its unshifted 0–255 slice and out-of-bounds writes are rejected.')
}

async function levelOwnership () {
  for (const [label, marker, refusal] of [
    ['lock', '.morecore-session.lock', /session lock changed or disappeared/],
    ['owner', '.morecore-owner-v1', /owner marker does not match level.dat/]
  ]) {
    const cwd = await setup('fence-' + label, true)
    const save = join(cwd, worldDir)
    const level = join(save, 'level.dat')
    const record = join(save, marker)
    const server = await start(cwd)
    const before = await readFile(level)
    const original = await readFile(record)
    const replacement = label === 'lock'
      ? Buffer.from('replacement session, preserve exactly\n')
      : Buffer.alloc(32, original[0] === 97 ? 98 : 97)
    await writeFile(record, replacement)
    server.proc.stdin.end('time set 17300\nstop\n')
    await until(() => server.done, 'Ownership-fenced server did not stop', () => server.error)
    assert.ok((await server.closed).code > 0, 'Metadata save did not refuse replaced ' + label)
    assert.ok(server.lines.some(line => refusal.test(line)), server.lines.join('\n'))
    assert.ok(server.lines.some(line => /world storage could not finish/i.test(line)), 'Missing controlled disk error')
    assert.deepEqual(await readFile(level), before)
    assert.deepEqual(await readFile(record), replacement)
    if (label === 'lock') await rm(record)
    else await writeFile(record, original)
    await stop(await start(cwd))
    console.log(`PASS level metadata checkpoint: replaced ${label} was refused, bytes preserved, owned restart recovered.`)
  }
}

try {
  const cwd = await setup('persistent', true)
  let server = await start(cwd)
  const builder = await joinPlayer(server, '1.21.11', 'Builder')
  await placeLog(builder)
  await setTime(server, builder)
  await stop(server)

  const save = join(cwd, worldDir)
  assert.ok((await stat(join(save, 'level.dat'))).size > 0, 'Missing level metadata')
  assert.ok((await readdir(join(save, 'region'))).includes('r.-1.0.mca'), 'Negative region file was not saved')

  server = await start(cwd)
  for (const [i, version] of versions.entries()) {
    const bot = await joinPlayer(server, version, i)
    assert.equal(bot.blockAt(spot)?.name, 'oak_log', `${version}: edited block lost after restarting`)
    assert.equal(bot.blockAt(spot).getProperties().axis, 'y', `${version}: edited block state lost after restarting`)
    await until(() => inFixtureTime(bot), `${version}: level time was not restored`)
    bot.quit()
    console.log(`PASS ${version}: restarted on the same save, received the edited block state and world time.`)
  }
  await stop(server)

  const transient = await setup('default')
  server = await start(transient)
  await placeLog(await joinPlayer(server, '1.21.11', 'Transient'))
  await stop(server)
  await assert.rejects(stat(join(transient, worldDir)), { code: 'ENOENT' })
  server = await start(transient)
  const ephemeral = await joinPlayer(server, '1.21.11', 'Ephemeral')
  assert.equal(ephemeral.blockAt(spot)?.name, 'air', 'Default world unexpectedly restored the edited block')
  await stop(server)
  console.log('PASS default: temporary world creates no save directory or lasting block edits.')

  const unowned = await setup('unowned', true)
  const unownedPath = join(unowned, worldDir, 'level.dat')
  await mkdir(dirname(unownedPath))
  const original = Buffer.from('not a MoreCore-managed world fixture\n')
  await writeFile(unownedPath, original)
  server = launch(unowned)
  await until(() => server.done, 'Server did not reject an unowned save', () => server.error)
  assert.ok((await server.closed).code > 0, 'Unowned save did not fail startup')
  assert.equal(server.ready, false, 'Server reported ready despite an unowned save')
  assert.deepEqual(await readFile(unownedPath), original, 'Unowned save was modified')
  console.log('PASS protection: unowned pre-existing world was rejected without replacing its files.')

  // Simulate the truncated on-disk header while the managed world is offline.
  const regionPath = join(save, 'region', 'r.-1.0.mca')
  const corrupt = (await readFile(regionPath)).subarray(0, 4096)
  assert.equal(corrupt.length, 4096)
  await writeFile(regionPath, corrupt)
  server = await start(cwd)
  const visitor = openClient(server.port, '1.21.11', 'CorruptVisitor')
  try {
    await until(() => server.done, 'Server did not stop when visiting the corrupt chunk', () => server.error)
    assert.ok((await server.closed).code > 0, 'Corrupt chunk did not fail the server cleanly')
    assert.ok(server.lines.some(line => /world storage could not finish/i.test(line)), 'Missing controlled disk error')
    assert.deepEqual(await readFile(regionPath), corrupt, 'Corrupt region was modified')
  } finally {
    if (!visitor.ended) visitor.client.end('storage test finished')
  }
  console.log('PASS protection: corrupt region stopped the server and its bytes stayed unchanged.')

  if (process.env.MC_STORAGE_BOUNDARIES === '1') await boundaryStorage()
  if (process.env.MC_STORAGE_LZ4 === '1') await boundaryStorage('lz4')
  if (process.env.MC_STORAGE_LZ4_INSPECT === '1') await boundaryStorage('inspect')
  if (process.env.MC_STORAGE_EXTERNAL === '1') await boundaryStorage('external')
  if (process.env.MC_STORAGE_EXTERNAL_INSPECT === '1') await boundaryStorage('external-inspect')
  if (process.env.MC_STORAGE_DUPLICATE_CHUNK_KEYS === '1') await boundaryStorage('duplicate-keys')
  if (process.env.MC_STORAGE_VERTICAL_BOUNDS === '1') await verticalStorage()
  if (process.env.MC_STORAGE_EMPTY_REGION === '1') await emptyRegionStorage()
  if (process.env.MC_STORAGE_IMPORT_PLACEHOLDER === '1') await importPlaceholderStorage()
  if (process.env.MC_STORAGE_IMPORT_SEED === '1') await importPlaceholderStorage(-9223372036854775631n)
  if (process.env.MC_STORAGE_UPGRADE_STAGING === '1') await legacyUpgradeStaging()
  if (process.env.MC_STORAGE_SPAWN_ROTATION === '1') await persistedSpawnRotation()
  if (process.env.MC_STORAGE_STALE_PLACEHOLDER === '1') await staleSavePlaceholder()
  if (process.env.MC_STORAGE_LEVEL_OWNERSHIP === '1') await levelOwnership()
} catch (error) {
  if (running) console.error(running.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) bot.quit()
  if (running && !running.done) await stop(running, false)
  await rm(root, { recursive: true, force: true })
}
