// Owned Java fixture, not Bukkit or a Tier 1 plugin acceptance test.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { gunzipSync, gzipSync } from 'node:zlib'
import nbt from 'prismarine-nbt'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient } from './local-client.mjs'

const [binary, java, ...extra] = process.argv.slice(2)
assert.ok(binary && java && extra.length === 0, 'Usage: node tools/bots/owned-java.mjs <binary> <local-jdk-java>')
const name = 'OwnedJavaProbe'
const id = createHash('md5').update('OfflinePlayer:' + name).digest()
id[6] = (id[6] & 15) | 48
id[8] = (id[8] & 63) | 128
const uuid = id.toString('hex').replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, '$1-$2-$3-$4-$5')
const root = await mkdtemp(join(tmpdir(), 'mc-owned-java-wire-'))
let child, viewer, finished, done
const env = { ...process.env }
delete env.MORECORE_OWNED_JAVA_FIXTURE
const relativeScratchFixture = process.env.MC_OWNED_JAVA_RELATIVE_TMPDIR === '1'
const relativeScratchName = 'relative-owned-scratch'
if (relativeScratchFixture) {
  await mkdir(join(root, relativeScratchName))
  env.TMPDIR = relativeScratchName
}

async function phase (label, optIn, choice, bind = '127.0.0.1', registry = null) {
  if (registry) await writeFile(join(root, 'morecore.toml'), '[world]\npersistent = true\n')
  await writeFile(join(root, 'eula.txt'), 'eula=true\n')
  await writeFile(join(root, 'ops.json'), JSON.stringify([{ name, uuid, level: 3 }]))
  await writeFile(join(root, 'server.properties'), `online-mode=false\nserver-ip=${bind}\nserver-port=0\nview-distance=2\n`)
  const lines = []
  let port
  viewer = undefined
  finished = false
  child = spawn(resolve(binary), [], {
    cwd: root,
    env: { ...env, ...(optIn ? { MORECORE_OWNED_JAVA_FIXTURE: choice } : {}) },
    stdio: ['pipe', 'pipe', 'pipe']
  })
  child.stdin.on('error', () => {})
  done = new Promise(ok => {
    child.once('error', error => { finished = true; ok({ error }) })
    child.once('close', (code, signal) => { finished = true; ok({ code, signal }) })
  })
  for (const stream of [child.stdout, child.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      lines.push(line)
      const m = line.match(/Starting Minecraft server on 127\.0\.0\.1:(\d+)/)
      if (m) port = Number(m[1])
    })
  }
  async function until (condition, stopping = false) {
    const end = Date.now() + 18000
    while (!condition()) {
      if (finished || (!stopping && viewer?.error) || Date.now() >= end) throw new Error(label + ': ' + lines.slice(-12).join(' | '))
      await sleep(20)
    }
  }
  if (bind !== '127.0.0.1' || choice === 'invalid-java') {
    await until(() => finished)
    assert.deepEqual(await done, { code: 1, signal: null })
    assert.ok(lines.some(l => /explicit .*loopback|explicit absolute JDK/.test(l)))
    assert.equal(port, undefined)
    return
  }
  await until(() => port && lines.some(line => line.includes('Done (')))
  if (registry) {
    child.stdin.write('morecore owned-forced-registry\n')
    await until(() => lines.some(line => line.includes(registry)))
    assert.equal(lines.filter(line => line.includes('Owned forced registry read queued.')).length, 1)
    assert.equal(lines.filter(line => line.includes(registry)).length, 1)
    await assert.rejects(stat(join(root, 'morecore-world', 'region')), { code: 'ENOENT' })
    child.stdin.end('stop\n')
    await until(() => finished, true)
    assert.deepEqual(await done, { code: 0, signal: null })
    assert.ok(lines.some(line => line.includes('Owned Java archive disabled')))
    return
  }
  viewer = openClient(port, '1.21.11', name)
  let hasTerrain = false
  const replies = []
  const commandTrees = []
  viewer.client.on('declare_commands', packet => commandTrees.push(JSON.stringify(packet)))
  viewer.client.on('map_chunk', () => { hasTerrain = true })
  viewer.client.on('system_chat', packet => replies.push(JSON.stringify(packet)))
  await until(() => hasTerrain)
  viewer.client.chat('/plugins')
  const expected = optIn ? 'Owned Java lifecycle fixture active: OwnedLifecycle' : 'Java/Paper plugin bridge is not implemented'
  await until(() => replies.some(r => r.includes(expected) && r.includes('Loaded plugins (0)')))
  // The operator sees the normal MoreCore command, but never the local fixture's ping.
  await until(() => commandTrees.some(tree => tree.includes('"morecore"')))
  assert.ok(commandTrees.every(tree => !tree.includes('owned-java-ping') && !tree.includes('owned-forced-registry')))
  const pong = () => lines.filter(line => line.includes('Owned Java: pong'))
  const unavailable = () => lines.filter(line => line.includes('Owned Java fixture is not available.'))
  const before = replies.length
  // Send an ordinary Play command even though the fixture route is absent from completion.
  viewer.client.chat('/morecore owned-java-ping')
  await until(() => replies.slice(before).some(reply => reply.includes('Usage: /morecore pregen')))
  assert.equal(pong().length, 0)
  assert.equal(unavailable().length, 0)

  child.stdin.write('morecore owned-java-ping\n')
  await until(() => optIn ? pong().length >= 1 : unavailable().length >= 1)
  assert.equal(pong().length, optIn ? 1 : 0)
  assert.equal(unavailable().length, optIn ? 0 : 1)
  const beforeRegistry = replies.length
  viewer.client.chat('/morecore owned-forced-registry')
  await until(() => replies.slice(beforeRegistry).some(reply => reply.includes('Usage: /morecore pregen')))
  assert.ok(lines.every(line => !line.includes('Owned forced registry')))
  child.stdin.write('morecore owned-forced-registry\n')
  await until(() => lines.some(line => line.includes('Owned forced registry is not available.')))
  assert.ok(lines.every(line => !line.includes('Owned forced registry read queued.')))
  child.stdin.end('stop\n')
  await until(() => finished, true)
  assert.deepEqual(await done, { code: 0, signal: null })
  assert.equal(lines.some(l => l.includes('Owned Java archive enabled')), optIn)
  assert.equal(lines.some(l => l.includes('Owned Java archive disabled')), optIn)
  assert.equal(pong().length, optIn ? 1 : 0, 'exactly one console pong only when enabled')
  assert.equal(unavailable().length, optIn ? 0 : 1)
  assert.ok(replies.every(reply => !reply.includes('Owned Java: pong')))
  if (!viewer.ended) viewer.client.end()
}

