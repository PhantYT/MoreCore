// Owned Java fixture, not Bukkit or a Tier 1 plugin acceptance test.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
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

async function phase (label, optIn, choice, bind = '127.0.0.1') {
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
  viewer = openClient(port, '1.21.11', name)
  let hasTerrain = false
  const replies = []
  viewer.client.on('map_chunk', () => { hasTerrain = true })
  viewer.client.on('system_chat', packet => replies.push(JSON.stringify(packet)))
  await until(() => hasTerrain)
  viewer.client.chat('/plugins')
  const expected = optIn ? 'Owned Java lifecycle fixture active: OwnedLifecycle' : 'Java/Paper plugin bridge is not implemented'
  await until(() => replies.some(r => r.includes(expected) && r.includes('Loaded plugins (0)')))
  child.stdin.end('stop\n')
  await until(() => finished, true)
  assert.deepEqual(await done, { code: 0, signal: null })
  assert.equal(lines.some(l => l.includes('Owned Java archive enabled')), optIn)
  assert.equal(lines.some(l => l.includes('Owned Java archive disabled')), optIn)
  if (!viewer.ended) viewer.client.end()
}

try {
  await phase('default off', false)
  await phase('invalid executable', true, 'invalid-java')
  await phase('non-loopback', true, resolve(java), '0.0.0.0')
  await phase('owned enabled', true, resolve(java))
  console.log('PASS owned Java runtime: default off, refused invalid/non-loopback, visible with local client, disabled cleanly.')
} finally {
  if (viewer && !viewer.ended) viewer.client.end()
  if (child && !finished) {
    child.kill('SIGKILL')
    await done
  }
  await rm(root, { force: true, recursive: true })
}
