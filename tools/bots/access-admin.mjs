// Exercise command permissions, live policy and persistence using only a private loopback server.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const dir = await mkdtemp(join(tmpdir(), 'mc-local-access-admin-'))
const clients = []
let server, port, log

function uuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

async function until (ready, message) {
  const end = performance.now() + 10_000
  while (!(await ready())) {
    if (server?.exitCode != null || performance.now() > end) {
      throw new Error(`${message}\n${log.slice(-15).join('\n')}`)
    }
    await sleep(50)
  }
}

async function start () {
  log = []
  port = undefined
  server = spawn(resolve(process.env.MC_ACCESS_BINARY ?? '../../target/debug/morecore'), [], {
    cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  server.once('error', e => log.push(e.message))
  for (const stream of [server.stdout, server.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      log.push(line)
      const match = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && match) port = Number(match[1])
    })
  }
  await until(() => port && log.some(line => line.includes('Done (')), 'Fixture did not bind')
}

async function stop () {
  if (!server?.pid || server.exitCode != null || server.signalCode != null) return
  await new Promise(resolve => {
    server.once('exit', resolve)
    server.stdin.end('stop\n')
    const timer = setTimeout(() => server.kill(), 5000)
    server.once('exit', () => clearTimeout(timer))
  })
}

async function consoleCommand (cmd, reply) {
  const after = log.length
  server.stdin.write(`${cmd}\n`)
  await until(() => log.slice(after).some(line => line.includes(reply)), `No result for ${cmd}`)
}

async function player (name, reason, source = '127.0.0.1', version = '1.21.11') {
  const c = openClient(port, version, name, source)
  clients.push(c)
  await until(() => c.ended || c.centerChunkReady, `No result for player ${name}`)
  if (reason) assert.ok(c.ended && !c.joined && c.chunks === 0 && c.error?.includes(reason), `${name}: ${c.error}`)
  else assert.ok(c.centerChunkReady && !c.ended, `${name}: ${c.error}`)
  return c
}

const readJson = async file => JSON.parse(await readFile(join(dir, file), 'utf8').catch(() => '[]'))

