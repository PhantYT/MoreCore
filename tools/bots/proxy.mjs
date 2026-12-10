// End-to-end login against the official proxy binary and a private MoreCore instance.
// Usage: node proxy.mjs {modern|legacy|bungeeguard|bungeecord|haproxy-v1|haproxy-v2} /absolute/path/to/proxy
import { createHash, randomBytes } from 'node:crypto'
import { spawn, execFileSync } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { connect, createServer } from 'node:net'
import { resolve, join } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as sleep } from 'node:timers/promises'
import { openClient, versions } from './local-client.mjs'

const [mode, jarArg] = process.argv.slice(2)
const transportProxy = ['haproxy-v1', 'haproxy-v2'].includes(mode)
if (!transportProxy && !['modern', 'legacy', 'bungeeguard', 'bungeecord'].includes(mode) || !jarArg) throw new Error('Provide a proxy mode and an official local JAR or executable')
const jar = resolve(jarArg)
const testBan = process.env.MC_PROXY_TEST_BAN === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-proxy-'))
const clients = []
const processes = []
const java = process.env.JAVA ?? 'java'
const bin = resolve(process.env.MC_PROXY_BINARY ?? '../../target/release/morecore')
function launch (bin, args, dir) {
  const proc = spawn(bin, args, { cwd: dir, stdio: ['pipe', 'pipe', 'pipe'] })
  const info = { proc, log: '', ended: false }
  processes.push(info)
  for (const stream of [proc.stdout, proc.stderr]) stream.on('data', b => { info.log = (info.log + b).slice(-60000) })
  proc.on('error', e => { info.ended = true; info.log += '\n' + e.message })
  proc.on('exit', () => { info.ended = true })
  return info
}
async function wait (predicate, timeout) {
  const end = Date.now() + timeout
  while (!predicate()) {
    if (Date.now() >= end || processes.some(p => p.ended)) throw new Error('Local proxy fixture did not reach expected state')
    await sleep(30)
  }
}
async function localPort () {
  const server = createServer()
  await new Promise((ok, fail) => server.once('error', fail).listen(0, '127.0.0.1', ok))
  const { port } = server.address()
  await new Promise((ok, fail) => server.close(err => err ? fail(err) : ok()))
  return port
}
function uuidOf (username) {
  const b = createHash('md5').update(`OfflinePlayer:${username}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}
try {
  const backDir = await mkdtemp(join(root, 'backend-'))
  const proxyDir = await mkdtemp(join(root, 'proxy-'))
  const secret = randomBytes(32).toString('hex')
  await writeFile(join(backDir, 'eula.txt'), 'eula=true\n')
  await writeFile(join(backDir, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n')
  const backendMode = transportProxy ? 'none' : mode === 'modern' ? 'velocity' : 'bungeecord'
  await writeFile(join(backDir, 'morecore.toml'), `${transportProxy ? '[network]\nproxy-protocol = true\nproxy-protocol-trusted-ips = ["127.0.0.1"]\n' : ''}[proxy]\nmode = "${backendMode}"\n${mode === 'bungeeguard' ? `bungeeguard-tokens = ["${secret}"]\n` : ''}`)
  await writeFile(join(backDir, 'forwarding.secret'), secret + '\n', { mode: 0o600 })
  if (testBan) {
    await writeFile(join(backDir, 'banned-ips.json'), JSON.stringify([
      { ip: '127.0.0.2', expires: 'forever', reason: 'forwarded IP fixture' }
    ]))
  }
  const backend = launch(bin, [], backDir)
  await wait(() => backend.log.includes('Done'), 10_000)
  const backendPort = Number(backend.log.match(/server on 127\.0\.0\.1:(\d+)/)?.[1])
  if (!backendPort) throw new Error('MoreCore did not report its local test port')
  const proxyPort = await localPort()
  if (transportProxy) {
    await writeFile(join(proxyDir, 'haproxy.cfg'), `defaults
  mode tcp
  timeout connect 3s
  timeout client 20s
  timeout server 20s

listen local_minecraft
  bind 127.0.0.1:${proxyPort}
  server backend 127.0.0.1:${backendPort} ${mode === 'haproxy-v1' ? 'send-proxy' : 'send-proxy-v2'}
`)
  } else if (mode === 'bungeecord') {
    await writeFile(join(proxyDir, 'config.yml'), `online_mode: false
enforce_secure_profile: false
ip_forward: true
connection_throttle: -1
servers:
  lobby:
    address: "127.0.0.1:${backendPort}"
    restricted: false
    motd: "MoreCore local test"
listeners:
- host: "127.0.0.1:${proxyPort}"
  max_players: 10
  motd: "MoreCore local test"
  priorities: [lobby]
  forced_hosts: {}
  force_default_server: true
  query_enabled: false
  ping_passthrough: false
`)
  } else {
    const defaults = execFileSync('unzip', ['-p', jar, 'default-velocity.toml'], { encoding: 'utf8' })
    const config = defaults
      .replace(/^bind\s*=.*$/m, `bind = "127.0.0.1:${proxyPort}"`)
      .replace(/^online-mode\s*=.*$/m, 'online-mode = false')
      .replace(/^force-key-authentication\s*=.*$/m, 'force-key-authentication = false')
      .replace(/^player-info-forwarding-mode\s*=.*$/m, `player-info-forwarding-mode = "${mode}"`)
      .replace(/^lobby\s*=.*$/m, `lobby = "127.0.0.1:${backendPort}"`)
      .replace(/^login-ratelimit\s*=.*$/m, 'login-ratelimit = 0')
    // Verify that replacing the bundled defaults cannot accidentally expose a fixture.
    if (!config.includes(`bind = "127.0.0.1:${proxyPort}"`) || !config.includes(`lobby = "127.0.0.1:${backendPort}"`)) throw new Error('Unexpected Velocity config format')
    await writeFile(join(proxyDir, 'velocity.toml'), config)
    await writeFile(join(proxyDir, 'forwarding.secret'), secret + '\n', { mode: 0o600 })
  }
  const proxy = transportProxy
    ? launch(jar, ['-db', '-f', 'haproxy.cfg'], proxyDir)
    : launch(java, ['-Xms64m', '-Xmx384m', '-jar', jar], proxyDir)
  if (transportProxy) {
    let ready = false
    const deadline = Date.now() + 10_000
    while (!ready && Date.now() < deadline && !proxy.ended) {
      ready = await new Promise(resolve => {
        const s = connect({ host: '127.0.0.1', port: proxyPort })
        s.once('connect', () => { s.destroy(); resolve(true) })
        s.once('error', () => resolve(false))
      })
      if (!ready) await sleep(50)
    }
    if (!ready) throw new Error('HAProxy did not open the local port')
  } else {
    await wait(() => /Listening on /i.test(proxy.log), 45_000)
  }
  for (const [i, version] of versions.entries()) {
    const username = `ProxyTest${i}`
    if (testBan) {
      const banned = openClient(proxyPort, version, `ProxyBan${i}`, '127.0.0.2')
      const allowed = openClient(proxyPort, version, username, '127.0.0.1')
      clients.push(banned, allowed)
      await wait(() => banned.ended && (allowed.chunks > 0 || allowed.ended), 20_000)
      if (banned.chunks || !banned.error?.includes('forwarded IP fixture') || allowed.ended ||
          !backend.log.includes(`${username} [${uuidOf(username)}] logged in from 127.0.0.1 with ${version}`)) {
        throw new Error(`${version} did not distinguish the banned forwarded IP from the proxy: ${banned.error}`)
      }
      console.log(`PASS ${mode} ${version}: forwarded IP ban stopped only the banned address`)
      continue
    }
    const client = openClient(proxyPort, version, username, '127.0.0.2')
    clients.push(client)
    await wait(() => client.chunks > 0 || client.ended, 20_000)
    if (client.ended) throw new Error(`${version} failed: ${client.error}`)
    const id = uuidOf(username)
    if (client.client.uuid !== id || !backend.log.includes(`${username} [${id}] logged in from 127.0.0.2 with ${version}`)) {
      throw new Error(`${version} did not preserve the expected UUID and source address`)
    }
    console.log(`PASS ${mode} ${version}: same UUID on both ends, forwarded loopback source, chunks received`)
  }
} catch (e) {
  for (const p of processes) console.error(p.log.replace(/[a-f0-9]{64}/g, '[redacted]'))
  throw e
} finally {
  for (const c of clients) c.client.end()
  for (const p of processes.reverse()) if (!p.ended) p.proc.kill()
  for (let i = 0; i < 30 && processes.some(p => !p.ended); i++) await sleep(100)
  for (const p of processes) if (!p.ended) p.proc.kill('SIGKILL')
  await rm(root, { force: true, recursive: true })
}
