// Exercise opt-in plain inventory clicks with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_INVENTORY_BINARY=/path/to/morecore node tools/bots/plain-inventory.mjs
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-inventory-'))
const binary = process.env.MC_PLAIN_INVENTORY_BINARY
  ? resolve(process.env.MC_PLAIN_INVENTORY_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testHotbarSwap = process.env.MC_PLAIN_HOTBAR_SWAP === '1'
const testCursorSwap = process.env.MC_PLAIN_CURSOR_SWAP === '1'
const testSplitCollect = process.env.MC_PLAIN_DOUBLE_CLICK_SPLIT === '1'
const testCollect = testSplitCollect || process.env.MC_PLAIN_DOUBLE_CLICK === '1'
const testDragSource = process.env.MC_PLAIN_INVENTORY_DRAG_SOURCE === '1'
const testLeftDrag = process.env.MC_PLAIN_INVENTORY_LEFT_DRAG === '1'
const testRightDrag = process.env.MC_PLAIN_INVENTORY_RIGHT_DRAG === '1'
const testOffhand = process.env.MC_PLAIN_OFFHAND_SWAP === '1'
const testOffhandShift = process.env.MC_PLAIN_OFFHAND_SHIFT === '1'
const testOffhandThrow = process.env.MC_PLAIN_OFFHAND_THROW === '1'
const testSlotThrow = testOffhandThrow || process.env.MC_PLAIN_SLOT_THROW === '1'
const testCursorDrop = process.env.MC_PLAIN_CURSOR_DROP === '1'
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `PlainInv${index}`, level: 3 }))
function uuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

async function until (ready, message, fail = () => undefined, timeout = 15_000) {
  const end = performance.now() + timeout
  for (;;) {
    const error = fail()
    if (error) throw error
    if (await ready()) return
    if (performance.now() > end) throw new Error(message)
    await sleep(20)
  }
}

async function launch (label, experimental) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=survival', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  // Keep the inventory key absent in the control fixture, but enable the test-item source.
  await writeFile(join(cwd, 'morecore.toml'),
    '[world]\nexperimental-ground-items = true\n' +
    (experimental ? 'experimental-plain-inventory = true\n' : '') +
    (testCursorDrop || testSlotThrow ? 'experimental-ground-drops = true\n' : ''))
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
  servers.push(server)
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
  await until(() => server.port && server.ready, `${label}: fixture did not bind`, () => problem(server))
  return server
}

async function stop (server, graceful) {
  if (!server.done && !server.error) {
    if (graceful) server.proc.stdin.end('stop\n')
    else server.proc.kill()
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const result = await server.closed
    if (graceful) assert.deepEqual(result, { code: 0, signal: null })
  } finally {
    clearTimeout(timer)
  }
}

