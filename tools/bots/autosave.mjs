// Confirm that a managed world has durable checkpoints while players are still connected.
// MC_AUTOSAVE_MANUAL=1 uses the operator's save-all, with periodic saving out of the test window.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, stat, unlink, writeFile } from 'node:fs/promises'
import { connect } from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import nbt from 'prismarine-nbt'
import { versions } from './local-client.mjs'

const cwd = await mkdtemp(join(tmpdir(), 'mc-local-autosave-'))
const binary = process.env.MC_AUTOSAVE_BINARY || process.env.MC_STORAGE_BINARY
  ? resolve(process.env.MC_AUTOSAVE_BINARY || process.env.MC_STORAGE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const setblock = process.env.MC_AUTOSAVE_SETBLOCK === '1'
const fill = process.env.MC_AUTOSAVE_FILL === '1'
const clone = process.env.MC_AUTOSAVE_CLONE === '1'
const clear = process.env.MC_AUTOSAVE_CLEAR === '1'
const give = clear || process.env.MC_AUTOSAVE_GIVE === '1'
const manual = setblock || fill || clone || give || process.env.MC_AUTOSAVE_MANUAL === '1'
const grantCounts = [1, 5, 64]
const clearCounts = [1, 2, 63]
const recoveredCounts = clear ? grantCounts.map((count, i) => count - clearCounts[i]) : grantCounts
const blocksInInventory = bot => bot.inventory.items().filter(item => item.name === 'cobblestone').reduce((n, item) => n + item.count, 0)
const world = join(cwd, 'morecore-world')
const level = join(world, 'level.dat')
const lock = join(world, '.morecore-session.lock')
const clients = new Set()
const day = 88_000
let running

function offlineUuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

const fixtures = versions.map((version, index) => {
  const name = `ChunkAuto${index}`
  const uuid = offlineUuid(name)
  return {
    version, name, uuid, filename: join(world, 'playerdata', uuid + '.dat'),
    position: [-35.5 - index * 64, 4, 17.5 + index * 64],
    selected: 2 + index, count: 6 + index, offhandCount: 9 + index
  }
})

async function until (ready, message, fail = () => undefined, timeout = 20_000) {
  const end = performance.now() + timeout
  while (performance.now() <= end) {
    const error = fail()
    if (error) throw error
    if (await ready()) return
    await sleep(30)
  }
  throw new Error(message)
}

function startChild () {
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
  running = server
  server.closed = new Promise(resolve => {
    proc.once('close', (code, signal) => {
      server.done = true
      resolve({ code, signal })
    })
  })
  proc.once('error', error => { server.error = error })
  proc.stdin.on('error', error => { server.error ??= error })
  for (const stream of [proc.stdout, proc.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      server.lines.push(line)
      if (server.lines.length > 100) server.lines.shift()
      const port = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && port) server.port = Number(port[1])
      if (line.includes('Done (')) server.ready = true
    })
  }
  return server
}

async function start () {
  const server = startChild()
  await until(() => server.port && server.ready, 'Autosave fixture did not bind', () => serverError(server))
  return server
}

function serverError (server) {
  return server.error ?? (server.done ? new Error('Autosave fixture stopped unexpectedly') : undefined)
}

async function closeChild (server, crash = false) {
  if (!server.done && !server.error) {
    if (crash) assert.equal(server.proc.kill('SIGKILL'), true, 'Could not stop the spawned test process')
    else server.proc.stdin.end('stop\n')
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const status = await server.closed
    if (running === server) running = undefined
    return status
  } finally {
    clearTimeout(timer)
  }
}

function botError (bot) {
  return bot.fixtureError ?? (bot.fixtureEnd ? new Error(`${bot.username}: ${bot.fixtureEnd}`) : undefined)
}