try {
  await phase('default off', false)
  await phase('invalid executable', true, 'invalid-java')
  await phase('non-loopback', true, resolve(java), '0.0.0.0')
  await phase('owned enabled', true, resolve(java))
  await phase('registry empty', true, resolve(java), '127.0.0.1', 'Owned forced registry is empty.')
  // Seed the detached test instance, not a running world. There is deliberately no command to write this registry.
  const levelPath = join(root, 'morecore-world', 'level.dat')
  const parsed = nbt.parseUncompressed(gunzipSync(await readFile(levelPath)))
  parsed.value.Data.value.MoreCoreManaged.value.forced_chunks_v1 = { type: 'intArray', value: [-8, -9, 20, -4] }
  await writeFile(levelPath, gzipSync(nbt.writeUncompressed(parsed)))
  await phase('registry reopened', true, resolve(java), '127.0.0.1', 'Owned forced registry durable keys: -8,-9; 20,-4.')
  console.log('PASS owned forced registry console query: default off, no player route, exact reopened keys, no terrain loaded.')
  if (relativeScratchFixture) {
    assert.deepEqual(await readdir(join(root, relativeScratchName)), [])
    console.log('PASS owned Java boots with a relative temporary root and cleans every scratch directory.')
  }
  console.log('PASS owned Java runtime: default off, refused invalid/non-loopback, visible with local client, disabled cleanly.')
  console.log('PASS owned Java console ping: default off, absent from player tree and route, exact one local pong, clean stop.')
} finally {
  if (viewer && !viewer.ended) viewer.client.end()
  if (child && !finished) {
    child.kill('SIGKILL')
    await done
  }
  await rm(root, { force: true, recursive: true })
}
