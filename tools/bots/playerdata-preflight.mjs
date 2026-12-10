// Reproducible player-profile inspection checks; only temporary loopback fixtures.
import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { access, copyFile, mkdir, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { promisify } from 'node:util'
import { gzipSync, gunzipSync } from 'node:zlib'
import nbt from 'prismarine-nbt'
import { openClient } from './local-client.mjs'

if (process.env.MC_ACCEPT_EULA !== '1' || !process.env.MC_JAVA_12111_JAR) {
  throw Error('Provide the official local server bundler in MC_JAVA_12111_JAR, and MC_ACCEPT_EULA=1 only if you accept the Minecraft EULA.')
}
const jar = resolve(process.env.MC_JAVA_12111_JAR)
const binary = resolve(process.env.MC_PLAYERDATA_BINARY ?? '../../target/debug/morecore')
await access(binary)
const digest = createHash('sha1')
for await (const chunk of createReadStream(jar)) digest.update(chunk)
assert.equal(digest.digest('hex'), '64bb6d763bed0a9f1d632ec347938594144943ed', 'Unexpected official 1.21.11 server JAR hash')

const dir = await mkdtemp(join(tmpdir(), 'mc-local-playerdata-preflight-'))
const names = ['PlainWitness', 'OpaqueWitness']
const customItem = 'PrivateFixtureName'
const nativeDir = join(dir, 'native-server')
const world = join(nativeDir, 'world')
const variants = join(dir, 'variants')
const run = promisify(execFile)

function uuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  return b.toString('hex').replace(/^(........)(....)(....)(....)/, '$1-$2-$3-$4-')
}

function fixtureUuid (id) {
  return `00000000-0000-0000-0000-${id.toString(16).padStart(12, '0')}`
}

async function manifest (cwd, files = new Map()) {
  for (const entry of await readdir(cwd, { withFileTypes: true })) {
    const file = join(cwd, entry.name)
    if (entry.isDirectory()) {
      await manifest(file, files)
    } else {
      assert.ok(entry.isFile(), 'Unexpected temporary-world file type')
      const hash = createHash('sha256')
      for await (const chunk of createReadStream(file)) hash.update(chunk)
      files.set(file, hash.digest('hex'))
    }
  }
  return files
}

async function loopbackPort () {
  const socket = createServer()
  await new Promise((ok, reject) => {
    socket.once('error', reject)
    socket.listen(0, '127.0.0.1', ok)
  })
  const { port } = socket.address()
  await promisify(socket.close.bind(socket))()
  return port
}