async function joinPlayer (server, f) {
  const host = '127.0.0.1'
  const bot = mineflayer.createBot({
    host, port: server.port, version: f.version, username: f.name,
    auth: 'offline', logErrors: false, hideErrors: true, physicsEnabled: false,
    // Wait for Mineflayer's built-in game plugin to subscribe to registry_data.
    // On a fast reconnect it can otherwise miss the dimension codec before login.
    connect: () => {},
    plugins: {
      fixtureTransport: bot => bot._client.setSocket(connect({ host, port: server.port }))
    }
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    bot.fixtureEnd = reason ?? 'disconnected'
  })
  bot.on('error', error => { bot.fixtureError = error })
  bot.on('kicked', reason => { bot.fixtureError = new Error(`Kicked: ${JSON.stringify(reason)}`) })
  bot._client.on('position', packet => {
    bot.firstPosition ??= packet
    bot.lastPosition = packet
  })
  await until(() => bot.firstPosition && bot.entity &&
    bot.blockAt(bot.entity.position.floored().offset(0, -1, 0))?.name === 'grass_block',
  `${f.version}: no spawn chunks`, () => botError(bot) ?? serverError(server))
  return bot
}

async function readNbt (file) {
  const data = await readFile(file).catch(error => {
    if (error.code === 'ENOENT') return undefined
    throw error
  })
  if (!data) return undefined
  return nbt.simplify((await nbt.parse(data, 'big')).parsed)
}

async function dayTime () {
  const value = (await readNbt(level))?.Data?.DayTime
  if (value == null) return undefined
  if (Array.isArray(value)) return Number(BigInt.asIntN(64, (BigInt(value[0]) << 32n) | BigInt(value[1])))
  return Number(value)
}

function atPosition (p, f) {
  return p && p.x === f.position[0] && p.y === f.position[1] && p.z === f.position[2]
}

async function editOnlinePlayer (server, bot, f) {
  assert.equal(bot.game.gameMode, 'creative')
  const Item = prismarineItem(bot.registry)
  const item = (name, count) => new Item(bot.registry.itemsByName[name].id, count)
  await bot.creative.setInventorySlot(36 + f.selected, item('oak_log', f.count))
  bot.setQuickBarSlot(f.selected)
  // Mineflayer only exposes creative slots 0..44; slot 45 is the real off-hand packet slot.
  bot._client.write('set_creative_slot', { slot: 45, item: Item.toNotch(item('torch', f.offhandCount)) })
  bot.chat(`/tp ${f.position.join(' ')}`)
  await until(() => atPosition(bot.lastPosition, f), `${f.version}: teleport did not reach edited location`,
    () => botError(bot) ?? serverError(server))
}

async function matchesCheckpoint (f) {
  const p = await readNbt(f.filename)
  const hotbar = p?.Inventory?.find(entry => entry.Slot === f.selected)
  const offhand = p?.equipment?.offhand
  return p?.Pos?.every((value, i) => value === f.position[i]) && p.SelectedItemSlot === f.selected &&
    hotbar?.id === 'minecraft:oak_log' && hotbar.count === f.count &&
    offhand?.id === 'minecraft:torch' && offhand.count === f.offhandCount
}

function sameFileVersion (a, b) {
  return a.ino === b.ino && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs
}