function problem (server, state) {
  return state?.error ?? server.error ?? (server.done ? new Error('Plain-inventory fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, drops: [], removals: [], packets: [], action: 0 }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true, physicsEnabled: false
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${name} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked ${name}: ${JSON.stringify(reason)}`) })
  bot._client.on('position', p => {
    state.positions++
    state.position = [p.x, p.y, p.z]
  })
  bot._client.on('spawn_entity', p => {
    if (p.type === bot.registry.entitiesByName.item.id) state.drops.push(p)
  })
  bot._client.on('entity_destroy', p => state.removals.push(...p.entityIds))
  state.dropItems = new Map()
  if (testCursorDrop || testSlotThrow) {
    bot._client.on('entity_metadata', p => {
      const item = p.metadata?.find(entry => entry.key === (state.legacy ? 7 : 8))?.value
      if (item?.itemId !== undefined) state.dropItems.set(p.entityId, item)
    })
  }
  state.slots = Array(46).fill(null)
  state.cursor = null
  for (const name of ['set_slot', 'window_items', 'transaction', 'set_cursor_item']) {
    const observe = p => {
      if (p.windowId === 0 && p.stateId !== undefined) state.stateId = p.stateId
      if (name === 'window_items' && p.windowId === 0) {
        state.slots = [...p.items]
        if (!state.legacy) state.cursor = p.carriedItem
      } else if (name === 'set_slot') {
        if (p.windowId === 0 || p.windowId === -2) state.slots[p.slot] = p.item
        if (p.windowId === -1 && p.slot === -1) state.cursor = p.item
      } else if (name === 'set_cursor_item') {
        state.cursor = p.contents
      }
      state.packets.push({ name, ...p })
    }
    if (name === 'transaction') state.observeTransaction = observe
    bot._client.on(name, observe)
  }
  return state
}

function positionPacket (state, at) {
  const [x, y, z] = at
  state.bot.entity.position.set(x, y, z)
  state.bot.entity.onGround = true
  const flags = state.legacy ? { onGround: true } : {
    flags: { onGround: true, hasHorizontalCollision: false }
  }
  state.bot._client.write('position', { x, y, z, ...flags })
}

async function teleport (server, state, at) {
  const fail = () => problem(server, state)
  const [x, y, z] = at
  await until(() => state.bot.entity && state.positions, state.name + ': initial spawn not observed', fail)
  const previous = state.positions
  state.bot.chat('/tp ' + at.join(' '))
  await until(() => state.positions > previous && at.every((n, i) => n === state.position[i]),
    state.name + ': fixture teleport not observed', fail)
  await until(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === 'grass_block',
    state.name + ': fixture terrain not loaded', fail)
  positionPacket(state, at)
  await sleep(130)
}

function count (item) { return item?.itemCount ?? 0 }

function click (state, slot, { mouseButton = 0, mode = 0, stateId = state.stateId, forged = false } = {}) {
  const { legacy, bot, version } = state
  const stone = bot.registry.itemsByName.stone.id
  const base = { windowId: 0, slot, mouseButton, mode }
  const action = ++state.action
  if (legacy) {
    const item = forged ? { present: true, itemId: stone, itemCount: 63, nbtData: undefined } : { present: false }
    bot._client.write('window_click', { ...base, action, item })
  } else {
    const cursorItem = version === '1.21.4'
      ? (forged ? { itemId: stone, itemCount: 63, addedComponentCount: 0, removedComponentCount: 0, components: [], removeComponents: [] } : { itemCount: 0 })
      : (forged ? { itemId: stone, itemCount: 63, components: [], removeComponents: [] } : undefined)
    bot._client.write('window_click', {
      ...base, stateId, changedSlots: forged ? [{ location: 44, item: cursorItem }] : [], cursorItem
    })
  }
  return action
}

async function check (server, state, index, enabled) {
  const x = 5.5 + index * 160
  const fail = () => problem(server, state)
  const wait = (ready, message) => until(ready, state.version + ': ' + message, fail)
  await teleport(server, state, [x, 4, 5.5])
  if (state.legacy) {
    // Mineflayer attaches the auto-confirmation plugin on login. Disable it
    // after joining because this fixture sends its own raw transaction ACKs.
    state.bot._client.removeAllListeners('transaction')
    state.bot._client.on('transaction', state.observeTransaction)
  }
  state.bot.chat('/morecore test-item stone 5')
  await wait(() => state.drops.length === 1, 'source stack not spawned')
  positionPacket(state, [x + 2, 4, 5.5])
  await wait(() => count(state.slots[36]) === 5 && state.removals.includes(state.drops[0].entityId),
    'cannot pick up trusted source stack')
  const inventory = (source, destination, cursor, where) => {
    assert.equal(count(state.slots[36]), source, where + ': source')
    assert.equal(count(state.slots[9]), destination, where + ': destination')
    assert.equal(count(state.cursor), cursor, where + ': cursor')
    const contents = [...state.slots, state.cursor].filter(item => count(item) > 0)
    assert.ok(contents.every(item => item.itemId === state.bot.registry.itemsByName.stone.id), where + ': item type')
    assert.equal(contents.reduce((sum, item) => sum + count(item), 0), 5, where + ': total')
  }
  const perform = async (slot, options, accepted, expected, message, acknowledge = true) => {
    const before = state.packets.length
    const action = click(state, slot, options)
    if (state.legacy) {
      const ack = () => state.packets.slice(before).find(p => p.name === 'transaction' && p.action === action)
      await wait(ack, 'missing legacy transaction ACK: ' + message)
      assert.equal(ack().accepted, accepted, message)
      if (!accepted && acknowledge) {
        // Vanilla's serverbound acknowledgement for a rejected legacy transaction.
        state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
      }
    }
    await wait(() => {
      const packets = state.packets.slice(before)
      const update = packets.some(p => ['window_items', 'set_slot', 'set_cursor_item'].includes(p.name))
      return update && count(state.slots[36]) === expected[0] &&
        count(state.slots[9]) === expected[1] && count(state.cursor) === expected[2]
    }, 'no authoritative inventory reconciliation: ' + message)
    inventory(...expected, message)
    return action
  }

  if (testOffhandThrow || testOffhandShift) {
    state.bot._client.write('block_dig', {
      status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: 1
    })
    await wait(() => count(state.slots[45]) === 5 && count(state.slots[36]) === 0,
      'server did not switch the original trusted stack to offhand')
  }

  if (!enabled) {
    if (testCursorDrop) {
      click(state, 36, { forged: true })
      click(state, -999, { forged: true })
    } else if (testSlotThrow) click(state, testOffhandThrow ? 45 : 36, { mode: 4, forged: true })
    else if (testOffhandShift) click(state, 45, { mode: 1, forged: true })
    else if (testOffhand) click(state, 36, { mode: 2, mouseButton: 40, forged: true })
    else if (testCollect) click(state, 9, { mode: 6, forged: true })
    else if (testHotbarSwap) click(state, 9, { mode: 2, mouseButton: 0, forged: true })
    else click(state, 36, { forged: true })
    // A following command on the same connection proves the ignored click has
    // had a chance to run; default vanilla compatibility sends no new ACK.
    await teleport(server, state, [x, 4, 7.5])
    if (testOffhandThrow || testOffhandShift) {
      assert.equal(count(state.slots[45]), 5, 'default-off window click debited offhand')
      assert.equal(count(state.slots[36]), 0, 'default-off window click moved the original stack')
      assert.equal(state.drops.length, 1, 'default-off window click created a drop')
    } else inventory(5, 0, 0, 'feature off')
    console.log(`PASS ${state.version}: no inventory movement without opt-in.`)
    return
  }

  if (testSlotThrow) {
    const source = testOffhandThrow ? 45 : 9
    if (!testOffhandThrow) await perform(36, { mode: 1 }, true, [0, 5, 0], 'shift trusted stack to backpack')
    const direct = async (slot, mouseButton, expected, message, accepted = true, stateId = state.stateId) => {
      const first = state.packets.length
      const action = click(state, slot, { mode: 4, mouseButton, stateId, forged: true })
      const ack = () => state.packets.slice(first).find(p => p.name === 'transaction' && p.action === action)
      if (state.legacy) {
        await wait(ack, 'missing throw ACK: ' + message)
        assert.equal(ack().accepted, accepted, message)
        if (!accepted) state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
      }
      await wait(() => state.packets.slice(first).some(p => p.name === 'window_items') &&
        count(state.slots[source]) === expected, 'no throw reconciliation: ' + message)
      assert.equal(count(state.cursor), 0)
      assert.equal(count(state.slots[36]), 0)
    }
    const look = yaw => {
      const flags = state.legacy ? { onGround: true }
        : { flags: { onGround: true, hasHorizontalCollision: false } }
      state.bot._client.write('look', { yaw, pitch: 0, ...flags })
    }
    const original = state.stateId
    look(0)
    await direct(source, 0, 4, 'Q throws precisely one from the selected inventory source')
    if (!state.legacy) {
      assert.notEqual(state.stateId, original, 'window throw must advance state id')
      await direct(source, 0, 4, 'stale Q changes nothing', false, original)
    }
    look(180)
    await direct(source, 1, 0, 'Ctrl+Q throws the remaining stack')
    await direct(source, 1, 0, 'empty slot cannot throw', false)
    const drops = () => state.drops.slice(1).map(p => state.dropItems.get(p.entityId)).filter(Boolean)
    await wait(() => drops().length === 2, 'missing exact thrown stacks')
    const stone = state.bot.registry.itemsByName.stone.id
    assert.deepEqual(drops().map(item => [item.itemId, count(item)]), [[stone, 1], [stone, 4]])
    assert.ok(state.slots.every(slot => count(slot) === 0), 'forged click created an inventory stack')
    console.log(`PASS ${state.version}: Q and Ctrl+Q throw one and then the remaining stack from ${testOffhandThrow ? 'offhand' : 'the backpack'}; stale and empty clicks yield no item.`)
    return
  }

  if (testCursorDrop) {
    const look = yaw => {
      const flags = state.legacy ? { onGround: true }
        : { flags: { onGround: true, hasHorizontalCollision: false } }
      state.bot._client.write('look', { yaw, pitch: 0, ...flags })
    }
    look(0)
    await perform(36, {}, true, [0, 0, 5], 'lift trusted cursor stack')
    const outside = async (mouseButton, accepted, expectedCursor, expectedDrops, stateId = state.stateId) => {
      const first = state.packets.length
      const action = click(state, -999, { mouseButton, stateId, forged: true })
      if (state.legacy) {
        const ack = () => state.packets.slice(first).find(p => p.name === 'transaction' && p.action === action)
        await wait(ack, 'missing cursor-drop acknowledgement')
        assert.equal(ack().accepted, accepted, 'legacy exact cursor-drop acceptance')
        if (!accepted) state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
      }
      await wait(() => state.packets.slice(first).some(p => p.name === 'window_items') &&
        count(state.cursor) === expectedCursor, 'cursor did not reconcile after outside click')
      const drops = () => state.drops.slice(1).map(p => state.dropItems.get(p.entityId)).filter(Boolean)
      await wait(() => drops().length === expectedDrops.length, 'missing exact authoritative drop entities')
      const stone = state.bot.registry.itemsByName.stone.id
      assert.deepEqual(drops().map(item => [item.itemId, count(item)]), expectedDrops.map(count => [stone, count]))
      assert.ok(state.slots.every(slot => count(slot) === 0), 'forged click created an inventory stack')
    }
    const original = state.stateId
    await outside(1, true, 4, [1])
    if (!state.legacy) {
      assert.notEqual(state.stateId, original, 'cursor-only edit must advance state id')
      await outside(1, false, 4, [1], original)
    }
    look(180)
    await outside(0, true, 0, [1, 4])
    await outside(0, false, 0, [1, 4])
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 3, 'empty cursor produced an extra drop')
    console.log(`PASS ${state.version}: server cursor drops exactly one and then the remaining stack; stale and empty clicks yield no item.`)
    return
  }

  if (testOffhandShift) {
    state.bot.chat('/give @s minecraft:stone 63')
    await wait(() => count(state.slots[36]) === 63 && count(state.slots[45]) === 5,
      'server give did not leave distinct trusted main/offhand stacks')
    const edit = async (slot, clickMode, accepted, expected, stateId = state.stateId) => {
      const first = state.packets.length
      const action = click(state, slot, { mode: clickMode, stateId, forged: true })
      const ack = () => state.packets.slice(first).find(p => p.name === 'transaction' && p.action === action)
      if (state.legacy) {
        await wait(ack, 'missing offhand Shift ACK')
        assert.equal(ack().accepted, accepted, 'offhand Shift acceptance was not authoritative')
        if (!accepted) state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
      }
      const observed = () => [count(state.slots[9]), count(state.slots[36]), count(state.slots[45]), count(state.cursor)]
      await wait(() => state.packets.slice(first).some(p => p.name === 'window_items') &&
        observed().every((n, i) => n === expected[i]), 'offhand Shift slots did not match authoritative settlement')
      assert.deepEqual(observed(), expected)
    }
    await edit(36, 0, true, [0, 0, 5, 63])
    await edit(45, 1, false, [0, 0, 5, 63])
    await edit(36, 0, true, [0, 63, 5, 0])
    const before = state.stateId
    await edit(45, 1, true, [4, 64, 0, 0])
    if (!state.legacy) await edit(45, 1, false, [4, 64, 0, 0], before)
    await edit(45, 1, false, [4, 64, 0, 0])
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 1, 'Shift should not spawn ground items')
    console.log(`PASS ${state.version}: backed offhand Shift merges 1 then moves 4 to the first ordinary slot; busy cursor and replay rejected.`)
    return
  }

  if (testOffhand) {
    const stone = state.bot.registry.itemsByName.stone.id
    const cobble = state.bot.registry.itemsByName.cobblestone.id
    const entry = stack => count(stack) ? [stack.itemId, count(stack)] : null
    const swap = async (target, options, accepted, expected) => {
      const first = state.packets.length
      const action = click(state, target, { mode: 2, mouseButton: 40, forged: true, ...options })
      await wait(() => state.packets.slice(first).some(packet => packet.name === 'window_items'),
        'no authoritative inventory after offhand swap')
      if (state.legacy) {
        const ack = state.packets.slice(first).find(packet => packet.name === 'transaction' && packet.action === action)
        assert.equal(ack?.accepted, accepted, 'legacy exact offhand acknowledgement')
        if (!accepted) state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
      }
      assert.deepEqual([9, 36, 45].map(slot => entry(state.slots[slot])), expected)
      assert.equal(count(state.cursor), 0)
    }
    await swap(5, {}, false, [null, [stone, 5], null])
    if (!state.legacy) await swap(36, { stateId: (state.stateId + 1) & 32767 }, false, [null, [stone, 5], null])
    await swap(36, {}, true, [null, null, [stone, 5]])
    await teleport(server, state, [x, 4, 5.5])
    state.bot.chat('/morecore test-item cobblestone 3')
    await wait(() => new Set(state.drops.map(drop => drop.entityId)).size === 2, 'second stack did not spawn')
    positionPacket(state, [x + 2, 4, 5.5])
    await wait(() => state.slots[36]?.itemId === cobble && count(state.slots[36]) === 3, 'second trusted stack not collected')
    await swap(36, {}, true, [null, [stone, 5], [cobble, 3]])
    await swap(9, {}, true, [[cobble, 3], [stone, 5], null])
    assert.equal(state.slots.reduce((sum, item) => sum + count(item), count(state.cursor)), 8)
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 2, 'offhand swap spawned extra entities')
    console.log(`PASS ${state.version}: F swaps attested stacks between ordinary slots and offhand; special/stale attempts refused.`)
    return
  }

  if (testCollect) {
    const starter = testSplitCollect ? [2, 0, 3] : [0, 0, 5]
    await perform(36, { mouseButton: testSplitCollect ? 1 : 0 }, true, starter, 'pick up the trusted starter stack')
    await teleport(server, state, [x, 4, 5.5])
    state.bot.chat('/morecore test-item stone 64')
    await wait(() => new Set(state.drops.map(drop => drop.entityId)).size === 2, 'second stack did not spawn')
    positionPacket(state, [x + 2, 4, 5.5])
    await wait(() => count(state.slots[37]) === 64, 'the second stack did not avoid the reserved source')
    const collect = async (target, options, accepted, expected) => {
      const first = state.packets.length
      const action = click(state, target, { mode: 6, forged: true, ...options })
      await wait(() => state.packets.slice(first).some(packet => packet.name === 'window_items'),
        'no authoritative inventory after double click')
      if (state.legacy) {
        const ack = state.packets.slice(first).find(packet => packet.name === 'transaction' && packet.action === action)
        assert.equal(ack?.accepted, accepted, 'legacy exact double-click acknowledgement')
        if (!accepted) state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
      }
      assert.deepEqual([count(state.slots[36]), count(state.slots[37]), count(state.cursor)], expected)
      assert.equal(state.slots.reduce((sum, item) => sum + count(item), count(state.cursor)), 69,
        'double click must conserve the item count')
    }
    const before = [starter[0], 64, starter[2]]
    const target = testSplitCollect ? 9 : 36
    await collect(37, {}, false, before)
    if (!state.legacy) await collect(target, { stateId: (state.stateId + 1) & 32767 }, false, before)
    await collect(target, {}, true, [0, 5, 64])
    state.bot._client.write('close_window', { windowId: 0 })
    await wait(() => count(state.slots[36]) === 64 && count(state.cursor) === 0,
      'close did not refund the collected stack')
    assert.equal(count(state.slots[37]), 5)
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 2, 'collection spawned a ghost ground stack')
    console.log(`PASS ${state.version}: double click caps at 64; leaves the excess, restores the reserved slot on close, and ignores forged slot/cursor data.`)
    return
  }

  if (testDragSource) {
    await perform(36, { mouseButton: 1 }, true, [2, 0, 3], 'split the trusted source')
    const drag = (slot, mouseButton, expected, message) =>
      perform(slot, { mode: 5, mouseButton, forged: true }, true, expected, message)
    await drag(-999, 0, [2, 0, 3], 'start left drag')
    for (const slot of [36, 36, 9]) {
      await drag(slot, 1, [2, 0, 3], 'queue source and another slot without writes')
    }
    await drag(-999, 2, [3, 1, 1], 'finish deposits into the exact source once')
    state.bot._client.write('close_window', { windowId: 0 })
    await wait(() => count(state.slots[36]) === 4 && count(state.cursor) === 0,
      'odd remainder must return to the same split source')
    inventory(4, 1, 0, 'exact remainder refunded')
    assert.equal(state.drops.length, 1, 'drag must not emit ground items')
    console.log(`PASS ${state.version}: drag includes a split origin and closes with no loss or duplication.`)
    return
  }

  if (testLeftDrag) {
    await perform(36, {}, true, [0, 0, 5], 'pick up trusted source')
    const drag = (slot, mouseButton, accepted, expected, message) =>
      perform(slot, { mode: 5, mouseButton, forged: true }, accepted, expected, message)
    await drag(-999, 0, true, [0, 0, 5], 'start left drag')
    await drag(9, 1, true, [0, 0, 5], 'queue first slot')
    await drag(-999, 6, false, [0, 0, 5], 'reject mixed right-drag finish')
    await drag(-999, 2, false, [0, 0, 5], 'mixed sequence cannot be replayed')
    await drag(-999, 0, true, [0, 0, 5], 'restart left drag')
    for (const slot of [9, 9, 10]) {
      await drag(slot, 1, true, [0, 0, 5], 'queue unique destinations without writes')
    }
    await drag(-999, 2, true, [0, 2, 1], 'finish deposits two in both slots, leaving the excess')
    assert.equal(count(state.slots[10]), 2)
    state.bot._client.write('close_window', { windowId: 0 })
    await wait(() => count(state.slots[36]) === 1 && count(state.cursor) === 0,
      'odd remainder must return to the exact source')
    assert.equal(state.drops.length, 1, 'left drag must not emit ground items')
    console.log(`PASS ${state.version}: left drag splits evenly; denies mixed phases; preserves the odd remainder.`)
    return
  }

  if (testRightDrag) {
    await perform(36, {}, true, [0, 0, 5], 'pick up trusted source')
    const drag = (slot, mouseButton, accepted, expected, message) =>
      perform(slot, { mode: 5, mouseButton, forged: true }, accepted, expected, message)
    await drag(-999, 6, false, [0, 0, 5], 'end without start')
    await drag(-999, 4, true, [0, 0, 5], 'start right drag')
    await drag(9, 5, true, [0, 0, 5], 'mark first ordinary slot')
    await drag(9, 5, true, [0, 0, 5], 'marking the same slot twice does not add another unit')
    await drag(10, 5, true, [0, 0, 5], 'mark second ordinary slot')
    await drag(-999, 6, true, [0, 1, 3], 'finish deposits one in each unique slot')
    assert.equal(count(state.slots[10]), 1)
    await drag(-999, 4, true, [0, 1, 3], 'start a second gesture')
    await drag(11, 5, true, [0, 1, 3], 'mark a slot without committing')
    state.bot._client.write('close_window', { windowId: 0 })
    await wait(() => count(state.slots[36]) === 3 && count(state.cursor) === 0,
      'incomplete drag must refund exactly what remained on the cursor')
    inventory(3, 1, 0, 'unfinished gesture refunded')
    assert.equal(count(state.slots[10]), 1)
    assert.equal(count(state.slots[11]), 0)
    await drag(-999, 6, false, [3, 1, 0], 'late finish after close is ignored')
    assert.equal(state.drops.length, 1, 'right drag must not emit ground items')
    console.log(`PASS ${state.version}: right drag commits only unique validated slots and an unfinished drag refunds the cursor.`)
    return
  }

  if (testHotbarSwap || testCursorSwap) {
    await perform(36, {}, true, [0, 0, 5], 'pick up trusted stone for the main slot')
    await perform(9, {}, true, [0, 5, 0], 'park trusted stone in main inventory')
    await teleport(server, state, [x, 4, 5.5])
    state.bot.chat('/morecore test-item cobblestone 3')
    await wait(() => new Set(state.drops.map(drop => drop.entityId)).size === 2, 'second trusted stack did not spawn')
    positionPacket(state, [x + 2, 4, 5.5])
    const stone = state.bot.registry.itemsByName.stone.id
    const cobble = state.bot.registry.itemsByName.cobblestone.id
    const at = slot => { const item = state.slots[slot]; return count(item) ? [item.itemId, count(item)] : null }
    await wait(() => at(36)?.[0] === cobble && at(36)?.[1] === 3, 'could not collect cobblestone into the hotbar')
    if (testCursorSwap) {
      const cursorState = () => count(state.cursor) ? [state.cursor.itemId, count(state.cursor)] : null
      const exact = (main, hotbar, cursor) => {
        assert.deepEqual([at(9), at(36), cursorState()], [main, hotbar, cursor])
        assert.equal(state.slots.reduce((sum, item) => sum + count(item), count(state.cursor)), 8,
          'cursor swap changed the total inventory count')
      }
      const cursorClick = async (target, options, accepted, expected) => {
        const first = state.packets.length
        const action = click(state, target, { ...options, forged: true })
        await wait(() => state.packets.slice(first).some(packet => packet.name === 'window_items'),
          'no authoritative inventory after cursor click')
        if (state.legacy) {
          const ack = state.packets.slice(first).find(packet => packet.name === 'transaction' && packet.action === action)
          assert.equal(ack?.accepted, accepted, 'legacy exact cursor acknowledgement')
          if (!accepted) state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
          await wait(() => state.packets.slice(first).some(packet =>
            packet.name === 'set_slot' && packet.windowId === -1 && packet.slot === -1), 'no legacy carried item')
        }
        exact(...expected)
      }
      const close = async (expected) => {
        const first = state.packets.length
        state.bot._client.write('close_window', { windowId: 0 })
        await wait(() => state.packets.slice(first).some(packet => packet.name === 'window_items') &&
          count(state.cursor) === 0, 'close did not refund the displaced item')
        exact(...expected)
      }
      await cursorClick(36, { mouseButton: 1 }, true, [[stone, 5], [cobble, 1], [cobble, 2]])
      await cursorClick(9, {}, false, [[stone, 5], [cobble, 1], [cobble, 2]])
      await close([[stone, 5], [cobble, 3], null])
      const before = state.stateId
      await cursorClick(36, {}, true, [[stone, 5], null, [cobble, 3]])
      if (!state.legacy) {
        assert.notEqual(state.stateId, before, 'pickup did not advance the state id')
        await cursorClick(9, { stateId: before }, false, [[stone, 5], null, [cobble, 3]])
      }
      await cursorClick(9, { mouseButton: 1 }, false, [[stone, 5], null, [cobble, 3]])
      await cursorClick(9, {}, true, [[cobble, 3], null, [stone, 5]])
      await close([[cobble, 3], [stone, 5], null])
      assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 2, 'swap spawned a ghost ground stack')
      console.log(`PASS ${state.version}: left cursor swap uses the reserved return slot; refuses split/right/stale attempts and ignores forged counts.`)
      return
    }
    const before = state.stateId
    const checkSwap = async (target, key, accepted, expected, stateId = state.stateId) => {
      const first = state.packets.length
      const action = click(state, target, { mouseButton: key, mode: 2, stateId, forged: true })
      await wait(() => state.packets.slice(first).some(packet => packet.name === 'window_items'),
        'no authoritative inventory after number-key swap')
      if (state.legacy) {
        const ack = state.packets.slice(first).find(packet => packet.name === 'transaction' && packet.action === action)
        assert.equal(ack?.accepted, accepted, 'legacy exact swap acknowledgement')
        if (!accepted) state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
      }
      assert.deepEqual([at(9), at(36), at(44)], expected)
      assert.equal(count(state.cursor), 0, 'swap must not involve cursor')
      assert.equal(state.slots.reduce((sum, item) => sum + count(item), 0), 8, 'swap changed total item count')
    }
    await checkSwap(9, 0, true, [[cobble, 3], [stone, 5], null])
    if (!state.legacy) {
      assert.notEqual(state.stateId, before, 'swap did not advance window state')
      await checkSwap(9, 0, false, [[cobble, 3], [stone, 5], null], before)
    }
    await checkSwap(9, 41, false, [[cobble, 3], [stone, 5], null])
    await checkSwap(5, 0, false, [[cobble, 3], [stone, 5], null])
    await checkSwap(36, 8, true, [[cobble, 3], null, [stone, 5]])
    await checkSwap(44, 8, true, [[cobble, 3], null, [stone, 5]])
    await checkSwap(44, 0, true, [[cobble, 3], [stone, 5], null])
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 2, 'swap spawned a ghost ground stack')
    console.log(`PASS ${state.version}: number keys swap exact trusted stacks with occupied/empty hotbar slots, ignore forged cursor, refuse stale and special slots.`)
    return
  }

  const prePickupState = state.stateId
  await perform(36, { forged: true }, true, [0, 0, 5], 'pick up whole stack')
  if (!state.legacy) {
    assert.notEqual(state.stateId, prePickupState, 'accepted click did not advance stateId')
    const before = state.packets.length
    await perform(9, { stateId: prePickupState, forged: true }, false, [0, 0, 5], 'stale state')
    assert.ok(state.packets.slice(before).some(p => p.name === 'window_items'), 'stale modern click did not send a full authoritative snapshot')
  }
  const rejected = await perform(5, {}, false, [0, 0, 5], 'armor slot', !state.legacy)
  if (state.legacy) {
    const before = state.packets.length
    const blocked = click(state, 9)
    await wait(() => state.packets.slice(before).some(p => p.name === 'window_items'),
      'no authoritative inventory while a legacy rejection was pending')
    assert.ok(!state.packets.slice(before).some(p => p.name === 'transaction' && p.action === blocked),
      'unexpected second legacy transaction while rejection pending')
    inventory(0, 0, 5, 'legacy click before matching ACK')
    state.bot._client.write('transaction', { windowId: 0, action: rejected, accepted: true })
  }
  await perform(9, { mouseButton: 2, mode: 2 }, false, [0, 0, 5], 'unsupported hotbar swap')
  await perform(9, { mode: 1 }, false, [0, 0, 5], 'shift click with occupied cursor')
  await perform(9, {}, true, [0, 5, 0], 'place in empty slot')
  await perform(9, {}, true, [0, 0, 5], 'pick back up')
  const before = state.packets.length
  state.bot._client.write('close_window', { windowId: 0 })
  await wait(() => state.packets.length > before && count(state.slots[9]) === 5 &&
    count(state.cursor) === 0, 'close did not restore cursor to source')
  inventory(0, 5, 0, 'after close')
  await perform(9, { mouseButton: 1 }, true, [0, 2, 3], 'right click lifts rounded-up half')
  await perform(36, { mouseButton: 1, forged: true }, true, [1, 2, 2], 'right click puts exactly one in the hotbar')
  const beforeSplitClose = state.packets.length
  state.bot._client.write('close_window', { windowId: 0 })
  await wait(() => state.packets.length > beforeSplitClose && count(state.slots[9]) === 4 &&
    count(state.cursor) === 0, 'close did not refund remaining split cursor into source')
  inventory(1, 4, 0, 'after partially placing a split stack and closing')
  await perform(36, {}, true, [0, 4, 1], 'pick up the single matching item')
  await perform(9, {}, true, [0, 5, 0], 'left click merges matching stacks')
  await perform(9, { mode: 1 }, true, [5, 0, 0], 'shift click sends main inventory to hotbar')
  await perform(36, { mode: 1, mouseButton: 1 }, true, [0, 5, 0], 'shift right click sends hotbar to main inventory')
  await perform(9, { mouseButton: 1 }, true, [0, 2, 3], 'split again to exercise shift merge')
  await perform(36, {}, true, [3, 2, 0], 'seed matching stack in hotbar')
  await perform(36, { mode: 1 }, true, [0, 5, 0], 'shift click merges before using an empty slot')
  assert.equal(state.drops.length, 1, 'inventory actions spawned a ghost ground stack')
  console.log(`PASS ${state.version}: split/place/close, matching merge, Shift in both directions, invalid-click reconciliation and no duplication.`)
}

try {
  for (const enabled of [false, true]) {
    const server = await launch(enabled ? 'opt-in' : 'default-off', enabled)
    await Promise.all(profiles.map((profile, index) => check(server, enter(server, profile), index, enabled)))
    await stop(server, true)
  }
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
