// Exercise the native offline import CLI on an owned synthetic Anvil fixture.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gunzipSync, gzipSync } from 'node:zlib'
import nbt from 'prismarine-nbt'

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

const level = gzipSync(nbt.writeUncompressed(nbt.comp({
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
        'minecraft:overworld': dimension('minecraft:overworld', 'minecraft:overworld', 'minecraft:multi_noise', 'minecraft:overworld'),
        'minecraft:the_nether': dimension('minecraft:the_nether', 'minecraft:nether', 'minecraft:multi_noise', 'minecraft:nether'),
        'minecraft:the_end': dimension('minecraft:the_end', 'minecraft:end', 'minecraft:the_end')
      })
    })
  })
})))

const payload = nbt.writeUncompressed(nbt.comp({
  DataVersion: nbt.int(dataVersion),
  xPos: nbt.int(0),
  zPos: nbt.int(0),
  yPos: nbt.int(-4),
  Status: nbt.string('minecraft:full'),
  sections: nbt.list(nbt.comp([{
    Y: nbt.byte(4),
    block_states: nbt.comp({ palette: nbt.list(nbt.comp([{ Name: nbt.string('minecraft:stone') }])) })
  }]))
}))
assert.ok(payload.length + 5 <= sector)
const region = Buffer.alloc(3 * sector)
region.writeUInt32BE((2 << 8) | 1, 0)
region.writeUInt32BE(payload.length + 1, 2 * sector)
region[2 * sector + 4] = 3
payload.copy(region, 2 * sector + 5)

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

async function absent (path) {
  await assert.rejects(readFile(path), { code: 'ENOENT' })
}

try {
  await mkdir(join(source, 'region'), { recursive: true })
  await writeFile(join(source, 'level.dat'), level)
  await writeFile(join(source, 'region', 'r.0.0.mca'), region)
  const initial = run(['world-inspect', '--deep', source], 0).stdout
  assert.match(initial, /Pregen-only level metadata: prerequisite passed/)
  assert.match(initial, /chunk records: 1; deep: 1 valid payloads, 0 skipped/)
  const implicit = join(root, 'implicit')
  assert.match(run(['world-import', '--pregen-only', source, implicit], 1).stderr, /not in a fully generated chunk/)
  await absent(join(implicit, 'morecore.toml'))
  console.log('Default import independently rejected the saved spawn outside available terrain.')

  const obstructed = join(root, 'obstructed')
  assert.match(run(at(3, 79, 3, obstructed), 1).stderr, /clear feet\/head/)
  await absent(join(obstructed, 'morecore.toml'))
  const outside = join(root, 'outside')
  assert.match(run(at(16, 80, 3, outside), 1).stderr, /not in a fully generated chunk/)
  await absent(join(outside, 'morecore.toml'))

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
  console.log('Native spawn import: safe override persisted; blocked, absent, and existing destinations refused; source bytes unchanged.')
} finally {
  await rm(root, { force: true, recursive: true })
}
