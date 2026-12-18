import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, rm, symlink, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient } from './local-client.mjs'

const [binary, vault, paper, lib, ...extra] = process.argv.slice(2)
assert.ok(binary && vault && paper && lib && !extra.length,
  'Usage: node tools/bots/pinned-vault.mjs <binary> <Vault.jar> <Paper-api.jar> <pinned-lib-dir>')
const scratch = await mkdtemp('/dev/shm/morecore-vault-wire-')
const artifacts = join(scratch, 'bundle')
const world = join(scratch, 'world')
await mkdir(artifacts)
await mkdir(world)
await symlink(resolve(vault), join(artifacts, 'Vault.jar'))
await symlink(resolve(paper), join(artifacts, 'paper.jar'))
await symlink(resolve(lib), join(artifacts, 'lib'))

const name = 'VaultWireOp'
const id = createHash('md5').update('OfflinePlayer:' + name).digest()
id[6] = (id[6] & 15) | 48
id[8] = (id[8] & 63) | 128
const uuid = id.toString('hex').replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, '$1-$2-$3-$4-$5')
await writeFile(join(world, 'eula.txt'), 'eula=true\n')
await writeFile(join(world, 'ops.json'), JSON.stringify([{ name, uuid, level: 3 }]))
const clients = []
let child, done, finished
try {
  for (const phase of ['default', 'non-loopback', 'enabled']) {
    await writeFile(join(world, 'server.properties'), `online-mode=false\nserver-ip=${phase === 'non-loopback' ? '0.0.0.0' : '127.0.0.1'}\nserver-port=0\nview-distance=2\n`)
    const env = { ...process.env }
    delete env.MORECORE_OWNED_JAVA_FIXTURE
    delete env.MORECORE_PINNED_VAULT_DIR
    if (phase !== 'default') env.MORECORE_PINNED_VAULT_DIR = artifacts
    let port
    finished = false
    const logs = []
    child = spawn(resolve(binary), [], { cwd: world, env, stdio: ['pipe', 'pipe', 'pipe'] })
    child.stdin.on('error', () => {})
    done = new Promise(ok => {
      child.once('error', error => { finished = true; ok({ error }) })
      child.once('close', (code, signal) => { finished = true; ok({ code, signal }) })
    })
    for (const stream of [child.stdout, child.stderr]) {
      createInterface({ input: stream }).on('line', line => {
        logs.push(line)
        const match = line.match(/Starting Minecraft server on 127\.0\.0\.1:(\d+)/)
        if (match) port = Number(match[1])
      })
    }
    const until = async predicate => {
      const end = Date.now() + 20000
      while (!predicate()) {
        if (finished || Date.now() >= end) throw new Error(phase + ': ' + logs.slice(-20).join(' | '))
        await sleep(20)
      }
    }
    if (phase === 'non-loopback') {
      await until(() => finished)
      assert.deepEqual(await done, { code: 1, signal: null })
      assert.ok(logs.some(l => l.includes('direct offline loopback bind')))
      continue
    }
    await until(() => port && logs.some(line => line.includes('Done (')))
    const attach = async who => {
      const c = openClient(port, '1.21.11', who)
      clients.push(c)
      let terrain
      const replies = []
      c.client.on('map_chunk', () => { terrain = true })
      c.client.on('system_chat', packet => replies.push(JSON.stringify(packet)))
      await until(() => terrain)
      return [c, replies]
    }
    const [op, opReplies] = await attach(name)
    op.client.chat('/plugins')
    if (phase === 'enabled') {
      await until(() => opReplies.some(line => line.includes('Loaded plugins (1): Vault')))
      op.client.chat('/vault-info')
      await until(() => opReplies.some(line => line.includes('Vault v1.7.3-b131 Information') && line.includes('SuperPerms')))
      const [guest, guestReplies] = await attach('VaultWireGuest')
      guest.client.chat('/vault-info')
      await until(() => guestReplies.some(line => line.includes('do not have permission for Vault info')))
      assert.ok(!guestReplies.some(line => line.includes('Vault v1.7.3-b131 Information')))
    } else {
      await until(() => opReplies.some(line => line.includes('Loaded plugins (0)')))
    }
    child.stdin.end('stop\n')
    await until(() => finished)
    assert.deepEqual(await done, { code: 0, signal: null })
    assert.equal(logs.some(line => line.includes('Pinned local Vault disabled')), phase === 'enabled')
    for (const c of clients) if (!c.ended) c.client.end()
  }
  console.log('PASS: default off, guarded bind, real 1.21.11 /vault-info, guest denied, clean stop')
} finally {
  for (const c of clients) if (!c.ended) c.client.end()
  if (child && !finished) {
    child.kill('SIGKILL')
    await done
  }
  await rm(scratch, { recursive: true, force: true })
}
