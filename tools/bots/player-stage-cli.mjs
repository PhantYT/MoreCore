// CLI acceptance fixture for offline staging and verification. No Minecraft server is started.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, readdir, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gzipSync } from 'node:zlib'
import nbt from 'prismarine-nbt'

const binary = process.env.MC_PLAYER_STAGE_BINARY
  ? resolve(process.env.MC_PLAYER_STAGE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const root = await mkdtemp(join(await realpath(tmpdir()), 'mc-local-player-stage-cli-'))
const source = join(root, 'stopped-source')
const playerdata = join(source, 'playerdata')
const destination = join(root, 'stage')
const version = 4671
const file = '00000000-0000-0000-0000-000000000054.dat'
const original = join(playerdata, file)
const copy = join(destination, 'playerdata', file)
const marker = join(destination, 'PLAYER_STAGING_COMPLETE.txt')
const secretFixtureText = 'owned synthetic field is not part of any report'
const levelBytes = gzipSync(nbt.writeUncompressed(nbt.comp({
  Data: nbt.comp({ DataVersion: nbt.int(version) })
})))

function profile (x) {
  return gzipSync(nbt.writeUncompressed(nbt.comp({
    DataVersion: nbt.int(version),
    UUID: nbt.intArray([0, 0, 0, 84]),
    Pos: nbt.list(nbt.double([x, 70, 3])),
    Rotation: nbt.list(nbt.float([30, 10])),
    Dimension: nbt.string('minecraft:overworld'),
    Inventory: nbt.list(nbt.comp([{
      Slot: nbt.byte(0),
      id: nbt.string('minecraft:diamond'),
      count: nbt.int(1)
    }])),
    EnderItems: nbt.list(nbt.comp([])),
    UnknownRetainedField: nbt.string(secretFixtureText)
  }, 'OwnedFixture')))
}
const bytes = profile(1)
const args = (mode, stage = destination) => ['world-player-stage', mode, source, stage]

function run (argv, status) {
  const result = spawnSync(binary, argv, { cwd: root, encoding: 'utf8', timeout: 15_000 })
  assert.ifError(result.error)
  assert.equal(result.signal, null)
  assert.equal(result.status, status, result.stderr || result.stdout)
  const output = result.stdout + result.stderr
  assert.ok(!output.includes(file.slice(0, -4)) && !output.includes(secretFixtureText))
  return result
}

async function absent (path) {
  await assert.rejects(readFile(path), { code: 'ENOENT' })
}

try {
  await mkdir(playerdata, { recursive: true })
  await writeFile(join(source, 'level.dat'), levelBytes)
  await writeFile(original, bytes)

  assert.match(run(args('--dry-run'), 0).stdout, /Dry run\. Eligible profiles: 1/)
  assert.deepEqual(await readdir(root), ['stopped-source'])
  assert.match(run(args('--write'), 0).stdout, /Staged exact copies\. Eligible profiles: 1/)
  assert.deepEqual(await readFile(copy), bytes)
  assert.deepEqual((await readdir(destination)).sort(), ['PLAYER_STAGING_COMPLETE.txt', 'playerdata'])
  const markerBytes = await readFile(marker)
  assert.match(markerBytes.toString(), /Standalone offline copies only\. Eligible profiles: 1/)
  console.log('Native offline profile CLI: dry-run created nothing and write copied exact compressed bytes.')

  assert.match(run(args('--verify'), 0).stdout, /Verified exact standalone copies\. Eligible profiles: 1/)
  const backup = join(playerdata, file.replace(/\.dat$/, '.dat_old'))
  await writeFile(backup, b('separate ignored backup'))
  assert.match(run(args('--verify'), 0).stdout, /non-profile files ignored: 1/)
  assert.deepEqual(await readFile(marker), markerBytes)

  await rm(copy)
  assert.match(run(args('--verify'), 1).stderr, /exact profile files\. No files written/)
  await absent(copy)
  await writeFile(copy, bytes)
  const altered = Buffer.from(bytes)
  altered[altered.length - 1] ^= 1
  await writeFile(copy, altered)
  assert.match(run(args('--verify'), 1).stderr, /exact profile files\. No files written/)
  assert.deepEqual(await readFile(copy), altered)
  await writeFile(copy, bytes)
  const extra = join(destination, 'playerdata', 'extra.dat_old')
  await writeFile(extra, b('not part of stage'))
  assert.match(run(args('--verify'), 1).stderr, /exact profile files\. No files written/)
  assert.deepEqual(await readFile(extra), b('not part of stage'))
  await rm(extra)

  await writeFile(marker, b('not a marker'))
  assert.match(run(args('--verify'), 1).stderr, /expected completion marker/)
  assert.deepEqual(await readFile(marker), b('not a marker'))
  await writeFile(marker, markerBytes)
  assert.match(run(args('--verify', join(source, 'playerdata')), 1).stderr, /standalone staging directory/)

  const changedSource = profile(2)
  await writeFile(original, changedSource)
  assert.match(run(args('--verify'), 1).stderr, /exact profile files\. No files written/)
  assert.deepEqual(await readFile(original), changedSource)
  assert.deepEqual(await readFile(copy), bytes)
  await writeFile(original, bytes)
  assert.match(run(args('--verify'), 0).stdout, /Verified exact standalone copies/)
  assert.deepEqual(await readFile(join(source, 'level.dat')), levelBytes)
  assert.deepEqual(await readFile(marker), markerBytes)
  assert.deepEqual(await readFile(original), bytes)
  assert.deepEqual(await readFile(copy), bytes)
  await absent(join(root, 'eula.txt'))
  console.log('Native offline profile CLI: exact verify succeeded; missing/changed/extra copies, invalid marker and changed source refused without writes.')
} finally {
  await rm(root, { force: true, recursive: true })
}

function b (text) { return Buffer.from(text) }
