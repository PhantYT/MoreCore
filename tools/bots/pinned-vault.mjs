import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readdir, rm, symlink, writeFile } from 'node:fs/promises'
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
const wrongVault = join(scratch, 'wrong-vault')
const wrongPaper = join(scratch, 'wrong-paper')
const wrongDependency = join(scratch, 'wrong-dependency')
for (const [dir, correctVault, correctPaper] of [
  [wrongVault, false, true], [wrongPaper, true, false], [wrongDependency, true, true]
]) {
  await mkdir(dir)
  for (const [name, source, correct] of [['Vault.jar', vault, correctVault], ['paper.jar', paper, correctPaper]]) {
    if (correct) await symlink(resolve(source), join(dir, name))
    else await writeFile(join(dir, name), 'deliberately wrong pin\n')
  }
  if (dir !== wrongDependency) {
    await symlink(resolve(lib), join(dir, 'lib'))
  } else {
    await mkdir(join(dir, 'lib'))
    for (const name of await readdir(resolve(lib))) {
      if (name === 'gson-2.11.0.jar') await writeFile(join(dir, 'lib', name), 'deliberately wrong dependency pin\n')
      else await symlink(join(resolve(lib), name), join(dir, 'lib', name))
    }
  }
}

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
  const refusals = new Map([
    ['non-loopback', 'direct offline loopback bind'],
    ['online', 'direct offline loopback bind'],
    ['proxy-forwarding', 'direct offline loopback bind'],
    ['proxy-protocol', 'direct offline loopback bind'],
    ['wrong-vault', 'Vault IPC failed at HELLO J0-1'],
    ['wrong-paper', 'Vault IPC failed at HELLO J0-1'],
    ['wrong-dependency', 'Vault IPC failed at HELLO J0-1']
  ])
  const noResidualScratch = async (pid, phase) => {
    assert.ok(pid, `${phase}: no observed server pid`)
    const prefix = `morecore-pinned-vault-${pid}-`
    assert.ok(!(await readdir('/dev/shm')).some(name => name.startsWith(prefix)), `${phase}: residual worker scratch`)
  }
  for (const phase of ['default', ...refusals.keys(), 'enabled']) {
    await writeFile(join(world, 'server.properties'), `online-mode=${phase === 'online'}\nserver-ip=${phase === 'non-loopback' ? '0.0.0.0' : '127.0.0.1'}\nserver-port=0\nview-distance=2\n`)
    const proxy = phase === 'proxy-forwarding'
      ? '[proxy]\nmode = "bungeecord"\n'
      : phase === 'proxy-protocol'
        ? '[network]\nproxy-protocol = true\nproxy-protocol-trusted-ips = ["127.0.0.1"]\n'
        : ''
    await writeFile(join(world, 'morecore.toml'), proxy)
    const env = { ...process.env }
    delete env.MORECORE_OWNED_JAVA_FIXTURE
    delete env.MORECORE_PINNED_VAULT_DIR
    if (phase !== 'default') env.MORECORE_PINNED_VAULT_DIR =
      phase === 'wrong-vault' ? wrongVault : phase === 'wrong-paper' ? wrongPaper :
        phase === 'wrong-dependency' ? wrongDependency : artifacts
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
    if (refusals.has(phase)) {
      await until(() => finished)
      assert.deepEqual(await done, { code: 1, signal: null })
      assert.ok(logs.some(l => l.includes(refusals.get(phase))), phase + ': ' + logs.join(' | '))
      assert.ok(logs.every(l => !l.includes('Starting Minecraft server on') && !l.includes('Pinned local Vault enabled')))
      await noResidualScratch(child.pid, phase)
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
    await noResidualScratch(child.pid, phase)
    for (const c of clients) if (!c.ended) c.client.end()
  }
  console.log('PASS: default off, network guard refusals, three wrong pins, real 1.21.11 /vault-info, guest denied, no owned scratch remains')
} finally {
  for (const c of clients) if (!c.ended) c.client.end()
  if (child && !finished) {
    child.kill('SIGKILL')
    await done
  }
  await rm(scratch, { recursive: true, force: true })
}