try {
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'morecore.toml'),
    `[threading]\ntick-threads = 2\n[world]\npersistent = true\nautosave-interval-seconds = ${manual ? 3600 : 1}\n`)
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(fixtures.map(f => ({
    name: f.name, uuid: f.uuid, level: give ? 2 : 4, bypassesPlayerLimit: false
  }))))

  let server = await start()
  const originalClients = []
  for (const f of fixtures) {
    const bot = await joinPlayer(server, f)
    originalClients.push(bot)
    await editOnlinePlayer(server, bot, f)
  }
  if (give) {
    const source = originalClients[0]
    assert.ok(originalClients.every(bot => blocksInInventory(bot) === 0))
    for (const [i, f] of fixtures.entries()) {
      const target = originalClients[i]
      const command = i === 0 ? '/give @s minecraft:cobblestone' : `/give ${f.name} cobblestone ${grantCounts[i]}`
      source.chat(command)
      await until(() => blocksInInventory(target) === grantCounts[i],
        `${f.version}: give did not update target inventory`, () => botError(target) ?? serverError(server))
      assert.deepEqual(originalClients.map(blocksInInventory), grantCounts.map((count, j) => j <= i ? count : 0))
    }
    const reject = async (command, pattern) => {
      let marker = false
      const seen = message => { if (pattern.test(message)) marker = true }
      source.on('messagestr', seen)
      try {
        source.chat(command)
        await until(() => marker, `Invalid give was not rejected: ${command}`,
          () => botError(source) ?? serverError(server))
        assert.deepEqual(originalClients.map(blocksInInventory), grantCounts)
      } finally {
        source.off('messagestr', seen)
      }
    }
    await reject('/give @s cobblestone 65', /Expected an item count from 1 to 64/)
    await reject('/give @s diamond_sword', /Expected a supported plain item/)
    await reject('/give @a cobblestone', /no player|not found|argument.entity.notfound.player/i)
    if (clear) {
      await reject('/clear @s cobblestone 2', /Not enough matching items/)
      await reject('/clear @s cobblestone', /Expected an online player/)
      const expected = [...grantCounts]
      for (const [i, f] of fixtures.entries()) {
        const target = originalClients[i]
        let reply
        const seen = (data, meta) => {
          if (!['chat', 'system_chat'].includes(meta.name)) return
          const body = JSON.stringify(data)
          if (body.includes('commands.clear.test.single')) reply = body.replaceAll('\\', '')
        }
        source._client.on('packet', seen)
        try {
          source.chat(`/clear ${f.name} cobblestone 0`)
          await until(() => reply, `${f.version}: no clear count reply`, () => botError(source) ?? serverError(server))
          assert.ok(reply.includes(`"${grantCounts[i]}"`), `${f.version}: wrong exact clear count`)
          assert.deepEqual(originalClients.map(blocksInInventory), expected)
        } finally {
          source._client.off('packet', seen)
        }
        source.chat(`/clear ${f.name} cobblestone ${clearCounts[i]}`)
        expected[i] -= clearCounts[i]
        await until(() => blocksInInventory(target) === expected[i],
          `${f.version}: clear did not remove the precise amount`, () => botError(target) ?? serverError(server))
        assert.deepEqual(originalClients.map(blocksInInventory), expected)
      }
    }
    if (!fill && !setblock && !clone && !clear) {
      server.proc.stdin.write(`deop ${fixtures[0].name}\n`)
      await until(() => server.lines.some(line => line.includes('commands.deop.success') && line.includes(fixtures[0].name)),
        'Could not verify that give operator privilege was revoked', () => serverError(server))
      await reject(`/give ${fixtures[2].name} cobblestone`, /unknown|command.unknown.command/i)
    }
  }
  const commandEdits = new Map()
  if (setblock) {
    for (const [i, f] of fixtures.entries()) {
      const bot = originalClients[i]
      const pos = bot.entity.position.floored().offset(3, 0, 0)
      const location = [pos.x, pos.y, pos.z].join(' ')
      await until(() => bot.blockAt(pos)?.name === 'air',
        `${f.version}: no air in a loaded target chunk`, () => botError(bot) ?? serverError(server))
      bot.chat(`/setblock ${location} minecraft:granite keep`)
      await until(() => bot.blockAt(pos)?.name === 'granite',
        `${f.version}: command did not publish the block change`, () => botError(bot) ?? serverError(server))
      const rejected = async (command, expected) => {
        let received = false
        const check = message => { if (expected.test(message)) received = true }
        bot.on('messagestr', check)
        try {
          bot.chat(command)
          await until(() => received, `${f.version}: rejected command has no explicit error: ${command}`,
            () => botError(bot) ?? serverError(server))
          assert.equal(bot.blockAt(pos)?.name, 'granite')
        } finally {
          bot.off('messagestr', check)
        }
      }
      await rejected(`/setblock ${location} dirt keep`, /Keep mode requires an air block/)
      await rejected(`/setblock ${location} chest replace`, /Expected a supported plain block/)
      await rejected(`/setblock ${location} stone destroy`, /optional replace or keep/)
      await rejected('/setblock 100000 4 100000 stone', /not in a loaded, writable chunk/)
      bot.chat(`/setblock ${location} minecraft:glass replace`)
      await until(() => bot.blockAt(pos)?.name === 'glass',
        `${f.version}: replace command did not publish glass`, () => botError(bot) ?? serverError(server))
      commandEdits.set(f.version, pos)
    }
  }
  const fillEdits = new Map()
  if (fill) {
    for (const [i, f] of fixtures.entries()) {
      const bot = originalClients[i]
      const origin = bot.entity.position.floored()
      const cells = [-4, -3, -2].map(x => origin.offset(x, 0, 0))
      const [first, middle, last] = cells
      const floor = last.offset(0, -1, 0)
      const location = pos => [pos.x, pos.y, pos.z].join(' ')
      await until(() => cells.every(pos => bot.blockAt(pos)?.name === 'air') && bot.blockAt(floor)?.name === 'grass_block',
        `${f.version}: no writable air row near fill fixture`, () => botError(bot) ?? serverError(server))
      bot._client.write('block_place', {
        hand: 0, location: floor, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: 39
      })
      await until(() => bot.blockAt(last)?.name === 'oak_log',
        `${f.version}: could not establish non-plain tail cell`, () => botError(bot) ?? serverError(server))
      const expectRejected = async (command, pattern) => {
        let marker = false
        const seen = message => { if (pattern.test(message)) marker = true }
        bot.on('messagestr', seen)
        try {
          bot.chat(command)
          await until(() => marker, `${f.version}: fill did not explicitly reject ${command}`, () => botError(bot) ?? serverError(server))
          assert.deepEqual(cells.map(pos => bot.blockAt(pos)?.name), ['air', 'air', 'oak_log'])
        } finally {
          bot.off('messagestr', seen)
        }
      }
      await expectRejected(`/fill ${location(first)} ${location(last)} stone replace`, /non-plain existing block/)
      await expectRejected(`/fill ${location(first)} ${location(first.offset(64, 0, 0))} stone`, /Fill is limited to 64 cells/)
      await expectRejected(`/fill ${location(first)} ${location(last)} stone destroy`, /optional replace, keep, outline, or hollow/)
      await expectRejected(`/fill ${location(first)} ${location(last)} stone replace #minecraft:logs`, /exact plain replacement filter/)
      await expectRejected(`/fill ${location(first)} ${location(last)} stone replace oak_log[axis=y]`, /exact plain replacement filter/)
      bot.chat(`/fill ${location(last)} ${location(first)} glass keep`)
      await until(() => [first, middle].every(pos => bot.blockAt(pos)?.name === 'glass'),
        `${f.version}: keep fill did not publish both cells`, () => botError(bot) ?? serverError(server))
      assert.equal(bot.blockAt(last)?.name, 'oak_log')
      bot.chat(`/fill ${location(first)} ${location(first)} stone replace`)
      await until(() => bot.blockAt(first)?.name === 'stone',
        `${f.version}: explicit replace failed to establish one plain stone`, () => botError(bot) ?? serverError(server))
      bot.chat(`/fill ${location(last)} ${location(first)} granite replace minecraft:stone`)
      await until(() => bot.blockAt(first)?.name === 'granite',
        `${f.version}: filtered replace did not edit the exact matching cell`, () => botError(bot) ?? serverError(server))
      assert.deepEqual(cells.map(pos => bot.blockAt(pos)?.name), ['granite', 'glass', 'oak_log'],
        'Filtered fill overwrote an excluded plain or non-plain block')
      const low = origin.offset(2, 3, 0)
      const high = low.offset(2, 2, 2)
      const inside = low.offset(1, 1, 1)
      const shell = []
      for (let x = 0; x <= 2; x++) for (let y = 0; y <= 2; y++) for (let z = 0; z <= 2; z++) {
        if (x !== 1 || y !== 1 || z !== 1) shell.push(low.offset(x, y, z))
      }
      const waitBlock = async (ready, message) => until(ready, `${f.version}: ${message}`, () => botError(bot) ?? serverError(server))
      await waitBlock(() => [inside, ...shell].every(pos => bot.blockAt(pos)?.name === 'air'), 'fill cube did not start as known air')
      bot.chat(`/setblock ${location(inside)} granite`)
      await waitBlock(() => bot.blockAt(inside)?.name === 'granite', 'fill interior could not be seeded')
      bot.chat(`/fill ${location(high)} ${location(low)} glass outline`)
      await waitBlock(() => shell.every(pos => bot.blockAt(pos)?.name === 'glass'), 'outline missed at least one of the 26 shell cells')
      assert.equal(bot.blockAt(inside)?.name, 'granite', 'outline overwrote the untouched interior')
      bot.chat(`/fill ${location(low)} ${location(high)} stone hollow`)
      await waitBlock(() => shell.every(pos => bot.blockAt(pos)?.name === 'stone') && bot.blockAt(inside)?.name === 'air',
        'hollow did not atomically update the shell and clear its interior')
      fillEdits.set(f.version, { cells, shell, inside })
    }
  }
  const cloneEdits = new Map()
  if (clone) {
    for (const [i, fixture] of fixtures.entries()) {
      const bot = originalClients[i]
      const origin = bot.entity.position.floored()
      const source = [0, 1, 2].map(x => origin.offset(x, 2, 1))
      const target = [0, 1, 2].map(x => origin.offset(x, 2, 3))
      const selective = [0, 1, 2].map(x => origin.offset(x, 2, 5))
      const position = p => [p.x, p.y, p.z].join(' ')
      const block = p => bot.blockAt(p)?.name
      const matches = (cells, expected) => cells.every((cell, j) => block(cell) === expected[j])
      const fail = () => botError(bot) ?? serverError(server)
      await until(() => [...source, ...target, ...selective].every(p => block(p) === 'air'),
        `${fixture.version}: clone fixture needs loaded air rows`, fail)
      for (const [p, material] of [[source[0], 'glass'], [source[1], 'stone'],
        [target[2], 'dirt'], [selective[1], 'diorite'], [selective[2], 'granite']]) {
        bot.chat(`/setblock ${position(p)} ${material}`)
        await until(() => block(p) === material, `could not establish clone fixture at ${p}`, fail)
      }
      const baseline = ['air', 'air', 'dirt']
      const reject = async (command, pattern) => {
        let marker = false
        const seen = message => { if (pattern.test(message)) marker = true }
        bot.on('messagestr', seen)
        try {
          bot.chat(command)
          await until(() => marker, `${fixture.version}: clone did not reject ${command}`, fail)
          assert.deepEqual(target.map(block), baseline, 'rejected clone partially changed destination')
        } finally {
          bot.off('messagestr', seen)
        }
      }
      const command = `/clone ${position(source[2])} ${position(source[0])}`
      await reject(`${command} ${position(source[1])}`, /may not overlap/)
      await reject(`${command} 100000 6 100000`, /loaded chunks/)
      await reject(`${command} ${position(target[0])} replace move`, /optional replace, masked, or filtered/)
      // Source includes non-plain grass below and plain terrain above; no partial copy.
      const bottom = origin.offset(0, -1, 1)
      await reject(`/clone ${position(bottom)} ${position(source[2])} ${position(target[0])}`, /non-plain block/)
      await reject(`${command} ${position(target[0])} filtered #minecraft:logs`, /optional replace, masked, or filtered/)
      await reject(`/clone ${position(source[2])} ${position(source[2])} ${position(target[2])} masked`, /No block was changed/)
      bot.chat(`${command} ${position(target[0])} masked normal`)
      await until(() => matches(target, ['glass', 'stone', 'dirt']),
        `${fixture.version}: masked clone overwrote the block behind source air`, fail)
      bot.chat(`${command} ${position(selective[0])} filtered minecraft:glass normal`)
      const selectiveExpected = ['glass', 'diorite', 'granite']
      await until(() => matches(selective, selectiveExpected),
        `${fixture.version}: filtered clone did not copy only exact glass`, fail)
      bot.chat(`${command} ${position(target[0])} replace normal`)
      const expected = ['glass', 'stone', 'air']
      await until(() => matches(target, expected), `${fixture.version}: plain clone did not publish exact states`, fail)
      assert.ok(matches(source, expected), 'clone mutated its source')
      cloneEdits.set(fixture.version, [[...target, ...selective], [...expected, ...selectiveExpected]])
    }
  }
  let terrainEdit
  if (manual) {
    const bot = originalClients.at(-1)
    assert.equal(bot.version, '1.21.11')
    terrainEdit = bot.entity.position.floored().offset(2, 0, 0)
    const floor = terrainEdit.offset(0, -1, 0)
    await until(() => bot.blockAt(floor)?.name === 'grass_block',
      'No writable chunk near manual checkpoint fixture', () => botError(bot) ?? serverError(server))
    assert.equal(bot.blockAt(terrainEdit)?.name, 'air')
    bot._client.write('block_place', {
      hand: 0, location: floor, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: 27
    })
    await until(() => bot.blockAt(terrainEdit)?.name === 'oak_log',
      'Terrain change did not reach the checkpoint fixture', () => botError(bot) ?? serverError(server))
  }
  if (setblock) {
    const f = fixtures.at(-1)
    const bot = originalClients.at(-1)
    const pos = commandEdits.get(f.version)
    let denied = false
    const check = message => { if (/unknown|command\.unknown\.command/i.test(message)) denied = true }
    bot.on('messagestr', check)
    try {
      server.proc.stdin.write(`deop ${f.name}\n`)
      await until(() => server.lines.some(line => line.includes('commands.deop.success') && line.includes(f.name)),
        'Could not verify that setblock operator privilege was revoked', () => serverError(server))
      bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} air`)
      await until(() => denied, 'Revoked player received no setblock permission error', () => botError(bot) ?? serverError(server))
      assert.equal(bot.blockAt(pos)?.name, 'glass')
    } finally {
      bot.off('messagestr', check)
    }
  }
  server.proc.stdin.write(`time set ${day}\n`)
  if (manual) {
    // At 3600s there can be no periodic checkpoint while this isolated test runs.
    assert.ok(!(await matchesCheckpoint(fixtures[0])), 'Manual fixture was already checkpointed')
    server.proc.stdin.write('save-all\n')
    await until(() => server.lines.some(line => /Save checkpoint queued; waiting for disk acknowledgements/i.test(line)),
      'save-all did not queue its write', () => serverError(server))
    await until(() => server.lines.some(line => /Save checkpoint completed: level, player and chunk writes acknowledged/i.test(line)),
      'save-all never confirmed completion', () => serverError(server))
    for (const f of fixtures) {
      assert.ok(await matchesCheckpoint(f), `save-all confirmed before player data was stored: ${f.version}`)
    }
    assert.ok((await dayTime()) >= day, 'save-all confirmed before level.dat was stored')
    console.log('PASS save-all confirmation observed only after level.dat and all online player records were written.')
  }

  await until(async () =>
    (await Promise.all(fixtures.map(matchesCheckpoint))).every(Boolean) &&
    (await dayTime()) >= day,
  'Expected world and player NBT did not appear before disconnect/shutdown',
  () => serverError(server) ?? originalClients.map(botError).find(Boolean))

  if (!manual) {
    const playerStats = await Promise.all(fixtures.map(f => stat(f.filename, { bigint: true })))
    const savedDay = await dayTime()
    // Let at least two further checkpoints happen while everybody stays connected but unchanged.
    await until(async () => (await dayTime()) >= savedDay + 42,
      'World time did not advance through later checkpoints',
      () => serverError(server) ?? originalClients.map(botError).find(Boolean))
    const laterStats = await Promise.all(fixtures.map(f => stat(f.filename, { bigint: true })))
    for (const [i, f] of fixtures.entries()) {
      assert.ok(sameFileVersion(playerStats[i], laterStats[i]), `${f.version}: AFK file was needlessly replaced`)
    }
  }
  assert.ok(originalClients.every(bot => !bot.fixtureEnd), 'Client disconnected before crash')
  if (!manual) console.log('PASS online checkpoints: world time and three player records appeared without disconnect; unchanged players were not rewritten.')

  const recoveredDay = await dayTime()
  assert.deepEqual(await closeChild(server, true), { code: null, signal: 'SIGKILL' })
  // The process has exited via its own ChildProcess close event above; never touch a live lock.
  const staleLock = await stat(lock)
  assert.ok(staleLock.isFile())
  await unlink(lock)

  server = await start()
  for (const f of fixtures) {
    const bot = await joinPlayer(server, f)
    assert.ok(atPosition(bot.firstPosition, f), `${f.version}: restored first position after kill`)
    assert.equal(bot.quickBarSlot, f.selected, `${f.version}: restored hotbar selection after kill`)
    assert.equal(bot.inventory.slots[36 + f.selected]?.name, 'oak_log')
    assert.equal(bot.inventory.slots[36 + f.selected]?.count, f.count)
    assert.equal(bot.inventory.slots[45]?.name, 'torch')
    assert.equal(bot.inventory.slots[45]?.count, f.offhandCount)
    if (manual && f.version === '1.21.11') {
      await until(() => bot.blockAt(terrainEdit)?.name === 'oak_log',
        'save-all terrain edit missing after SIGKILL', () => botError(bot) ?? serverError(server))
    }
    if (setblock) {
      await until(() => bot.blockAt(commandEdits.get(f.version))?.name === 'glass',
        `${f.version}: setblock edit missing after checkpoint and SIGKILL`, () => botError(bot) ?? serverError(server))
      console.log(`PASS ${f.version}: setblock keep/replace packet and checkpoint restore.`)
    }
    if (fill) {
      const { cells: [first, middle, last], shell, inside } = fillEdits.get(f.version)
      await until(() => bot.blockAt(first)?.name === 'granite' && bot.blockAt(middle)?.name === 'glass' && bot.blockAt(last)?.name === 'oak_log',
        `${f.version}: bounded fill missing after checkpoint and SIGKILL`, () => botError(bot) ?? serverError(server))
      await until(() => shell.every(pos => bot.blockAt(pos)?.name === 'stone') && bot.blockAt(inside)?.name === 'air',
        `${f.version}: hollow shell/interior missing after restart`, () => botError(bot) ?? serverError(server))
      console.log(`PASS ${f.version}: bounded fill atomic rejection, keep/replace/filter/outline/hollow native changes and checkpoint restore.`)
    }
    if (clone) {
      const [target, expected] = cloneEdits.get(f.version)
      await until(() => target.every((p, i) => bot.blockAt(p)?.name === expected[i]),
        `${f.version}: bounded clone missing after checkpoint and SIGKILL`, () => botError(bot) ?? serverError(server))
      console.log(`PASS ${f.version}: atomic bounded clone with replace/masked/filtered and checkpoint restore.`)
    }
    if (give) {
      assert.equal(blocksInInventory(bot), recoveredCounts[fixtures.indexOf(f)])
      console.log(`PASS ${f.version}: exact isolated ${clear ? 'clear/query and give' : 'give amount'} with checkpoint restore.`)
    }
    assert.ok(bot.time.time >= recoveredDay && bot.time.time < recoveredDay + 1_000,
      `${f.version}: expected restored world time >= ${recoveredDay}, got ${bot.time.time}`)
    console.log(`PASS ${f.version}: restored autosaved world time, pose and slots after SIGKILL.`)
  }
  assert.deepEqual(await closeChild(server), { code: 0, signal: null })
  await assert.rejects(stat(lock), { code: 'ENOENT' })
} catch (error) {
  if (running) console.error(running.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) bot.quit()
  if (running && !running.done) await closeChild(running, true)
  await rm(cwd, { recursive: true, force: true })
}