try {
  await writeFile(join(dir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(dir, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\nwhite-list=false\nenforce-whitelist=true\n')
  await writeFile(join(dir, 'ops.json'), JSON.stringify([{ name: 'Admin', uuid: uuid('Admin'), level: 4 }]))
  await start()
  const admin = await player('Admin')
  const guest = await player('Guest', undefined, '127.0.0.1', '1.16.5')
  guest.client.chat('/ban Admin')
  await until(() => log.some(line => line.includes('Guest issued server command: /ban Admin')), 'Guest command did not reach server')
  assert.equal(admin.ended, false)
  assert.deepEqual(await readJson('banned-players.json'), [])

  admin.client.chat('/whitelist add Member')
  await until(async () => (await readJson('whitelist.json')).some(p => p.uuid === uuid('Member')), 'Operator whitelist add was not written')
  await consoleCommand('whitelist list', 'Whitelist (1): Member')
  await consoleCommand('whitelist on', 'Whitelist enabled.')
  await until(() => guest.ended, 'enforce-whitelist did not kick guest')
  assert.match(guest.error, /not_whitelisted/)
  assert.equal(admin.ended, false)
  assert.match(await readFile(join(dir, 'server.properties'), 'utf8'), /^white-list=true$/m)
  await player('Guest', 'not_whitelisted')
  const member = await player('Member', undefined, '127.0.0.2', '1.21.4')

  await consoleCommand('ban Member fixture player ban', 'Banned Member.')
  await until(() => member.ended, 'ban did not disconnect online player')
  assert.match(member.error, /fixture player ban/)
  await player('Member', 'fixture player ban')
  await consoleCommand('banlist players', 'Active bans (1): Member')
  await consoleCommand('pardon Member', 'Pardoned Member.')
  const unbanned = await player('Member', undefined, '127.0.0.2')
  await consoleCommand('ban-ip Member fixture IP ban', 'Banned IP 127.0.0.2.')
  await until(() => unbanned.ended, 'ban-ip did not disconnect online player')
  assert.match(unbanned.error, /fixture IP ban/)
  await player('Member', 'fixture IP ban', '127.0.0.2')
  await consoleCommand('pardon-ip 127.0.0.2', 'Pardoned IP 127.0.0.2.')
  const again = await player('Member', undefined, '127.0.0.2')
  await consoleCommand('whitelist remove Member', 'Removed Member from the whitelist.')
  await until(() => again.ended, 'whitelist remove did not disconnect player')

  // Reload rejects a malformed edit without publishing an empty list.
  await consoleCommand('whitelist add Member', 'Added Member to the whitelist.')
  await writeFile(join(dir, 'whitelist.json'), 'broken JSON')
  await consoleCommand('whitelist reload', 'whitelist.json:')
  await player('Member')
  await writeFile(join(dir, 'whitelist.json'), JSON.stringify([{ uuid: uuid('AfterReload'), name: 'AfterReload' }]))
  await consoleCommand('whitelist reload', 'Access lists reloaded.')
  await player('Member', 'not_whitelisted')
  await player('AfterReload')

  await consoleCommand('ban-ip 127.0.0.2 across restart', 'Banned IP 127.0.0.2.')
  await stop()
  await start()
  await player('Guest', 'not_whitelisted')
  await player('AfterReload', 'across restart', '127.0.0.2')
  await player('AfterReload')
  await consoleCommand('whitelist off', 'Whitelist disabled.')
  const unaffected = await player('Guest')

  // Simulate a destination that cannot be atomically replaced. The old policy must stay live.
  await rename(join(dir, 'banned-players.json'), join(dir, 'old-ban-file'))
  await mkdir(join(dir, 'banned-players.json'))
  await consoleCommand('ban Guest fixture write failure', 'banned-players.json:')
  assert.equal(unaffected.ended, false)
  const unaffectedAgain = await player('Guest')
  assert.equal(unaffectedAgain.ended, false)
  await rm(join(dir, 'banned-players.json'), { recursive: true })
  await rename(join(dir, 'old-ban-file'), join(dir, 'banned-players.json'))
  // Every protocol gets an updated command tree and operator status after persistence.
  for (const [index, version] of versions.entries()) {
    const name = `Operator${index}`
    const subject = await player(name, undefined, '127.0.0.1', version)
    const levels = []
    const trees = []
    subject.client.on('entity_status', packet => {
      if (packet.entityStatus >= 24 && packet.entityStatus <= 28) levels.push(packet.entityStatus - 24)
    })
    subject.client.on('declare_commands', data => trees.push(JSON.stringify(data)))
    await consoleCommand(`op ${name}`, `commands.op.success ${name}`)
    assert.equal((await readJson('ops.json')).find(row => row.uuid === uuid(name))?.level, 4)
    await until(() => levels.at(-1) === 4 && trees.at(-1)?.includes('"ban"'), `${version}: missing operator status/tree`)
    if (index === 0) {
      await rename(join(dir, 'ops.json'), join(dir, 'old-ops-file'))
      await mkdir(join(dir, 'ops.json'))
      await consoleCommand(`deop ${name}`, 'ops.json:')
      assert.deepEqual(levels, [4])
      assert.equal(trees.length, 1)
      await rm(join(dir, 'ops.json'), { recursive: true })
      await rename(join(dir, 'old-ops-file'), join(dir, 'ops.json'))
    }
    await consoleCommand(`deop ${name}`, `commands.deop.success ${name}`)
    assert.ok(!(await readJson('ops.json')).some(row => row.uuid === uuid(name)))
    await until(() => levels.at(-1) === 0 && trees.length === 2 && !trees.at(-1).includes('"ban"'), `${version}: missing deoperator status/tree`)
  }

  // The writer drains accepted operations even if the global game loop stops immediately.
  server.stdin.write('op Guest\ndeop Guest\nop Guest\n')
  await stop()
  assert.equal((await readJson('ops.json')).find(row => row.uuid === uuid('Guest'))?.level, 4)
  await start()
  await consoleCommand('whitelist on', 'Whitelist enabled.')
  const opGuest = await player('Guest')
  assert.equal(opGuest.ended, false)
  console.log('Live operators: command trees and levels on all three protocols, write failure, ordered shutdown, restart and whitelist bypass verified.')
  console.log('Live access: permissions, kicks, whitelist reload, ban/pardon, IPs, restart persistence and failed writes verified.')

  // Online-mode startup does not contact Mojang; these console commands use only the local file.
  await stop()
  const properties = await readFile(join(dir, 'server.properties'), 'utf8')
  const cacheUuid = '069a79f4-44e9-4726-a5be-fca90e38aaf5'
  const cache = JSON.stringify([
    { name: 'CachedName', uuid: cacheUuid, expiresOn: '2099-01-01 03:00:00 +0300' },
    { name: 'ExpiredName', uuid: uuid('ExpiredName'), expiresOn: '2000-01-01 00:00:00 +0000' }
  ])
  await writeFile(join(dir, 'usercache.json'), cache)
  await writeFile(join(dir, 'server.properties'), properties.replace(/^online-mode=false$/m, 'online-mode=true'))
  await start()
  await consoleCommand('whitelist add cACheDName', 'Added CachedName to the whitelist.')
  assert.ok((await readJson('whitelist.json')).some(row => row.uuid === cacheUuid && row.name === 'CachedName'))
  await consoleCommand('whitelist remove CachedName', 'Removed CachedName from the whitelist.')
  await consoleCommand('ban CachedName cache fixture', 'Banned CachedName.')
  assert.ok((await readJson('banned-players.json')).some(row => row.uuid === cacheUuid && row.name === 'CachedName'))
  await consoleCommand('pardon CachedName', 'Pardoned CachedName.')
  await consoleCommand(`ban ${cacheUuid} an entry stored only by UUID`, `Banned ${cacheUuid}.`)
  await consoleCommand('pardon cACheDName', `Pardoned ${cacheUuid}.`)
  await consoleCommand('whitelist add ExpiredName', 'no unexpired cache entry matched')

  await stop()
  await writeFile(join(dir, 'server.properties'), properties)
  await start()
  await consoleCommand('whitelist add CachedName', 'Added CachedName to the whitelist.')
  const whitelist = await readJson('whitelist.json')
  assert.ok(whitelist.some(row => row.uuid === uuid('CachedName') && row.name === 'CachedName'))
  assert.ok(!whitelist.some(row => row.uuid === cacheUuid))
  assert.equal(await readFile(join(dir, 'usercache.json'), 'utf8'), cache)
  console.log('Read-only vanilla usercache: online console resolution, missing/expired identities, and offline UUID precedence verified.')
} finally {
  for (const c of clients) if (!c.ended) c.client.end('access admin test finished')
  await stop()
  await rm(dir, { recursive: true, force: true })
}