async function createVanillaProfiles () {
  const port = await loopbackPort()
  await mkdir(nativeDir)
  await writeFile(join(nativeDir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(nativeDir, 'server.properties'), [
    'server-ip=127.0.0.1', `server-port=${port}`, 'online-mode=false', 'level-name=world',
    'level-type=minecraft\\:flat', 'level-seed=1', 'view-distance=2', 'simulation-distance=3',
    'gamemode=creative', 'generate-structures=false', 'enable-rcon=false', 'enable-query=false'
  ].join('\n') + '\n')
  const proc = spawn(process.env.MC_JAVA_BIN ?? 'java', [
    '-Xms256M', '-Xmx1G', '-XX:ActiveProcessorCount=4', '-jar', jar, '--nogui'
  ], { cwd: nativeDir, stdio: ['pipe', 'pipe', 'pipe'] })
  const log = []
  const clients = []
  let failure
  const exit = new Promise(resolve => {
    proc.once('error', error => { failure = error; resolve({ code: null, signal: null }) })
    proc.once('close', (code, signal) => resolve({ code, signal }))
  })
  proc.stdin.on('error', error => { failure = error })
  for (const stream of [proc.stdout, proc.stderr]) {
    createInterface({ input: stream }).on('line', line => log.push(line))
  }
  const saw = substring => log.some(line => line.includes(substring))
  async function waitFor (ready, message, ms) {
    const end = performance.now() + ms
    while (!ready()) {
      if (failure || proc.exitCode !== null || proc.signalCode !== null || performance.now() > end) {
        throw Error(`${message}\n${failure ?? ''}\n${log.slice(-30).join('\n')}`)
      }
      await sleep(50)
    }
  }
  let stopTimer
  try {
    await waitFor(() => saw('Done ('), 'Official Minecraft did not boot', 150_000)
    assert.ok(saw('Starting minecraft server version 1.21.11'))
    for (const name of names) clients.push(openClient(port, '1.21.11', name))
    await waitFor(() => names.every(name => saw(`${name} joined the game`)), 'Fixture clients did not both join', 30_000)
    proc.stdin.write(`give ${names[0]} minecraft:diamond 1\ngive ${names[1]} minecraft:diamond[minecraft:custom_name='${customItem}'] 1\n`)
    await waitFor(() => saw(`Gave 1 [Diamond] to ${names[0]}`) && saw(`Gave 1 [${customItem}] to ${names[1]}`), 'Official fixture items were not granted', 10_000)
    proc.stdin.end('save-all flush\nstop\n')
    stopTimer = setTimeout(() => proc.kill('SIGKILL'), 20_000)
    assert.deepEqual(await exit, { code: 0, signal: null })
  } finally {
    clearTimeout(stopTimer)
    for (const client of clients) if (!client.ended) client.client.end('fixture finished')
    if (proc.pid && proc.exitCode === null && proc.signalCode === null) proc.kill('SIGKILL')
    await exit
  }
}

async function createRejectionCases () {
  const root = nbt.parseUncompressed(gunzipSync(await readFile(join(world, 'playerdata', `${uuid(names[0])}.dat`))))
  const cases = [
    [1, 1, data => { data.Dimension.value = 'private:unavailable_dimension' }],
    [2, 2, data => {
      const inventory = data.Inventory.value.value
      assert.equal(inventory.length, 1, 'Expected one plain item before duplicating its slot')
      inventory.push(structuredClone(inventory[0]))
    }],
    [3, 4, () => {}]
  ]
  await mkdir(join(variants, 'playerdata'), { recursive: true })
  for (const [fileId, nbtId, change] of cases) {
    const doc = structuredClone(root)
    doc.value.UUID.value = [0, 0, 0, nbtId]
    change(doc.value)
    await writeFile(join(variants, 'playerdata', `${fixtureUuid(fileId)}.dat`), gzipSync(nbt.writeUncompressed(doc)))
  }
}

async function inspect (path) {
  const before = await manifest(path)
  const { stdout, stderr } = await run(binary, ['world-inspect', '--players', path], { timeout: 30_000 })
  assert.equal(stderr, '')
  assert.match(stdout, /No profiles imported\./)
  assert.doesNotMatch(stdout, /[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}|PlainWitness|OpaqueWitness|PrivateFixtureName|unavailable_dimension/i)
  assert.deepEqual(await manifest(path), before)
  return stdout
}

async function verifyStaging () {
  const cmd = ['world-player-stage']
  const rejected = join(dir, 'rejected-stage')
  const original = await manifest(world)
  await assert.rejects(run(binary, [...cmd, '--write', world, rejected], { timeout: 30_000 }), {
    code: 1,
    stderr: /no strict component-free inventory proof: 1/
  })
  await assert.rejects(access(rejected), { code: 'ENOENT' })
  assert.deepEqual(await manifest(world), original)

  const eligible = join(dir, 'eligible-source')
  const dest = join(dir, 'complete-stage')
  const name = `${uuid(names[0])}.dat`
  await mkdir(join(eligible, 'playerdata'), { recursive: true })
  await copyFile(join(world, 'level.dat'), join(eligible, 'level.dat'))
  await copyFile(join(world, 'playerdata', name), join(eligible, 'playerdata', name))
  const before = await manifest(eligible)
  const dry = await run(binary, [...cmd, eligible, dest], { timeout: 30_000 })
  assert.match(dry.stdout, /Dry run\. Eligible profiles: 1.*No files written\./)
  await assert.rejects(access(dest), { code: 'ENOENT' })
  const applied = await run(binary, [...cmd, '--write', eligible, dest], { timeout: 30_000 })
  assert.match(applied.stdout, /Staged exact copies\. Eligible profiles: 1/)
  assert.doesNotMatch(dry.stdout + dry.stderr + applied.stdout + applied.stderr, /[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}|PlainWitness|OpaqueWitness/i)
  assert.deepEqual((await readdir(dest)).sort(), ['PLAYER_STAGING_COMPLETE.txt', 'playerdata'])
  assert.deepEqual(await readdir(join(dest, 'playerdata')), [name])
  assert.deepEqual(await readFile(join(dest, 'playerdata', name)), await readFile(join(eligible, 'playerdata', name)))
  assert.deepEqual(await manifest(eligible), before)
  assert.deepEqual(await manifest(world), original)
  await assert.rejects(run(binary, [...cmd, '--write', eligible, dest], { timeout: 30_000 }), {
    code: 1,
    stderr: /Staging destination exists/
  })
}

try {
  await createVanillaProfiles()
  const real = await inspect(world)
  assert.match(real, /Candidate UUID\.dat files: 2; ignored other names: 2; not sampled: 0/)
  assert.match(real, /matching filename UUID: 2; plain subset candidates: 1/)
  assert.match(real, /opaque inventory\/equipment 1; custom dimension 0; duplicate NBT keys 0/)
  assert.match(real, /ender inventory 2; experience 2; respawn 0; abilities 2/)

  await createRejectionCases()
  const guarded = await inspect(variants)
  assert.match(guarded, /Candidate UUID\.dat files: 3; ignored other names: 0; not sampled: 0/)
  assert.match(guarded, /matching filename UUID: 1; plain subset candidates: 0/)
  assert.match(guarded, /opaque inventory\/equipment 0; custom dimension 1/)
  assert.match(guarded, /invalid\/corrupt 1; filename UUID mismatch 1/)
  if (process.env.MC_TEST_PLAYER_STAGE === '1') {
    await verifyStaging()
    console.log('Official Java player staging: mixed source refused, default dry-run created nothing, exact copy isolated, existing destination refused.')
  }
  console.log('Official Java 1.21.11 playerdata: 2 current, 1 plain, 1 component-bearing, 2 backups ignored. Custom dimension, duplicate slot and mismatched UUID are excluded; no identities or file changes.')
} finally {
  if (process.env.MC_KEEP_PLAYERDATA_FIXTURE === '1') console.log(`Fixture saved: ${dir}`)
  else await rm(dir, { recursive: true, force: true })
}
