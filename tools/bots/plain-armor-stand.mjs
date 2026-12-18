// Fixed stationary operator-only entity fixture on native loopback protocols.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import mcData from 'minecraft-data'
import { openClient, versions } from './local-client.mjs'

const binary = resolve(process.env.MC_ARMOR_STAND_BINARY ?? 'target/debug/morecore')
const testBasePlate = process.env.MC_ARMOR_STAND_BASEPLATE === '1'
const testArms = testBasePlate || process.env.MC_ARMOR_STAND_ARMS === '1'
const testLifecycle = process.env.MC_ARMOR_STAND_LIFECYCLE === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-armor-stand-'))
const ops = versions.map((_, i) => {
  const name = `StandOp${i}`
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return { name, uuid: h.replace(/^(........)(....)(....)(....)/, '$1-$2-$3-$4-'), level: 3 }
})

async function run (enabled) {
  const cwd = join(root, enabled ? 'enabled' : 'disabled')
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n')
  await writeFile(join(cwd, 'morecore.toml'), `[world]\nexperimental-static-armor-stand = ${enabled}\n` +
    (testLifecycle ? 'multiworld = true\n' : ''))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(ops))
  const proc = spawn(binary, [], { cwd, stdio: ['pipe', 'pipe', 'pipe'] })
  const exit = new Promise(resolve => proc.once('close', resolve))
  const clients = []
  const logs = []
  let port, failure
  proc.on('error', e => { failure = e })
  proc.stdin.on('error', e => { failure ??= e })
  for (const stream of [proc.stdout, proc.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      logs.push(line)
      if (logs.length > 100) logs.shift()
      const m = line.match(/Starting Minecraft server on 127\.0\.0\.1:(\d+)/)
      if (m) port = Number(m[1])
    })
  }
  async function until (predicate, label) {
    const end = performance.now() + 10_000
    while (!predicate()) {
      if (failure) throw failure
      const broken = clients.find(c => c.error && !c.expectedEnd)
      if (broken) throw broken.error
      if (performance.now() > end) throw new Error(`${label}: ${logs.slice(-10).join(' | ')}`)
      await sleep(20)
    }
  }
  function connect (version, username) {
    const c = openClient(port, version, username)
    clients.push(c)
    const type = mcData(version).entitiesByName.armor_stand.id
    const spawnName = version === '1.16.5' ? 'spawn_entity_living' : 'spawn_entity'
    c.stands = []
    c.entityMetadata = []
    c.lifecycle = []
    c.destroyed = []
    c.responses = []
    c.ordered = []
    c.client.on('packet', (p, meta) => {
      if (meta.name === spawnName && p.type === type) {
        c.stands.push({ id: p.entityId, uuid: p.objectUUID ?? p.entityUUID, x: p.x, y: p.y, z: p.z, yaw: p.yaw, pitch: p.pitch })
        c.ordered.push('stand')
        c.lifecycle.push(['spawn', p.entityId])
      } else if (meta.name === 'entity_metadata') {
        c.entityMetadata.push(p)
        c.lifecycle.push(['metadata', p.entityId])
      } else if (meta.name === 'entity_destroy') {
        c.destroyed.push(...p.entityIds)
        for (const id of p.entityIds) c.lifecycle.push(['remove', id])
      } else if (meta.name === 'respawn') {
        c.lifecycle.push(['respawn', null])
      } else if (meta.name === 'map_chunk') {
        c.lifecycle.push(['terrain', null])
        if (p.x === 0 && p.z === 0) c.ordered.push('terrain')
      } else if (['chat', 'system_chat'].includes(meta.name)) {
        c.responses.push(JSON.stringify(p))
      }
    })
    return c
  }
  const response = (c, pattern) => c.responses.some(s => s.includes(pattern))
  const say = (c, command) => c.client.chat(`/morecore test-stand ${command}`)
  try {
    await until(() => port && logs.some(line => line.includes('Done (')), 'Fixture did not bind')
    versions.forEach((v, i) => connect(v, ops[i].name))
    const guest = connect('1.21.11', 'StandGuest')
    await until(() => clients.every(c => c.joined && c.centerChunkReady), 'No native terrain')
    say(guest, 'spawn')
    await until(() => response(guest, 'command.unknown.command'), 'Guest permission refusal missing')
    for (const owner of clients.slice(0, ops.length)) {
      say(owner, 'spawn')
      if (!enabled) {
        await until(() => response(owner, 'The armor stand fixture is disabled.'), 'Default gate did not refuse')
        assert.equal(owner.stands.length, 0)
        console.log(`PASS ${owner.version}: static armor stand remains disabled by default.`)
        continue
      }
      await until(() => owner.stands.length === 1, 'No native armor stand spawn')
      const first = owner.stands[0]
      assert.deepEqual([first.x, first.y, first.z, first.yaw, first.pitch], [2.5, 4, 0.5, 64, 0])
      assert.ok(first.id > 0 && first.uuid && owner.ordered.indexOf('terrain') < owner.ordered.indexOf('stand'))
      say(owner, 'spawn')
      await until(() => response(owner, 'One static armor stand already exists.'), 'Duplicate cap missing')
      const another = clients.slice(0, ops.length).find(c => c !== owner)
      const refusals = another.responses.filter(s => s.includes('No static armor stand belongs to you.')).length
      say(another, 'remove')
      await until(() => another.responses.filter(s => s.includes('No static armor stand belongs to you.')).length > refusals, 'Non-owner remove was not refused')
      const armPackets = c => c.entityMetadata.filter(p => p.entityId === first.id)
      const arms = c => armPackets(c).map(p => {
        assert.equal(p.metadata.length, 1)
        const { key, type, value } = p.metadata[0]
        const legacy = c.version === '1.16.5'
        assert.equal(key, legacy ? 14 : 15)
        assert.equal(type, legacy ? 0 : 'byte')
        return value
      })
      if (testArms) {
        const denied = another.responses.filter(s => s.includes('No static armor stand belongs to you.')).length
        say(another, 'arms on')
        await until(() => another.responses.filter(s => s.includes('No static armor stand belongs to you.')).length > denied, 'Non-owner arms command was not refused')
        assert.deepEqual(arms(owner), [])
        say(owner, 'arms on')
        await until(() => arms(owner).length === 1, 'Visible stand did not receive arms')
        assert.deepEqual(arms(owner), [4])
        const repeated = owner.responses.filter(s => s.includes('now shows its arms')).length
        say(owner, 'arms on')
        await until(() => owner.responses.filter(s => s.includes('now shows its arms')).length > repeated, 'Repeated arms command was not recognized')
      }
      if (testBasePlate) {
        const denied = another.responses.filter(s => s.includes('No static armor stand belongs to you.')).length
        say(another, 'baseplate off')
        await until(() => another.responses.filter(s => s.includes('No static armor stand belongs to you.')).length > denied, 'Non-owner base plate command was not refused')
        assert.deepEqual(arms(owner), [4])
        say(owner, 'baseplate off')
        await until(() => arms(owner).length === 2, 'Visible stand did not hide base plate')
        assert.deepEqual(arms(owner), [4, 12])
      }
      await sleep(150)
      assert.equal(owner.stands.length, 1)
      assert.equal(owner.destroyed.filter(id => id === first.id).length, 0)
      if (testArms) assert.deepEqual(arms(owner), testBasePlate ? [4, 12] : [4])
      for (const p of clients) if (p !== owner) assert.ok(p.stands.every(s => s.id !== first.id))
      // Relocation within the same world is a native untrack/retrack; the entity identity survives.
      proc.stdin.write(`tp ${owner.username} 256.5 4 0.5\n`)
      await until(() => owner.x === 256.5 && owner.destroyed.includes(first.id), 'Departing owner did not remove the tracked stand')
      proc.stdin.write(`tp ${owner.username} 0.5 4 0.5\n`)
      await until(() => owner.x === 0.5 && owner.stands.length === 2, 'Returning owner did not retrack the stand')
      assert.deepEqual(owner.stands[1], first)
      if (testBasePlate) {
        await until(() => arms(owner).length === 3, 'Returning stand did not recover its combined flags')
        assert.deepEqual(arms(owner), [4, 12, 12])
        say(owner, 'arms off')
        await until(() => arms(owner).length === 4, 'Removing arms unexpectedly retained flags')
        assert.deepEqual(arms(owner), [4, 12, 12, 8])
        say(owner, 'baseplate on')
        await until(() => arms(owner).length === 5, 'Visible stand did not restore base plate')
        assert.deepEqual(arms(owner), [4, 12, 12, 8, 0])
        assert.ok(clients.filter(c => c !== owner).every(c => armPackets(c).length === 0))
        console.log(`PASS ${owner.version}: base plate and arms update independently and survive retracking.`)
      } else if (testArms) {
        await until(() => arms(owner).length === 2, 'Returning stand did not recover its arms')
        assert.deepEqual(arms(owner), [4, 4])
        assert.deepEqual(owner.lifecycle.filter(([, id]) => id === first.id).map(([kind]) => kind),
          ['spawn', 'metadata', 'remove', 'spawn', 'metadata'])
        say(owner, 'arms off')
        await until(() => arms(owner).length === 3, 'Visible stand did not clear arms')
        assert.deepEqual(arms(owner), [4, 4, 0])
        assert.ok(clients.filter(c => c !== owner).every(c => armPackets(c).length === 0))
      }
      say(owner, 'remove')
      await until(() => response(owner, 'Removed your static armor stand.') &&
        owner.destroyed.filter(id => id === first.id).length === 2, 'Explicit owner removal did not balance the second spawn')
      await sleep(150)
      assert.deepEqual(owner.stands, [first, first])
      assert.equal(owner.destroyed.filter(id => id === first.id).length, 2)
      console.log(`PASS ${owner.version}: one owner-only armor stand, exact native pose, balanced untrack/retrack/remove.`)
      if (testArms) console.log(`PASS ${owner.version}: owner-only arm flags on, no-op repeat, re-track, and off.`)
    }
    if (enabled && testLifecycle) {
      // Modern dimension changes are verified as raw native packets, not by a client render.
      const owner = clients[1]
      const other = clients[2]
      const spawnStand = async c => {
        const before = c.stands.length
        say(c, 'spawn')
        await until(() => c.stands.length > before, c.version + ': fresh owned stand did not spawn')
        return c.stands[before].id
      }
      const relocate = async (c, dimension) => {
        const before = c.lifecycle.length
        let position = false
        c.client.once('position', () => { position = true })
        proc.stdin.write(`morecore dimension ${dimension} ${c.username}\n`)
        await until(() => c.lifecycle.slice(before).some(([kind]) => kind === 'respawn'),
          dimension + ': no native dimension respawn')
        const respawn = c.lifecycle.findIndex(([kind], i) => i >= before && kind === 'respawn')
        await until(() => position && c.lifecycle.slice(respawn + 1).some(([kind]) => kind === 'terrain'),
          dimension + ': no new native position and terrain')
        const replies = c.responses.length
        c.client.chat('/list')
        await until(() => c.responses.slice(replies).some(reply => reply.includes('commands.list.players')),
          dimension + ': confirmation and command fence not reached')
        return { before, respawn }
      }
      const firstId = await spawnStand(owner)
      const exit = await relocate(owner, 'nether')
      assert.equal(owner.lifecycle.slice(exit.before, exit.respawn)
        .filter(([kind, id]) => kind === 'remove' && id === firstId).length, 1,
      'Source stand must be removed exactly once before the dimension respawn packet')
      const otherId = await spawnStand(other)
      assert.notEqual(otherId, firstId)
      say(other, 'remove')
      await until(() => other.destroyed.includes(otherId), 'New owner could not clear their own stand')
      await relocate(owner, 'overworld')
      assert.equal(owner.stands.filter(stand => stand.id === firstId).length, 1,
        'Retired fixture reappeared after changing dimension back')

      const disconnectedId = await spawnStand(owner)
      assert.notEqual(disconnectedId, firstId)
      owner.expectedEnd = true
      owner.client.end('stand fixture reconnect')
      await until(() => owner.ended && logs.some(line => line.includes(owner.username + ' left the game')),
        'Old owner connection was not closed')
      const fresh = connect(owner.version, owner.username)
      await until(() => fresh.joined && fresh.centerChunkReady, 'Reconnected owner did not receive terrain')
      const newId = await spawnStand(fresh)
      assert.notEqual(newId, disconnectedId)
      assert.notEqual(newId, firstId)
      assert.deepEqual(fresh.stands.map(stand => stand.id), [newId])
      console.log('PASS stand lifecycle: removal precedes dimension change; return and rejoin never inherit a retired stand.')
    }
  } finally {
    for (const c of clients) if (!c.ended) c.client.end()
    proc.stdin.end('stop\n')
    await Promise.race([exit, sleep(3000)])
    if (proc.exitCode === null) proc.kill()
    await exit
  }
}

try {
  await run(false)
  await run(true)
} finally {
  await rm(root, { recursive: true, force: true })
}
