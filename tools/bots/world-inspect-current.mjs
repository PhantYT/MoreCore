// Reproducible, read-only CLI acceptance using an existing owned 1.21.11 client test save.
// Fabric datapacks are present in its level.dat; this proves terrain coverage, not import admission.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const expected = new Map([
  ['level.dat', ['MC_INSPECT_CURRENT_LEVEL', '18a9ac13812a11054526461382bd90a69320fa8bd42f850cae8d8c8f1f820818']],
  ['region/r.0.0.mca', ['MC_ANVIL_CURRENT_FIXTURE', '836a7fbf2f31c6375902d593f7f52edec65a5bd07e27f103bbc273ff6f12248e']]
])
const digest = buffer => createHash('sha256').update(buffer).digest('hex')
const binary = process.env.MC_INSPECT_BINARY
assert.ok(binary, 'Set MC_INSPECT_BINARY to a local MoreCore binary')
const root = await mkdtemp(join(tmpdir(), 'mc-inspect-current-'))
try {
  await mkdir(join(root, 'region'))
  for (const [file, [env, sha]] of expected) {
    assert.ok(process.env[env], `Set ${env} to the exact owned fixture`)
    const buffer = await readFile(process.env[env])
    assert.equal(digest(buffer), sha, `Unexpected owned fixture: ${file}`)
    await writeFile(join(root, file), buffer)
  }
  const check = spawnSync(resolve(binary), ['world-inspect', '--deep', root], {
    cwd: root, encoding: 'utf8', timeout: 15_000
  })
  assert.ifError(check.error)
  assert.equal(check.status, 0, check.stderr)
  assert.match(check.stdout, /DataVersion: 4671 \(Java 1\.21\.11; canonical format\)/)
  assert.match(check.stdout, /Generator "minecraft:overworld": "minecraft:flat"/)
  assert.match(check.stdout, /region headers: 1; chunk records: 400; deep: 400 valid payloads, 0 skipped.*0 not sampled/)
  assert.match(check.stdout, /81 inline FULL without detected blocker.*319 known proto not applicable/)
  assert.match(check.stdout, /Flat Overworld level metadata blocker: enabled non-vanilla datapacks/)
  assert.match(check.stdout, /Pregen-only level metadata blocker: enabled non-vanilla datapacks/)
  assert.deepEqual((await readdir(root)).sort(), ['level.dat', 'region'])
  assert.deepEqual(await readdir(join(root, 'region')), ['r.0.0.mca'])
  for (const [file, [env, sha]] of expected) {
    assert.equal(digest(await readFile(join(root, file))), sha)
    assert.equal(digest(await readFile(process.env[env])), sha)
  }
  console.log('Owned Java 1.21.11 save: 400/400 NBT records (81 FULL, 319 proto), both import modes blocked by datapacks; copies and inputs unchanged.')
} finally {
  await rm(root, { force: true, recursive: true })
}
