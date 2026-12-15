// Exercise the native offline import CLI on an owned synthetic Anvil fixture.
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { deflateSync, gunzipSync, gzipSync } from 'node:zlib'
import nbt from 'prismarine-nbt'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient } from './local-client.mjs'

const binary = process.env.MC_PREGEN_IMPORT_BINARY
  ? resolve(process.env.MC_PREGEN_IMPORT_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const root = await mkdtemp(join(tmpdir(), 'mc-local-pregen-import-'))
const source = join(root, 'source')
const dataVersion = 4671
const sector = 4096
const yaw = -27.25
const pitch = 11.5

function dimension (type, settings, biomeType, preset) {
  const biome = { type: nbt.string(biomeType) }
  if (preset) biome.preset = nbt.string(preset)
  return nbt.comp({
    type: nbt.string(type),
    generator: nbt.comp({
      type: nbt.string('minecraft:noise'),
      settings: nbt.string(settings),
      biome_source: nbt.comp(biome)
    })
  })
}

const levelWithSettings = (overworld, nether = 'minecraft:nether', fixedBiome) => gzipSync(nbt.writeUncompressed(nbt.comp({
  Data: nbt.comp({
    DataVersion: nbt.int(dataVersion),
    LevelName: nbt.string('Offline import fixture'),
    Time: nbt.long([0, 1]),
    DayTime: nbt.long([0, 2]),
    GameType: nbt.int(0),
    spawn: nbt.comp({
      dimension: nbt.string('minecraft:overworld'),
      pos: nbt.intArray([32, 80, 3]),
      yaw: nbt.float(yaw),
      pitch: nbt.float(pitch)
    }),
    WorldGenSettings: nbt.comp({
      seed: nbt.long([0, 42]),
      dimensions: nbt.comp({
        'minecraft:overworld': fixedBiome
          ? nbt.comp({
              type: nbt.string('minecraft:overworld'),
              generator: nbt.comp({
                type: nbt.string('minecraft:noise'),
                settings: nbt.string(overworld),
                biome_source: nbt.comp({ type: nbt.string('minecraft:fixed'), biome: nbt.string(fixedBiome) })
              })
            })
          : dimension('minecraft:overworld', overworld, 'minecraft:multi_noise', 'minecraft:overworld'),
        'minecraft:the_nether': dimension('minecraft:the_nether', nether, 'minecraft:multi_noise', 'minecraft:nether'),
        'minecraft:the_end': dimension('minecraft:the_end', 'minecraft:end', 'minecraft:the_end')
      })
    })
  })
})))
const level = levelWithSettings('minecraft:overworld')

function worldBorder (centerX, size, moving) {
  return gzipSync(nbt.writeUncompressed(nbt.comp({
    DataVersion: nbt.int(dataVersion),
    data: nbt.comp({
      center_x: nbt.double(centerX),
      center_z: nbt.double(0),
      damage_per_block: nbt.double(0.2),
      warning_time: nbt.int(15),
      size: nbt.double(size),
      safe_zone: nbt.double(5),
      warning_blocks: nbt.int(5),
      lerp_target: nbt.double(moving ? size + 8 : size),
      lerp_time: nbt.long([0, moving ? 2500 : 0])
    })
  })))
}

function syntheticRegion (bottom, floor, chunkX = 0, chunkZ = 0, slot = 0, extraFields = {}) {
  const payload = nbt.writeUncompressed(nbt.comp({
    DataVersion: nbt.int(dataVersion),
    xPos: nbt.int(chunkX),
    zPos: nbt.int(chunkZ),
    yPos: nbt.int(bottom),
    Status: nbt.string('minecraft:full'),
    sections: nbt.list(nbt.comp([{
      Y: nbt.byte(4),
      block_states: nbt.comp({ palette: nbt.list(nbt.comp([{ Name: nbt.string(floor) }])) })
    }])),
    ...extraFields
  }))
  assert.ok(payload.length + 5 <= sector)
  const region = Buffer.alloc(3 * sector)
  region.writeUInt32BE((2 << 8) | 1, slot * 4)
  region.writeUInt32BE(payload.length + 1, 2 * sector)
  region[2 * sector + 4] = 3
  payload.copy(region, 2 * sector + 5)
  return region
}
const region = syntheticRegion(-4, 'minecraft:deepslate')

// Generated from this fixture's raw NBT using LZ4BlockOutputStream from lz4-java 1.8.1.
// The pinned raw digest prevents a fixture change from silently testing a different chunk.
const javaLz4RawHash = '10ae9a01aba60478f6926fe0e7f4cebc90d164ee65ecef3abd11cc09ddf001ff'
const javaLz4 = Buffer.from('TFo0QmxvY2smlAAAAKIAAADZPKIN8A8KAAADAAtEYXRhVmVyc2lvbgAAEj8DAAR4UG9zAAAdACYEegsA8UB5UG9z/////AgABlN0YXR1cwAObWluZWNyYWZ0OmZ1bGwJAAhzZWN0aW9ucwoAAAABAQABWQQKAAxibG9ja19zdGF0ZXMJAAdwYWxldHRlIwCWCAAETmFtZQATSgDQZGVlcHNsYXRlAAAAAExaNEJsb2NrFgAAAAAAAAAAAAAAAA==', 'base64')

// Preserve normal Anvil slot and allocation metadata; only the declared record bytes change.
function encodeSingleRegionRecord (uncompressed, format, extra = Buffer.alloc(0)) {
  const offset = 2 * sector
  const stop = offset + 4 + uncompressed.readUInt32BE(offset)
  const raw = uncompressed.subarray(offset + 5, stop)
  let canonical
  if (format === 4) {
    assert.equal(createHash('sha256').update(raw).digest('hex'), javaLz4RawHash)
    canonical = javaLz4
  } else {
    assert.ok(format === 1 || format === 2)
    canonical = format === 1 ? gzipSync(raw) : deflateSync(raw)
  }
  const encoded = Buffer.concat([canonical, extra])
  assert.ok(encoded.length + 5 <= sector)
  const result = Buffer.from(uncompressed)
  result.fill(0, offset)
  result.writeUInt32BE(encoded.length + 1, offset)
  result[offset + 4] = format
  encoded.copy(result, offset + 5)
  return result
}


function run (args, status) {
  const result = spawnSync(binary, args, { cwd: root, encoding: 'utf8', timeout: 15_000 })
  assert.ifError(result.error)
  assert.equal(result.signal, null)
  assert.equal(result.status, status, result.stderr || result.stdout)
  return result
}

function at (x, y, z, destination) {
  return ['world-import', '--pregen-only', '--dimension', 'overworld', '--spawn', String(x), String(y), String(z), source, destination]
}

function groupAt (overworld, endY, destination) {
  const args = ['world-import', '--pregen-only', '--multiworld']
  if (overworld) args.push('--overworld-spawn', ...overworld.map(String))
  return [...args, '--nether-spawn', '5', '80', '3', '--end-spawn', '6', String(endY), '3', source, destination]
}

async function absent (path) {
  await assert.rejects(readFile(path), { code: 'ENOENT' })
}

async function savedTerrainLogin (version, corruptControl = false) {
  const name = 'SavedTerrain'
  const uuid = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  uuid[6] = (uuid[6] & 15) | 48
  uuid[8] = (uuid[8] & 63) | 128
  const hex = uuid.toString('hex')
  const file = `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}.dat`
  const pos = [528.25, 80, 3.75] // chunk 33, slot 1 in region (1,0)
  const record = gzipSync(nbt.writeUncompressed(nbt.comp({
    DataVersion: nbt.int(dataVersion),
    UUID: nbt.intArray([0, 4, 8, 12].map(i => uuid.readInt32BE(i))),
    Pos: nbt.list(nbt.double(pos)),
    Rotation: nbt.list(nbt.float([0, 0])),
    Dimension: nbt.string('minecraft:overworld')
  })))
  const out = join(root, `saved-terrain-login-${version}`)
  run(at(3, 80, 3, out), 0)
  const base = join(out, 'morecore-world')
  const players = join(base, 'playerdata')
  const target = join(base, 'region', 'r.1.0.mca')
  await mkdir(players, { recursive: true })
  await writeFile(join(players, file), record)
  await writeFile(join(out, 'eula.txt'), 'eula=true\n')
  await writeFile(join(out, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n')

  async function check (expected) {
    const proc = spawn(binary, [], { cwd: out, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' } })
    let port
    let done = false
    let ended = false
    let error
    let bot
    const lines = []
    const stopped = new Promise(resolve => {
      proc.once('error', e => { error = e })
      proc.once('close', (code, signal) => {
        ended = true
        resolve({ code, signal })
      })
    })
    for (const stream of [proc.stdout, proc.stderr]) {
      createInterface({ input: stream }).on('line', line => {
        lines.push(line)
        const found = line.match(/127\.0\.0\.1:(\d+)/)
        if (/server on|Listening on/i.test(line) && found) port = Number(found[1])
        if (line.includes('Done (')) done = true
      })
    }
    const wait = async (test, label) => {
      const deadline = performance.now() + 15000
      while (performance.now() < deadline) {
        if (error || ended) throw error ?? new Error(lines.join('\n'))
        if (test()) return
        await sleep(25)
      }
      throw new Error(`${label}: ${bot?.error ?? ''}\n${lines.join('\n')}`)
    }
    try {
      await wait(() => done && port, 'did not bind')
      bot = openClient(port, version, name)
      if (expected === 'restored') {
        await wait(() => bot.joined && bot.centerChunkReady, 'saved player did not join the restored terrain')
        assert.deepEqual([bot.x, bot.z], [pos[0], pos[2]])
      } else {
        await wait(() => bot.ended, 'saved player was not disconnected')
        assert.equal(bot.joined, false)
        assert.match(bot.error, expected === 'corrupt'
          ? /Could not read the terrain at your saved position/
          : /The chunk at your saved position is not imported/)
      }
    } finally {
      if (bot && !bot.ended) bot.client.end('fixture complete')
      if (!ended && !error) {
        proc.stdin.on('error', () => {})
        proc.stdin.end('stop\n')
      }
      const timer = setTimeout(() => proc.kill('SIGKILL'), 10000)
      try {
        assert.deepEqual(await stopped, { code: 0, signal: null })
      } finally {
        clearTimeout(timer)
      }
    }
  }

  await check('missing')
  assert.deepEqual(await readFile(join(players, file)), record)
  await absent(target)
  if (corruptControl) {
    const broken = Buffer.from('broken region header')
    await writeFile(target, broken)
    await check('corrupt')
    assert.deepEqual(await readFile(target), broken)
    assert.deepEqual(await readFile(join(players, file)), record)
    console.log(`Saved terrain login ${version}: corrupt region refused without terrain or playerdata rewrite.`)
  }
  // Reintroduce the exact imported record offline, then retry with the same UUID.
  await writeFile(target, syntheticRegion(-4, 'minecraft:deepslate', 33, 0, 1))
  await check('restored')
  console.log(`Saved terrain login ${version}: absent exact chunk refused without playerdata write; same UUID restored exact coordinates after offline terrain recovery.`)
}

try {
  await mkdir(join(source, 'region'), { recursive: true })
  await writeFile(join(source, 'level.dat'), level)
  await writeFile(join(source, 'region', 'r.0.0.mca'), region)
  if (process.env.MC_PREGEN_SAVED_TERRAIN_LOGIN === '1') await savedTerrainLogin('1.21.11')
  if (process.env.MC_PREGEN_SAVED_TERRAIN_LOGIN === 'all') {
    for (const version of ['1.16.5', '1.21.4', '1.21.11']) {
      await savedTerrainLogin(version, version === '1.21.11')
    }
  }
  const initial = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(initial, /Pregen-only level metadata: prerequisite passed/)
  assert.match(initial, /chunk records: 1; deep: 1 valid payloads, 0 skipped/)
  const pendingRetrogen = syntheticRegion(-4, 'minecraft:deepslate', 0, 0, 0, {
    below_zero_retrogen: nbt.comp({
      target_status: nbt.string('minecraft:heightmaps'),
      missing_bedrock: nbt.longArray([[0, 1]])
    })
  })
  const pendingTarget = join(root, 'pending-retrogen-copy')
  const sourceAnvil = join(source, 'region', 'r.0.0.mca')
  await writeFile(sourceAnvil, pendingRetrogen)
  const retrogenReport = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(retrogenReport, /readiness: FULL records retain below_zero_retrogen; import refuses/)
  assert.match(retrogenReport, /FULL records with below_zero_retrogen: 1/)
  assert.doesNotMatch(retrogenReport, /minecraft:overworld readiness: canonical finished metadata found/)
  assert.deepEqual(await readFile(sourceAnvil), pendingRetrogen)
  assert.match(run(['world-check-spawn', 'overworld', '3', '80', '3', source], 1).stderr,
    /finished terrain contains below_zero_retrogen/)
  assert.match(run(at(3, 80, 3, pendingTarget), 1).stderr, /finished terrain contains below_zero_retrogen/)
  await assert.rejects(readdir(pendingTarget), { code: 'ENOENT' })
  assert.deepEqual(await readFile(sourceAnvil), pendingRetrogen)
  const externalRetrogen = Buffer.from(pendingRetrogen)
  const externalBefore = pendingRetrogen.subarray(2 * sector + 5, 2 * sector + 4 + pendingRetrogen.readUInt32BE(2 * sector))
  externalRetrogen.fill(0, 2 * sector)
  externalRetrogen.writeUInt32BE(1, 2 * sector)
  externalRetrogen[2 * sector + 4] = 0x83
  const externalRetrogenPath = join(source, 'region', 'c.0.0.mcc')
  await writeFile(sourceAnvil, externalRetrogen)
  await writeFile(externalRetrogenPath, externalBefore)
  const externalRetrogenReport = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(externalRetrogenReport, /readiness: FULL records retain below_zero_retrogen; import refuses/)
  assert.match(externalRetrogenReport, /FULL records with below_zero_retrogen: 1/)
  assert.match(externalRetrogenReport, /external sidecars: 1 present, 1 decoded/)
  assert.match(run(at(3, 80, 3, pendingTarget), 1).stderr, /finished terrain contains below_zero_retrogen/)
  await assert.rejects(readdir(pendingTarget), { code: 'ENOENT' })
  assert.deepEqual(await readFile(sourceAnvil), externalRetrogen)
  assert.deepEqual(await readFile(externalRetrogenPath), externalBefore)
  await rm(externalRetrogenPath)
  await writeFile(sourceAnvil, region)
  console.log('Contradictory FULL below-zero retrogen reported and rejected for inline and external records; source bytes unchanged.')

  const duplicateSections = syntheticRegion(-4, 'minecraft:deepslate', 0, 0, 0, {
    sections: nbt.list(nbt.comp([4, 4].map(y => ({
      Y: nbt.byte(y),
      block_states: nbt.comp({ palette: nbt.list(nbt.comp([{ Name: nbt.string('minecraft:deepslate') }])) })
    }))))
  })
  await writeFile(sourceAnvil, duplicateSections)
  const badLayoutReport = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(badLayoutReport, /readiness: incompatible section layout; import refuses/)
  assert.match(badLayoutReport, /FULL records with incompatible section layout: 1/)
  const badLayoutDestination = join(root, 'duplicate-section-destination')
  assert.match(run(at(3, 80, 3, badLayoutDestination), 1).stderr, /duplicate or out-of-range section Y/)
  await assert.rejects(readdir(badLayoutDestination), { code: 'ENOENT' })
  assert.deepEqual(await readFile(sourceAnvil), duplicateSections)
  await writeFile(sourceAnvil, region)
  console.log('Duplicate section Y: inspection and import agree; no destination or source change.')

  const unknownBiome = syntheticRegion(-4, 'minecraft:deepslate', 0, 0, 0, {
    sections: nbt.list(nbt.comp([{
      Y: nbt.byte(4),
      block_states: nbt.comp({ palette: nbt.list(nbt.comp([{ Name: nbt.string('minecraft:deepslate') }])) }),
      biomes: nbt.comp({ palette: nbt.list(nbt.string(['fixture:unknown'])) })
    }]))
  })
  await writeFile(sourceAnvil, unknownBiome)
  const badBiomeReport = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(badBiomeReport, /readiness: incompatible biome section data; import refuses/)
  assert.match(badBiomeReport, /FULL records with incompatible biome section data: 1/)
  const badBiomeDestination = join(root, 'unknown-biome-destination')
  assert.match(run(at(3, 80, 3, badBiomeDestination), 1).stderr, /unknown biome: fixture:unknown/)
  await assert.rejects(readdir(badBiomeDestination), { code: 'ENOENT' })
  assert.deepEqual(await readFile(sourceAnvil), unknownBiome)
  await writeFile(sourceAnvil, region)
  console.log('Unknown biome palette: read-only inspection and pregen refusal agree; source unchanged.')

  const spawnCheck = (dimension, y, code) => run(['world-check-spawn', dimension, '3', String(y), '3', source], code)
  assert.match(spawnCheck('overworld', 80, 0).stdout, /Spawn 3, 80, 3 in minecraft:overworld.*No files written/)
  assert.match(spawnCheck('overworld', 79, 1).stderr, /feet are blocked by minecraft:deepslate/)
  assert.match(spawnCheck('overworld', 319, 1).stderr, /allowed Y is -63\.\.=318/)
  assert.match(spawnCheck('custom', 80, 2).stderr, /Usage: morecore world-check-spawn/)
  assert.deepEqual((await readdir(source)).sort(), ['level.dat', 'region'])
  assert.deepEqual(await readFile(join(source, 'level.dat')), level)
  assert.deepEqual(await readFile(join(source, 'region', 'r.0.0.mca')), region)
  assert.match(run(['world-check-spawn', '--saved', source], 1).stderr,
    /saved Overworld spawn 32, 80, 3.*not in a fully generated chunk/)
  const missingSavedSpawnReport = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(missingSavedSpawnReport,
    /Implicit Overworld spawn prerequisite blocked: saved Overworld spawn 32, 80, 3.*not in a fully generated chunk/)
  assert.match(missingSavedSpawnReport, /minecraft:overworld readiness: canonical finished metadata found/)
  assert.doesNotMatch(run(['world-inspect', source], 0).stdout, /Implicit Overworld spawn prerequisite/)
  assert.deepEqual(await readFile(join(source, 'level.dat')), level)
  assert.deepEqual(await readFile(sourceAnvil), region)
  const savedLevelAtKnownChunk = nbt.parseUncompressed(gunzipSync(level))
  savedLevelAtKnownChunk.value.Data.value.spawn.value.pos = nbt.intArray([3, 79, 3])
  await writeFile(join(source, 'level.dat'), gzipSync(nbt.writeUncompressed(savedLevelAtKnownChunk)))
  assert.match(run(['world-check-spawn', '--saved', source], 0).stdout,
    /Saved Overworld spawn 3, 79, 3 has a fully generated chunk.*Landing safety.*not checked/)
  assert.match(run(['world-inspect', '--deep', source], 0).stdout,
    /Implicit Overworld spawn prerequisite passed: Saved Overworld spawn 3, 79, 3 has a fully generated chunk.*Landing safety.*not checked/)
  assert.match(spawnCheck('overworld', 79, 1).stderr, /feet are blocked/)
  const savedBadRegion = join(source, 'region', 'r.0.0.mca')
  const badBlockRegion = syntheticRegion(-4, 'minecraft:not_a_block')
  await writeFile(savedBadRegion, badBlockRegion)
  const badBlockReport = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(badBlockReport, /readiness: incompatible block section data; import refuses/)
  assert.match(badBlockReport, /FULL records with incompatible block section data: 1/)
  assert.match(run(['world-check-spawn', '--saved', source], 1).stderr,
    /unknown block or property: minecraft:not_a_block/)
  const badSavedImport = join(root, 'bad-saved-import')
  assert.match(run(['world-import', '--pregen-only', source, badSavedImport], 1).stderr,
    /unknown block or property: minecraft:not_a_block/)
  await absent(badSavedImport)
  assert.deepEqual(await readFile(savedBadRegion), badBlockRegion)
  await writeFile(savedBadRegion, region)
  console.log("Unknown block palette: inspection and import agree; source unchanged.")
  await writeFile(join(source, 'level.dat'), level)
  assert.match(run(['world-check-spawn', '--column', 'overworld', '3', '3', source], 0).stdout,
    /Highest supported spawn in this column: 3 80 3.*No files written/)
  assert.match(run(['world-check-spawn', '--column', 'overworld', '-1', '3', source], 1).stderr,
    /not in a fully generated chunk/)
  assert.match(run(['world-check-spawn', '--near', 'overworld', '3', '65', '3', source], 0).stdout,
    /Nearest supported spawn in this chunk: 3 80 3.*No files written/)
  assert.match(run(['world-check-spawn', '--near', 'overworld', '-1', '65', '3', source], 1).stderr,
    /not in a fully generated chunk/)
  const implicit = join(root, 'implicit')
  assert.match(run(['world-import', '--pregen-only', source, implicit], 1).stderr, /not in a fully generated chunk/)
  await absent(implicit)
  console.log('Default import independently rejected the saved spawn outside available terrain.')

  const obstructed = join(root, 'obstructed')
  assert.match(run(at(3, 79, 3, obstructed), 1).stderr, /spawn 3, 79, 3 in minecraft:overworld.*feet are blocked by minecraft:deepslate/)
  await absent(obstructed)
  const outside = join(root, 'outside')
  assert.match(run(at(16, 80, 3, outside), 1).stderr, /chunk 1, 0.*no record in r\.0\.0\.mca/)
  await absent(outside)
  const missingRegion = join(root, 'missing-region')
  assert.match(run(at(-16, 80, 3, missingRegion), 1).stderr, /chunk -1, 0.*no record in r\.-1\.0\.mca/)
  await absent(missingRegion)

  for (const [label, format] of [['gzip', 1], ['zlib', 2]]) {
    const canonical = encodeSingleRegionRecord(region, format)
    await writeFile(savedBadRegion, canonical)
    assert.match(run(['world-inspect', '--deep', source], 0).stdout, /deep: 1 valid payloads/)
    assert.match(spawnCheck('overworld', 80, 0).stdout, /Spawn 3, 80, 3/)
    const conforming = join(root, `exact-${label}`)
    assert.match(run(at(3, 80, 3, conforming), 0).stdout, /Imported 1/)
    assert.deepEqual(await readFile(join(conforming, 'morecore-world', 'region', 'r.0.0.mca')), canonical)

    const wrong = encodeSingleRegionRecord(region, format, Buffer.from('not part of the stream'))
    await writeFile(savedBadRegion, wrong)
    const malformed = join(root, `trailing-${label}`)
    assert.match(run(['world-inspect', '--deep', source], 1).stderr,
      /unexpected bytes after the Anvil compressed stream/)
    assert.match(spawnCheck('overworld', 80, 1).stderr,
      /unexpected bytes after the (Gzip|Zlib) Anvil chunk stream/)
    assert.match(run(at(3, 80, 3, malformed), 1).stderr,
      /unexpected bytes after the (Gzip|Zlib) Anvil chunk stream/)
    await absent(malformed)
    assert.deepEqual(await readFile(savedBadRegion), wrong)
  }
  const sidecarPath = join(source, 'region', 'c.0.0.mcc')
  for (const [label, marker, external, counts] of [
    ['lz4-inline', 4, false, 'gzip 0, zlib 0, raw 0, Java LZ4 1'],
    ['lz4-external', 4, true, 'gzip 0, zlib 0, raw 0, Java LZ4 1'],
    ['gzip-external', 1, true, 'gzip 1, zlib 0, raw 0, Java LZ4 0'],
    ['zlib-external', 2, true, 'gzip 0, zlib 1, raw 0, Java LZ4 0']
  ]) {
    const inline = encodeSingleRegionRecord(region, marker)
    const offset = 2 * sector
    const payload = inline.subarray(offset + 5, offset + 4 + inline.readUInt32BE(offset))
    const encodedRegion = Buffer.from(inline)
    if (external) {
      encodedRegion.fill(0, offset)
      encodedRegion.writeUInt32BE(1, offset)
      encodedRegion[offset + 4] = 0x80 | marker
      await writeFile(sidecarPath, payload)
    }
    await writeFile(savedBadRegion, encodedRegion)
    function assertCodec (world) {
      const inspected = run(['world-inspect', '--deep', world], 0).stdout
      assert.ok(inspected.includes(`decoded codecs: ${counts}`), inspected)
      if (external) assert.match(inspected, /external sidecars: 1 present, 1 decoded, 0 missing/)
    }
    assertCodec(source)
    assert.match(spawnCheck('overworld', 80, 0).stdout, /Spawn 3, 80, 3/)
    const target = join(root, label)
    assert.match(run(at(3, 80, 3, target), 0).stdout, /Imported 1/)
    const copiedWorld = join(target, 'morecore-world')
    const copied = join(copiedWorld, 'region')
    assert.deepEqual(await readFile(join(copied, 'r.0.0.mca')), encodedRegion)
    assert.deepEqual(await readFile(savedBadRegion), encodedRegion)
    if (external) {
      assert.deepEqual(await readFile(join(copied, 'c.0.0.mcc')), payload)
      assert.deepEqual(await readFile(sidecarPath), payload)
      await rm(sidecarPath)
    } else {
      await absent(join(copied, 'c.0.0.mcc'))
    }
    assertCodec(copiedWorld)
  }
  await writeFile(savedBadRegion, region)
  console.log('Native Anvil framing: exact gzip/zlib and genuine Java LZ4 inline/external records copied byte-for-byte.')
  console.log('Native sidecar interop: gzip, zlib and Java LZ4 imports were independently re-inspected after removing the fixture sidecar from the source.')

  const safe = join(root, 'safe')
  assert.match(run(at(3, 80, 3, safe), 0).stdout, /Imported 1/)
  const configPath = join(safe, 'morecore.toml')
  const config = await readFile(configPath)
  assert.match(config.toString(), /generator = "pregen-only"/)
  const savedWorld = join(safe, 'morecore-world')
  const savedLevelPath = join(savedWorld, 'level.dat')
  const savedLevel = await readFile(savedLevelPath)
  const stored = nbt.simplify(nbt.parseUncompressed(gunzipSync(savedLevel))).Data.spawn
  assert.deepEqual(stored, { dimension: 'minecraft:overworld', pos: [3, 80, 3], yaw, pitch })
  const savedRegion = join(savedWorld, 'region', 'r.0.0.mca')
  assert.deepEqual(await readFile(savedRegion), region)
  await absent(join(safe, 'eula.txt'))

  assert.match(run(at(4, 80, 3, safe), 1).stderr, /destination already exists/)
  assert.deepEqual(await readFile(configPath), config)
  assert.deepEqual(await readFile(savedLevelPath), savedLevel)
  assert.deepEqual(await readFile(savedRegion), region)
  assert.deepEqual((await readdir(source)).sort(), ['level.dat', 'region'])
  assert.deepEqual(await readdir(join(source, 'region')), ['r.0.0.mca'])
  assert.deepEqual(await readFile(join(source, 'level.dat')), level)
  assert.deepEqual(await readFile(join(source, 'region', 'r.0.0.mca')), region)
  for (const [floor, ok] of [['orange_terracotta', true], ['mud', false]]) {
    const file = join(source, 'region', 'r.0.0.mca')
    const bytes = syntheticRegion(-4, `minecraft:${floor}`)
    await writeFile(file, bytes)
    const out = join(root, floor)
    const result = run(at(3, 80, 3, out), ok ? 0 : 1)
    if (ok) {
      assert.match(result.stdout, /Imported 1/)
      assert.deepEqual(await readFile(join(out, 'morecore-world', 'region', 'r.0.0.mca')), bytes)
    } else {
      assert.match(result.stderr, /floor minecraft:mud is not a supported safe surface/)
      await absent(out)
    }
    assert.deepEqual(await readFile(file), bytes)
    await writeFile(file, region)
  }
  // Same valid terrain as the inline record, now stored as an external uncompressed .mcc.
  const sourceMca = join(source, 'region', 'r.0.0.mca')
  const sourceMcc = join(source, 'region', 'c.0.0.mcc')
  const external = Buffer.from(region)
  const payload = region.subarray(2 * sector + 5, 2 * sector + 4 + region.readUInt32BE(2 * sector))
  external.fill(0, 2 * sector)
  external.writeUInt32BE(1, 2 * sector)
  external[2 * sector + 4] = 0x83
  await writeFile(sourceMca, external)
  const missingSidecar = join(root, 'missing-spawn-sidecar')
  assert.match(run(at(3, 80, 3, missingSidecar), 1).stderr, /missing referenced external terrain sidecar c\.0\.0\.mcc/)
  await absent(missingSidecar)
  await writeFile(sourceMcc, payload)
  const blockedExternal = join(root, 'blocked-external-spawn')
  assert.match(run(at(3, 79, 3, blockedExternal), 1).stderr, /feet are blocked by minecraft:deepslate/)
  await absent(blockedExternal)
  const safeExternal = join(root, 'safe-external-spawn')
  assert.match(run(at(3, 80, 3, safeExternal), 0).stdout, /Imported 1/)
  assert.deepEqual(await readFile(join(safeExternal, 'morecore-world', 'region', 'r.0.0.mca')), external)
  assert.deepEqual(await readFile(join(safeExternal, 'morecore-world', 'region', 'c.0.0.mcc')), payload)
  assert.deepEqual(await readFile(sourceMca), external)
  assert.deepEqual(await readFile(sourceMcc), payload)
  await rm(sourceMcc)
  await writeFile(sourceMca, region)
  console.log('Native spawn import: safe override on deepslate persisted; blocked, absent, and existing destinations refused; source bytes unchanged.')

  // Chunk (-33, -1) lies at local slot (31, 31) of region (-2, -1).
  // Keep the origin record present so accidental truncation or a wrong-region lookup cannot pass.
  const westInline = encodeSingleRegionRecord(syntheticRegion(-4, 'minecraft:deepslate', -33, -1, 1023), 1)
  const westOffset = 2 * sector
  const westPayload = westInline.subarray(westOffset + 5, westOffset + 4 + westInline.readUInt32BE(westOffset))
  const westExternal = Buffer.from(westInline)
  westExternal.fill(0, westOffset)
  westExternal.writeUInt32BE(1, westOffset)
  westExternal[westOffset + 4] = 0x81
  const westRegion = 'r.-2.-1.mca'
  const westSidecar = 'c.-33.-1.mcc'
  const westSource = name => join(source, 'region', name)
  await writeFile(westSource(westRegion), westExternal)
  await writeFile(westSource(westSidecar), westPayload)
  const westInspection = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(westInspection, /region headers: 2; chunk records: 2; deep: 2 valid payloads/)
  assert.match(westInspection, /decoded codecs: gzip 1, zlib 0, raw 1, Java LZ4 0/)
  assert.match(westInspection, /external sidecars: 1 present, 1 decoded, 0 missing/)
  assert.match(run(['world-check-spawn', 'overworld', '-525', '80', '-13', source], 0).stdout, /Spawn -525, 80, -13/)
  const westTarget = join(root, 'negative-last-slot')
  assert.match(run(at(-525, 80, -13, westTarget), 0).stdout, /Imported 2/)
  const westWorld = join(westTarget, 'morecore-world')
  const westSaved = nbt.simplify(nbt.parseUncompressed(gunzipSync(await readFile(join(westWorld, 'level.dat'))))).Data.spawn
  assert.deepEqual(westSaved.pos, [-525, 80, -13])
  for (const [name, expected] of [['r.0.0.mca', region], [westRegion, westExternal], [westSidecar, westPayload]]) {
    assert.deepEqual(await readFile(join(westWorld, 'region', name)), expected)
    assert.deepEqual(await readFile(westSource(name)), expected)
  }
  await rm(westSource(westRegion))
  await rm(westSource(westSidecar))
  assert.match(run(['world-inspect', '--deep', westWorld], 0).stdout, /external sidecars: 1 present, 1 decoded, 0 missing/)
  console.log('Native negative Anvil coordinates: external chunk -33,-1 resolved to slot 1023 in region -2,-1; origin region also preserved.')

  // An imported FULL sidecar and an unfinished inline chunk share the same region.
  const mixed = Buffer.alloc(4 * sector)
  external.copy(mixed)
  mixed.writeUInt32BE((3 << 8) | 1, 4)
  mixed.writeUInt32BE(0x12345678, sector)
  mixed.writeUInt32BE(0x23456789, sector + 4)
  const proto = nbt.writeUncompressed(nbt.comp({
    DataVersion: nbt.int(dataVersion),
    xPos: nbt.int(1),
    zPos: nbt.int(0),
    yPos: nbt.int(-4),
    Status: nbt.string('minecraft:features')
  }))
  mixed.writeUInt32BE(proto.length + 1, 3 * sector)
  mixed[3 * sector + 4] = 3
  proto.copy(mixed, 3 * sector + 5)
  await writeFile(sourceMca, mixed)
  await writeFile(sourceMcc, payload)
  assert.match(run(['world-inspect', '--deep', source], 0).stdout, /canonical FULL 1, known proto 1/)
  assert.match(spawnCheck('overworld', 80, 0).stdout, /Spawn 3, 80, 3/)
  const mixedTarget = join(root, 'sidecar-with-proto-neighbor')
  assert.match(run(at(3, 80, 3, mixedTarget), 0).stdout, /Imported 1.*omitted 1 known incomplete protochunks/)
  const mixedWorld = join(mixedTarget, 'morecore-world')
  const filtered = Buffer.from(mixed)
  filtered.fill(0, 4, 8)
  filtered.fill(0, sector + 4, sector + 8)
  assert.deepEqual(await readFile(join(mixedWorld, 'region', 'r.0.0.mca')), filtered)
  assert.deepEqual(await readFile(join(mixedWorld, 'region', 'c.0.0.mcc')), payload)
  const filteredReport = run(['world-inspect', '--deep', mixedWorld], 0).stdout
  assert.match(filteredReport, /canonical FULL 1, known proto 0/)
  assert.match(filteredReport, /external sidecars: 1 present, 1 decoded, 0 missing/)
  assert.deepEqual(await readFile(sourceMca), mixed)
  assert.deepEqual(await readFile(sourceMcc), payload)
  // The same proto is no longer omittable when stored externally, even
  // though the FULL external spawn still passes the point-only check.
  const externalProto = Buffer.from(mixed)
  externalProto.fill(0, 3 * sector)
  externalProto.writeUInt32BE(1, 3 * sector)
  externalProto[3 * sector + 4] = 0x83
  const protoSidecar = join(source, 'region', 'c.1.0.mcc')
  await writeFile(sourceMca, externalProto)
  await writeFile(protoSidecar, proto)
  const protoReport = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(protoReport, /readiness: unfinished external chunks; import refuses/)
  assert.match(protoReport, /known unfinished external chunks: 1/)
  assert.match(spawnCheck('overworld', 80, 0).stdout, /Spawn 3, 80, 3/)
  const externalProtoTarget = join(root, 'external-proto-refused')
  assert.match(run(at(3, 80, 3, externalProtoTarget), 1).stderr,
    /external terrain chunk 1, 0 is not fully generated/)
  await absent(join(externalProtoTarget, 'morecore.toml'))
  assert.deepEqual(await readFile(sourceMca), externalProto)
  assert.deepEqual(await readFile(sourceMcc), payload)
  assert.deepEqual(await readFile(protoSidecar), proto)
  await rm(protoSidecar)
  console.log('Deep inspection and import agree: external proto refused, source bytes unchanged.')
  await rm(sourceMcc)
  await writeFile(sourceMca, region)
  console.log('Native proto filtering: clears only the unfinished neighbor location and timestamp; FULL external source and copy stay readable.')

  const alternate = syntheticRegion(0, 'minecraft:stone')
  for (const dir of ['DIM-1', 'DIM1']) {
    await mkdir(join(source, dir, 'region'), { recursive: true })
    await writeFile(join(source, dir, 'region', 'r.0.0.mca'), alternate)
  }
  const implicitGroup = join(root, 'implicit-group')
  assert.match(run(groupAt(null, 80, implicitGroup), 1).stderr, /not in a fully generated chunk/)
  await absent(implicitGroup)
  const badEndGeometry = join(root, 'bad-end-geometry')
  assert.match(run(groupAt([4, 80, 3], 255, badEndGeometry), 1).stderr,
    /spawn 6, 255, 3 in minecraft:the_end: spawn needs space.*allowed Y is 1\.\.=254/)
  await absent(badEndGeometry)
  const endRegion = join(source, 'DIM1', 'region', 'r.0.0.mca')
  await rm(endRegion)
  const missingEnd = join(root, 'missing-end-region')
  assert.match(run(groupAt([4, 80, 3], 80, missingEnd), 1).stderr,
    /not in a fully generated chunk.*0, 0 in minecraft:the_end/)
  await absent(missingEnd)
  await writeFile(endRegion, alternate)
  const blockedGroup = join(root, 'blocked-group')
  assert.match(run(groupAt([4, 80, 3], 79, blockedGroup), 1).stderr, /clear feet\/head/)
  await absent(blockedGroup)
  const borders = new Map([
    ['', worldBorder(8, 320, false)],
    ['DIM-1', worldBorder(-16, 160, true)],
    ['DIM1', worldBorder(32, 640, false)]
  ])
  const borderPath = (root, folder) => join(root, folder, 'data', 'world_border.dat')
  for (const [folder, border] of borders) {
    await mkdir(join(source, folder, 'data'))
    await writeFile(borderPath(source, folder), border)
    await writeFile(join(source, folder, 'data', 'unrelated.dat'), 'leave source data alone')
  }
  const standaloneWithBorder = join(root, 'standalone-with-border')
  assert.match(run(at(3, 80, 3, standaloneWithBorder), 0).stdout, /Imported 1/)
  const standaloneRoot = join(standaloneWithBorder, 'morecore-world')
  assert.deepEqual(await readFile(borderPath(standaloneRoot, '')), borders.get(''))
  assert.deepEqual(await readdir(join(standaloneRoot, 'data')), ['world_border.dat'])
  await absent(join(standaloneRoot, 'DIM-1'))

  const malformedEndBorder = join(root, 'malformed-end-border')
  const badBorder = Buffer.from('not saved data')
  await writeFile(borderPath(source, 'DIM1'), badBorder)
  const malformedBorderReport = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(malformedBorderReport, /minecraft:the_end world border SavedData blocks terrain import/)
  assert.match(malformedBorderReport, /minecraft:the_end readiness: world border SavedData blocked; import refuses/)
  assert.match(malformedBorderReport, /minecraft:the_nether readiness: canonical finished metadata found/)
  assert.deepEqual(await readFile(borderPath(source, 'DIM1')), badBorder)
  assert.match(run(groupAt([4, 80, 3], 80, malformedEndBorder), 1).stderr,
    /world_border\.dat/)
  // Terrain may remain quarantined, but a malformed member cannot publish either readiness signal.
  await absent(join(malformedEndBorder, 'morecore.toml'))
  await absent(join(malformedEndBorder, 'morecore-multiworld', '.morecore-pregen-group-v1'))
  assert.deepEqual(await readFile(borderPath(source, 'DIM1')), badBorder)
  assert.deepEqual(await readFile(join(source, 'DIM1', 'region', 'r.0.0.mca')), alternate)
  await writeFile(borderPath(source, 'DIM1'), borders.get('DIM1'))
  console.log('Malformed End border: inspection and import agree; source border and region unchanged.')

  // Built-in level metadata and all three spawns are valid, but an orphaned custom
  // dimension cannot be silently excluded. Neither import form creates an output.
  const customRoot = join(source, 'dimensions')
  const customRegion = join(customRoot, 'example', 'orphaned', 'region')
  await mkdir(customRegion, { recursive: true })
  const customChunk = join(customRegion, 'r.0.0.mca')
  const opaqueTerrain = Buffer.from('owned custom terrain need not be opened')
  await writeFile(customChunk, opaqueTerrain)
  const orphanSolo = join(root, 'reject-custom-dimension-solo')
  const orphanGroup = join(root, 'reject-custom-dimension-group')
  assert.match(run(['world-inspect', '--deep', source], 0).stdout,
    /Terrain-only import layout blocker: source dimensions\/ is not empty.*Custom payloads were not read/)
  assert.match(run(at(4, 80, 3, orphanSolo), 1).stderr, /cannot copy custom dimension data/)
  assert.match(run(groupAt([4, 80, 3], 80, orphanGroup), 1).stderr, /cannot copy custom dimension data/)
  for (const path of [orphanSolo, orphanGroup]) {
    await assert.rejects(readdir(path), { code: 'ENOENT' })
  }
  assert.deepEqual(await readFile(customChunk), opaqueTerrain)
  await rm(customRoot, { recursive: true })
  if (process.platform !== 'win32') {
    const target = join(root, 'never-follow-custom-dimensions')
    await mkdir(target)
    await symlink(target, customRoot, 'dir')
    assert.match(run(['world-inspect', source], 0).stdout,
      /Terrain-only import layout blocker: source dimensions\/ is not a real directory/)
    assert.match(run(at(4, 80, 3, orphanSolo), 1).stderr, /terrain-only import refuses links/)
    await assert.rejects(readdir(orphanSolo), { code: 'ENOENT' })
    assert.deepEqual(await readdir(target), [])
    await rm(customRoot)
  }
  await writeFile(customRoot, 'not a directory')
  assert.match(run(['world-inspect', '--deep', source], 0).stdout,
    /Terrain-only import layout blocker: source dimensions\/ is not a real directory/)
  assert.match(run(groupAt([4, 80, 3], 80, orphanGroup), 1).stderr, /non-directory entries/)
  await assert.rejects(readdir(orphanGroup), { code: 'ENOENT' })
  assert.equal(await readFile(customRoot, 'utf8'), 'not a directory')
  await rm(customRoot)
  await mkdir(customRoot)
  assert.match(run(['world-inspect', '--deep', source], 0).stdout,
    /Terrain-only import layout: source dimensions\/ is empty/)

  const grouped = join(root, 'grouped')
  assert.match(run(groupAt([4, 80, 3], 80, grouped), 0).stdout, /Imported grouped pregen terrain/)
  assert.match(await readFile(join(grouped, 'morecore.toml'), 'utf8'), /multiworld = true/)
  await absent(join(grouped, 'eula.txt'))
  const groupRoot = join(grouped, 'morecore-multiworld')
  await readFile(join(groupRoot, '.morecore-pregen-group-v1'))
  const sourceSettings = nbt.simplify(nbt.parseUncompressed(gunzipSync(level))).Data.WorldGenSettings
  for (const [member, folder, dim, x, sourceRegion] of [
    ['morecore-world', '', 'minecraft:overworld', 4, region],
    ['morecore-world-nether', 'DIM-1', 'minecraft:the_nether', 5, alternate],
    ['morecore-world-end', 'DIM1', 'minecraft:the_end', 6, alternate]
  ]) {
    const bytes = await readFile(join(groupRoot, member, 'level.dat'))
    const savedData = nbt.simplify(nbt.parseUncompressed(gunzipSync(bytes))).Data
    const spawn = savedData.spawn
    assert.deepEqual(savedData.WorldGenSettings, sourceSettings)
    const angles = folder ? { yaw: 0, pitch: 0 } : { yaw, pitch }
    assert.deepEqual(spawn, { dimension: dim, pos: [x, 80, 3], ...angles })
    const rel = join(folder, 'region', 'r.0.0.mca')
    assert.deepEqual(await readFile(join(groupRoot, member, rel)), sourceRegion)
    assert.deepEqual(await readFile(join(source, rel)), sourceRegion)
    assert.deepEqual(await readFile(borderPath(join(groupRoot, member), folder)), borders.get(folder))
    assert.deepEqual(await readFile(borderPath(source, folder)), borders.get(folder))
    assert.deepEqual(await readdir(join(groupRoot, member, folder, 'data')), ['world_border.dat'])
    assert.equal(await readFile(join(source, folder, 'data', 'unrelated.dat'), 'utf8'), 'leave source data alone')
  }
  assert.deepEqual(await readFile(join(source, 'level.dat')), level)
  console.log('Native grouped import: checked three spawns; blocked End stopped before staging; exact source and terrain bytes preserved.')
  const linkFixture = process.platform === 'win32' ? '' : ', linked'
  console.log(`Custom dimension layout: nonempty${linkFixture} and non-directory roots refused without output; empty root allowed with exact terrain copy.`)

  // Every dimension owns c.0.0.mcc locally. Distinct markers make any cross-copy visible.
  const groupExternalCases = [
    { member: 'morecore-world', folder: '', dimension: 'minecraft:overworld', marker: 1, terrain: region, report: 'gzip 1, zlib 0, raw 0, Java LZ4 0' },
    { member: 'morecore-world-nether', folder: 'DIM-1', dimension: 'minecraft:the_nether', marker: 2, terrain: alternate, report: 'gzip 0, zlib 1, raw 0, Java LZ4 0' },
    { member: 'morecore-world-end', folder: 'DIM1', dimension: 'minecraft:the_end', marker: 3, terrain: alternate, report: 'gzip 0, zlib 0, raw 1, Java LZ4 0' }
  ]
  function assertDimensionSidecar (inspection, { dimension, report }) {
    const line = inspection.split('\n').find(line => line.startsWith(`${dimension} (`) && line.includes('region headers:'))
    assert.ok(line?.includes(`decoded codecs: ${report}`), inspection)
    assert.match(line, /external sidecars: 1 present, 1 decoded, 0 missing/)
  }
  for (const fixture of groupExternalCases) {
    const { folder, marker, terrain } = fixture
    const inline = marker === 3 ? terrain : encodeSingleRegionRecord(terrain, marker)
    const offset = 2 * sector
    fixture.payload = inline.subarray(offset + 5, offset + 4 + inline.readUInt32BE(offset))
    fixture.region = Buffer.from(inline)
    fixture.region.fill(0, offset)
    fixture.region.writeUInt32BE(1, offset)
    fixture.region[offset + 4] = 0x80 | marker
    await writeFile(join(source, folder, 'region', 'r.0.0.mca'), fixture.region)
    await writeFile(join(source, folder, 'region', 'c.0.0.mcc'), fixture.payload)
  }
  const groupedExternal = join(root, 'grouped-external')
  const inspectedGroupSource = run(['world-inspect', '--deep', source], 0).stdout
  for (const fixture of groupExternalCases) assertDimensionSidecar(inspectedGroupSource, fixture)
  assert.match(run(groupAt([4, 80, 3], 80, groupedExternal), 0).stdout, /Imported grouped pregen terrain/)
  const groupedExternalRoot = join(groupedExternal, 'morecore-multiworld')
  await readFile(join(groupedExternalRoot, '.morecore-pregen-group-v1'))
  for (const fixture of groupExternalCases) {
    const { member, folder, terrain, region, payload } = fixture
    const original = join(source, folder, 'region')
    const copied = join(groupedExternalRoot, member, folder, 'region')
    assert.deepEqual(await readFile(join(original, 'r.0.0.mca')), region)
    assert.deepEqual(await readFile(join(original, 'c.0.0.mcc')), payload)
    assert.deepEqual(await readFile(join(copied, 'r.0.0.mca')), region)
    assert.deepEqual(await readFile(join(copied, 'c.0.0.mcc')), payload)
    await rm(join(original, 'c.0.0.mcc'))
    await writeFile(join(original, 'r.0.0.mca'), terrain)
    assertDimensionSidecar(run(['world-inspect', '--deep', join(groupedExternalRoot, member)], 0).stdout, fixture)
  }
  console.log('Native grouped sidecars: independently resolved same-named gzip, zlib and raw c.0.0.mcc in Overworld, Nether and End.')

  // The missing file belongs to a non-spawn chunk, beyond all three spawn probes.
  const remoteNether = syntheticRegion(0, 'minecraft:stone', 32, 0)
  const remoteOffset = 2 * sector
  const remotePayload = remoteNether.subarray(remoteOffset + 5, remoteOffset + 4 + remoteNether.readUInt32BE(remoteOffset))
  const remoteHeader = Buffer.from(remoteNether)
  remoteHeader.fill(0, remoteOffset)
  remoteHeader.writeUInt32BE(1, remoteOffset)
  remoteHeader[remoteOffset + 4] = 0x83
  const originalNether = join(source, 'DIM-1', 'region')
  const remoteRegionName = 'r.1.0.mca'
  const remoteSidecarName = 'c.32.0.mcc'
  await writeFile(join(originalNether, remoteRegionName), remoteHeader)
  for (const [dimension, x] of [['overworld', 4], ['nether', 5], ['end', 6]]) {
    assert.match(run(['world-check-spawn', dimension, String(x), '80', '3', source], 0).stdout, /No files written/)
  }
  const partialGroup = join(root, 'missing-remote-nether-sidecar')
  assert.match(run(groupAt([4, 80, 3], 80, partialGroup), 1).stderr,
    /missing referenced external terrain sidecar c\.32\.0\.mcc/)
  await absent(join(partialGroup, 'morecore.toml'))
  await absent(join(partialGroup, 'morecore-multiworld', '.morecore-pregen-group-v1'))
  await absent(join(originalNether, remoteSidecarName))
  assert.deepEqual(await readFile(join(originalNether, remoteRegionName)), remoteHeader)

  await writeFile(join(originalNether, remoteSidecarName), remotePayload)
  const completeGroup = join(root, 'verified-remote-nether-sidecar')
  assert.match(run(groupAt([4, 80, 3], 80, completeGroup), 0).stdout, /Imported grouped pregen terrain/)
  const completedRoot = join(completeGroup, 'morecore-multiworld')
  await readFile(join(completedRoot, '.morecore-pregen-group-v1'))
  const copiedNether = join(completedRoot, 'morecore-world-nether', 'DIM-1', 'region')
  for (const [name, expected] of [[remoteRegionName, remoteHeader], [remoteSidecarName, remotePayload]]) {
    assert.deepEqual(await readFile(join(copiedNether, name)), expected)
    assert.deepEqual(await readFile(join(originalNether, name)), expected)
    await rm(join(originalNether, name))
  }
  console.log('Native grouped publication: missing non-spawn Nether sidecar blocked activation despite three valid spawns; complete source imported unchanged.')

  for (const [label, changedLevel] of [
    ['large_biomes', levelWithSettings('minecraft:large_biomes')],
    ['amplified', levelWithSettings('minecraft:amplified')],
    ['single_biome_surface', levelWithSettings('minecraft:overworld', 'minecraft:nether', 'minecraft:plains')],
    ['fixed-desert', levelWithSettings('minecraft:overworld', 'minecraft:nether', 'minecraft:desert')],
    ['fixed-cherry-grove', levelWithSettings('minecraft:overworld', 'minecraft:nether', 'minecraft:cherry_grove')]
  ]) {
    await writeFile(join(source, 'level.dat'), changedLevel)
    assert.match(run(['world-inspect', '--deep', source], 0).stdout, /Pregen-only level metadata: prerequisite passed/)
    const out = join(root, label)
    assert.match(run(at(3, 80, 3, out), 0).stdout, /Imported 1/)
    assert.match(await readFile(join(out, 'morecore.toml'), 'utf8'), /generator = "pregen-only"/)
    const saved = await readFile(join(out, 'morecore-world', 'level.dat'))
    const actual = nbt.simplify(nbt.parseUncompressed(gunzipSync(saved))).Data
    const expected = nbt.simplify(nbt.parseUncompressed(gunzipSync(changedLevel))).Data
    assert.deepEqual(actual.WorldGenSettings, expected.WorldGenSettings)
    assert.deepEqual(await readFile(join(out, 'morecore-world', 'region', 'r.0.0.mca')), region)
    assert.deepEqual(await readFile(join(source, 'level.dat')), changedLevel)
    assert.deepEqual(await readFile(join(source, 'region', 'r.0.0.mca')), region)
  }
  for (const [label, invalid] of [
    ['unknown-fixed-biome', levelWithSettings('minecraft:overworld', 'minecraft:nether', 'minecraft:not_a_biome')],
    ['custom-fixed-biome', levelWithSettings('minecraft:overworld', 'minecraft:nether', 'example:desert')],
    ['unqualified-fixed-biome', levelWithSettings('minecraft:overworld', 'minecraft:nether', 'desert')],
    ['fixed-plains-amplified', levelWithSettings('minecraft:amplified', 'minecraft:nether', 'minecraft:plains')],
    ['unrecognized-overworld-preset', levelWithSettings('example:custom')],
    ['overworld-preset-used-in-nether', levelWithSettings('minecraft:overworld', 'minecraft:amplified')]
  ]) {
    await writeFile(join(source, 'level.dat'), invalid)
    const refused = join(root, label)
    assert.match(run(at(3, 80, 3, refused), 1).stderr, /supported vanilla noise\/biome presets/)
    await absent(join(refused, 'morecore.toml'))
    assert.deepEqual(await readFile(join(source, 'level.dat')), invalid)
  }
  await writeFile(join(source, 'level.dat'), level)
  console.log('Native extra vanilla presets: Large Biomes, Amplified and Single Biome Surface (plains, desert, cherry grove) copied and preserved; unsupported and cross-dimension settings refused.')
} finally {
  await rm(root, { force: true, recursive: true })
}
