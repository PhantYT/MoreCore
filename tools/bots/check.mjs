// Integration check: one bot per client version joins a running MoreCore server at the same time,
// and the bots check what players need: status ping, login, chunks, seeing each other, movement,
// rotation, sneaking, arm swings, building in creative mode, held items, chat, commands and leaving.
//
//   node check.mjs                      # server on 127.0.0.1:25565
//   MC_PORT=25599 MC_STAY=40 node check.mjs
//   node check.mjs --write-ops DIR      # make the bots operators of the server in DIR (ops.json)
//
// Environment: MC_HOST, MC_PORT, MC_VERSIONS (comma-separated), MC_STAY (seconds to stay connected
// at the end; above 30 it also checks keep-alive), MC_BOTS_PER_VERSION (default 1).
// MC_SPLIT_VISIBILITY_TEST=1 additionally exercises concurrent opposite region splits.
// Exit code 0 when every check passed.

import mineflayer from 'mineflayer'
import mc from 'minecraft-protocol'
import minecraftData from 'minecraft-data'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { createHash } from 'node:crypto'
import { writeFileSync } from 'node:fs'
import { join as joinPath } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'

const env = process.env
const HOST = env.MC_HOST ?? '127.0.0.1'
const PORT = Number(env.MC_PORT ?? 25565)
const VERSIONS = (env.MC_VERSIONS ?? '1.16.5,1.21.4,1.21.11').split(',').map((s) => s.trim()).filter(Boolean)
const STAY_SECONDS = Number(env.MC_STAY ?? 3)
const PER_VERSION = Math.max(1, Number(env.MC_BOTS_PER_VERSION ?? 1))

let failures = 0
let passes = 0

function report (ok, name, detail = '') {
  if (ok) passes++
  else failures++
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `: ${detail}` : ''}`)
}

async function waitFor (pred, ms, step = 25) {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (pred()) return true
    await sleep(step)
  }
  return Boolean(pred())
}

const fmt = (p) => (p ? `${p.x.toFixed(2)} ${p.y.toFixed(2)} ${p.z.toFixed(2)}` : 'none')

function angleDiff (a, b) {
  const d = Math.abs(a - b) % (2 * Math.PI)
  return Math.min(d, 2 * Math.PI - d)
}

function botName (version, n) {
  return `bot${version.replaceAll('.', '')}${PER_VERSION > 1 ? `_${n}` : ''}`.slice(0, 16)
}

/** The UUID an offline-mode server gives a player name. */
function offlineUuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 0x0f) | 0x30
  b[8] = (b[8] & 0x3f) | 0x80
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

if (process.argv[2] === '--write-ops') {
  const names = VERSIONS.flatMap((v) => Array.from({ length: PER_VERSION }, (_, n) => botName(v, n)))
  const ops = names.map((name) => ({ uuid: offlineUuid(name), name, level: 4, bypassesPlayerLimit: false }))
  writeFileSync(joinPath(process.argv[3], 'ops.json'), JSON.stringify(ops, null, 2))
  process.exit(0)
}

function join (version, n) {
  const username = botName(version, n)
  const bot = mineflayer.createBot({
    host: HOST,
    port: PORT,
    username,
    version,
    auth: 'offline',
    logErrors: false,
    hideErrors: true,
    checkTimeoutInterval: 60_000
  })
  bot.messages = []
  bot.swingsSeen = new Map()
  bot.on('messagestr', (m) => bot.messages.push(m))
  bot.on('entitySwingArm', (e) => {
    if (e?.username) bot.swingsSeen.set(e.username, (bot.swingsSeen.get(e.username) ?? 0) + 1)
  })
  bot.on('kicked', (reason) => { bot.kickReason = typeof reason === 'string' ? reason : JSON.stringify(reason) })
  bot.on('end', (reason) => { bot.endReason = reason ?? 'ended' })
  bot.on('error', (e) => { bot.lastError = e })
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${username}: no spawn within 30 s`)), 30_000)
    bot.once('spawn', () => { clearTimeout(timer); resolve(bot) })
    bot.once('kicked', (reason) => { clearTimeout(timer); reject(new Error(`${username} kicked: ${JSON.stringify(reason)}`)) })
    bot.once('error', (e) => { clearTimeout(timer); reject(new Error(`${username}: ${e.message}`)) })
    bot.once('end', (reason) => { clearTimeout(timer); reject(new Error(`${username} disconnected: ${reason}`)) })
  })
}

async function checkStatus () {
  for (const version of VERSIONS) {
    try {
      const res = await mc.ping({ host: HOST, port: PORT, version })
      const protocol = minecraftData(version).version.version
      report(res.version.protocol === protocol, `status ${version}`,
        `"${res.version.name}" protocol ${res.version.protocol}, ${res.players.online}/${res.players.max} online`)
    } catch (e) {
      report(false, `status ${version}`, e.message)
    }
  }
}

async function checkWorld (bots) {
  for (const bot of bots) {
    const loaded = await Promise.race([bot.waitForChunksToLoad().then(() => true), sleep(15_000).then(() => false)])
    const pos = bot.entity.position
    const below = bot.blockAt(pos.offset(0, -1, 0))
    const columns = bot.world.getColumns().length
    report(loaded && below?.name === 'grass_block', `${bot.username} world`,
      `at ${fmt(pos)} on ${below?.name ?? 'nothing'}, ${columns} chunks loaded`)
  }
}

async function checkVisibility (bots) {
  for (const bot of bots) {
    for (const other of bots) {
      if (bot === other) continue
      const seen = await waitFor(() => bot.players[other.username]?.entity, 5000)
      const e = bot.players[other.username]?.entity
      const d = e ? e.position.distanceTo(other.entity.position) : NaN
      report(seen && d < 0.1, `${bot.username} sees ${other.username}`, seen ? `${d.toFixed(3)} blocks off` : 'not spawned')
    }
  }
}

async function checkMovement (bots) {
  for (const mover of bots) {
    const start = mover.entity.position.clone()
    await mover.look(Math.random() * 2 * Math.PI, 0, true)
    mover.setControlState('forward', true)
    await sleep(800)
    mover.setControlState('forward', false)
    await sleep(600)
    const end = mover.entity.position
    report(end.distanceTo(start) > 1, `${mover.username} walks`, `${fmt(start)} -> ${fmt(end)}`)
    for (const other of bots) {
      if (other === mover) continue
      const close = () => {
        const e = other.players[mover.username]?.entity
        return e && e.position.distanceTo(end) < 0.05
      }
      const ok = await waitFor(close, 2000)
      const e = other.players[mover.username]?.entity
      report(ok, `${other.username} sees ${mover.username} move`, `at ${fmt(e?.position)}, expected ${fmt(end)}`)
    }
  }
}

async function checkRotation (bots) {
  for (const mover of bots) {
    const yaw = Math.random() * 2 * Math.PI
    const pitch = (Math.random() - 0.5) * 2
    await mover.look(yaw, pitch, true)
    await sleep(100)
    for (const other of bots) {
      if (other === mover) continue
      const ok = await waitFor(() => {
        const e = other.players[mover.username]?.entity
        return e && angleDiff(e.yaw, mover.entity.yaw) < 0.05 && Math.abs(e.pitch - mover.entity.pitch) < 0.05
      }, 2000)
      const e = other.players[mover.username]?.entity
      report(ok, `${other.username} sees ${mover.username} turn`,
        `yaw ${e?.yaw.toFixed(2)} / ${mover.entity.yaw.toFixed(2)}, pitch ${e?.pitch.toFixed(2)} / ${mover.entity.pitch.toFixed(2)}`)
    }
  }
}

function sneakingAsSeen (viewer, target) {
  const e = viewer.players[target.username]?.entity
  const flags = e?.metadata?.[0]
  return typeof flags === 'number' ? (flags & 0x02) !== 0 : undefined
}

async function checkSneak (bots) {
  for (const mover of bots) {
    for (const state of [true, false]) {
      mover.setControlState('sneak', state)
      await sleep(150)
      for (const other of bots) {
        if (other === mover) continue
        const ok = await waitFor(() => sneakingAsSeen(other, mover) === state, 2000)
        report(ok, `${other.username} sees ${mover.username} ${state ? 'sneak' : 'stand up'}`,
          `flag ${sneakingAsSeen(other, mover)}`)
      }
    }
  }
}

async function checkSwing (bots) {
  for (const mover of bots) {
    mover.swingArm('right')
    for (const other of bots) {
      if (other === mover) continue
      const ok = await waitFor(() => (other.swingsSeen.get(mover.username) ?? 0) > 0, 2000)
      report(ok, `${other.username} sees ${mover.username} swing`)
    }
  }
}

/** A ground block near `bot` to build on: grass, free above and east of it, nobody standing there. */
// A player is 0.6 blocks wide, so one standing near the edge of a column also stands in the
// neighbouring one. The server refuses to put a solid block inside any player, as vanilla does.
function standsIn (bot, x, z, margin = 0.1) {
  const p = bot.entity.position
  const half = 0.3 + margin
  return p.x + half > x && p.x - half < x + 1 && p.z + half > z && p.z - half < z + 1
}

function buildSpot (bot, bots) {
  const feet = bot.entity.position.floored()
  const taken = (x, z) => bots.some((b) => standsIn(b, x, z))
  const eye = bot.entity.position.offset(0, bot.entity.eyeHeight, 0)
  for (const r of [2, 3]) {
    for (let dx = -r; dx <= r; dx++) {
      for (let dz = -r; dz <= r; dz++) {
        if (Math.max(Math.abs(dx), Math.abs(dz)) !== r) continue
        const spot = feet.offset(dx, -1, dz)
        const free = (p) => bot.blockAt(p)?.name === 'air'
        const ok = bot.blockAt(spot)?.name === 'grass_block' &&
          free(spot.offset(0, 1, 0)) && free(spot.offset(1, 1, 0)) && free(spot.offset(0, 2, 0)) &&
          !taken(spot.x, spot.z) && !taken(spot.x + 1, spot.z) &&
          spot.offset(1.5, 1.5, 0.5).distanceTo(eye) < 4.5
        if (ok) return spot
      }
    }
  }
  return null
}

async function everyoneSees (bots, pos, test, ms = 3000) {
  const seen = await Promise.all(bots.map((b) => waitFor(() => test(b.blockAt(pos)), ms)))
  const views = bots.map((b) => `${b.username}: ${b.blockAt(pos)?.name ?? 'nothing'}`)
  return [seen.every(Boolean), views.join(', ')]
}

async function holdItem (bot, hotbar, name) {
  const Item = prismarineItem(bot.registry)
  await bot.creative.setInventorySlot(36 + hotbar, new Item(bot.registry.itemsByName[name].id, 1))
  bot.setQuickBarSlot(hotbar)
  await sleep(100)
}

async function checkBuilding (bots) {
  for (const bot of bots) {
    bot.chat('/gamemode creative')
    const ok = await waitFor(() => bot.game.gameMode === 'creative', 3000)
    report(ok, `${bot.username} switches to creative`, `game mode ${bot.game.gameMode}`)
  }
  if (!bots.every((b) => b.game.gameMode === 'creative')) return
  for (const bot of bots) {
    const others = bots.filter((b) => b !== bot)
    const spot = buildSpot(bot, bots)
    if (!spot) {
      report(false, `${bot.username} builds`, 'no free spot nearby')
      continue
    }
    try {
      await bot.dig(bot.blockAt(spot))
      const [dug, views] = await everyoneSees(bots, spot, (b) => b?.name === 'air')
      report(dug, `${bot.username} breaks a block, everyone sees it`, views)

      await holdItem(bot, 0, 'stone')
      for (const other of others) {
        const holds = await waitFor(() => other.players[bot.username]?.entity?.heldItem?.name === 'stone', 3000)
        report(holds, `${other.username} sees ${bot.username} hold stone`,
          other.players[bot.username]?.entity?.heldItem?.name ?? 'empty hand')
      }
      await bot.placeBlock(bot.blockAt(spot.offset(0, -1, 0)), new Vec3(0, 1, 0))
      const [placed, views2] = await everyoneSees(bots, spot, (b) => b?.name === 'stone')
      report(placed, `${bot.username} places stone, everyone sees it`, views2)

      // Logs take the axis of the clicked face: up on the stone, then east on that log.
      await holdItem(bot, 1, 'oak_log')
      await bot.placeBlock(bot.blockAt(spot), new Vec3(0, 1, 0))
      await bot.placeBlock(bot.blockAt(spot.offset(0, 1, 0)), new Vec3(1, 0, 0))
      const axis = (b) => b?.getProperties?.().axis
      const [up, views3] = await everyoneSees(bots, spot.offset(0, 1, 0), (b) => b?.name === 'oak_log' && axis(b) === 'y')
      const [side] = await everyoneSees(bots, spot.offset(1, 1, 0), (b) => b?.name === 'oak_log' && axis(b) === 'x')
      const axes = bots.map((b) => `${b.username}: ${axis(b.blockAt(spot.offset(0, 1, 0)))}/${axis(b.blockAt(spot.offset(1, 1, 0)))}`)
      report(up && side, `${bot.username} places logs on two faces, everyone sees the axes`, up ? axes.join(', ') : views3)
    } catch (e) {
      const inside = bots.filter((b) => standsIn(b, spot.x, spot.z, 0) || standsIn(b, spot.x + 1, spot.z, 0))
      const note = inside.length ? ` (standing there: ${inside.map((b) => b.username).join(', ')})` : ''
      report(false, `${bot.username} builds`, e.message + note)
    }
  }
}

async function checkChat (bots) {
  for (const sender of bots) {
    const text = `hello from ${sender.username} ${Math.floor(Math.random() * 1e6)}`
    sender.chat(text)
    for (const other of bots) {
      const ok = await waitFor(() => other.messages.some((m) => m.includes(text)), 3000)
      report(ok, `${other.username} gets chat from ${sender.username}`, ok ? '' : `last: ${other.messages.at(-1)}`)
    }
  }
}

async function checkCommands (bots) {
  for (const bot of bots) {
    const before = bot.messages.length
    bot.chat('/list')
    const ok = await waitFor(() => bot.messages.slice(before).some((m) => m.includes(`There are ${bots.length} of a max`)), 3000)
    report(ok, `${bot.username} /list`, bot.messages.slice(before).join(' | '))
    const before2 = bot.messages.length
    bot.chat('/tps')
    const ok2 = await waitFor(() => bot.messages.slice(before2).some((m) => m.startsWith('TPS:')), 3000)
    report(ok2, `${bot.username} /tps`, bot.messages.slice(before2).join(' | '))
  }
}

async function checkRegions (bots) {
  const local = bots[0]
  const traveler = bots.find((b) => b.version !== local.version) ?? bots[1]
  const distance = 1024.5
  const y = local.entity.position.y
  traveler.chat(`/tp ${distance} ${y} 0.5`)
  const traveled = await waitFor(() => Math.abs(traveler.entity.position.x - distance) < 1 &&
    traveler.blockAt(new Vec3(1024, Math.floor(y) - 1, 0))?.name === 'grass_block', 7000)
  report(traveled, 'distant teleport streams chunks from the new region', fmt(traveler.entity.position))
  if (!traveled) return

  const expectedRegions = env.MC_THREAD_MODE === 'single' ? 1 : 2
  const statsAt = local.messages.length
  local.chat('/tps')
  const stats = await waitFor(() => local.messages.slice(statsAt).some((m) =>
    m.includes(`regions: ${expectedRegions}, tick workers: ${expectedRegions}`)), 4000)
  report(stats, 'distant player is routed to the configured regional tick', local.messages.slice(statsAt).join(' | '))
  const outOfView = await waitFor(() => !local.players[traveler.username]?.entity &&
    !traveler.players[local.username]?.entity, 4000)
  report(outOfView && Boolean(local.players[traveler.username]), 'distant regions drop visible entities but keep the global tab list')
  const message = 'hello across regions'
  traveler.chat(message)
  report(await waitFor(() => local.messages.some((m) => m.includes(message)), 3000),
    'chat reaches other regions')

  // Commands and player IDs remain global; returning should restore tracking without reconnect.
  traveler.chat(`/tp ${local.username}`)
  const rejoined = await waitFor(() => traveler.entity.position.distanceTo(local.entity.position) < 2 &&
    local.players[traveler.username]?.entity && traveler.players[local.username]?.entity, 7000)
  report(rejoined, 'cross-region /tp rejoins player tracking', fmt(traveler.entity.position))
}

// Distinct viewers are split and reunited in one burst; the tab audience stays global.
async function checkConcurrentSplits (bots) {
  const [anchor, east, west] = bots
  const y = anchor.entity.position.y
  const sees = (viewer, target) => Boolean(viewer.players[target.username]?.entity)
  const trio = [anchor, east, west]
  const allVisible = () => trio.every(a => trio.every(b => a === b || sees(a, b)))
  const allHidden = () => trio.every(a => trio.every(b => a === b ||
    (Boolean(a.players[b.username]) && !sees(a, b))))
  anchor.chat(`/tp 0.5 ${y} 0.5`)
  east.chat(`/tp ${anchor.username}`)
  west.chat(`/tp ${anchor.username}`)
  if (!await waitFor(allVisible, 5000)) {
    report(false, 'all three versions initially see each other')
    return
  }
  east.chat(`/tp 1024.5 ${y} 0.5`)
  west.chat(`/tp -1023.5 ${y} 0.5`)
  const ready = await waitFor(() => Math.abs(east.entity.position.x - 1024.5) < 0.01 &&
    Math.abs(west.entity.position.x + 1023.5) < 0.01 &&
    east.blockAt(new Vec3(1024, Math.floor(y) - 1, 0))?.name === 'grass_block' &&
    west.blockAt(new Vec3(-1024, Math.floor(y) - 1, 0))?.name === 'grass_block' && allHidden(), 7000)
  report(ready, 'simultaneous opposite splits remove all stale entities without dropping tab entries')
  if (!ready) return
  const statsAt = anchor.messages.length
  const expectedRegions = env.MC_THREAD_MODE === 'single' ? 1 : 3
  anchor.chat('/tps')
  report(await waitFor(() => anchor.messages.slice(statsAt).some(m =>
    m.includes(`regions: ${expectedRegions},`)), 4000),
  'the simultaneous splits reached the configured region topology')
  east.chat(`/tp ${anchor.username}`)
  west.chat(`/tp ${anchor.username}`)
  report(await waitFor(allVisible, 7000), 'concurrent shared-target returns restore all directed viewers')
}

// Opt-in local fixture: both client and server have view distance at least 2,
// and the server caps it at 2, making the player tracking radius exactly 16 blocks.
async function checkWithinChunkVisibility (bots) {
  const [viewer, mover] = bots
  const y = viewer.entity.position.y
  // Check untouched terrain in the same two target chunks. Earlier block
  // scenarios can place stone on the test aisle at z=0.
  const terrainAt = x => new Vec3(x, Math.floor(y) - 1, 8)
  viewer.chat(`/tp 0.5 ${y} 0.5`)
  mover.chat(`/tp 16.8 ${y} 0.5`)
  const posReady = await waitFor(() => Math.abs(viewer.entity.position.x - 0.5) < 0.01 &&
    Math.abs(mover.entity.position.x - 16.8) < 0.01 &&
    viewer.blockAt(terrainAt(16))?.name === 'grass_block' &&
    mover.blockAt(terrainAt(0))?.name === 'grass_block', 5000)
  const sees = (a, b) => Boolean(a.players[b.username]?.entity)
  const hidden = () => !sees(viewer, mover) && !sees(mover, viewer)
  const start = posReady && await waitFor(hidden, 2000)
  const detail = start ? '' : [
    `phase=${posReady ? 'visibility' : 'teleport-or-chunks'}`,
    `viewer=${fmt(viewer.entity?.position)}`,
    `mover=${fmt(mover.entity?.position)}`,
    `viewer floor at x16=${viewer.blockAt(terrainAt(16))?.name ?? 'unloaded'}`,
    `mover floor at x0=${mover.blockAt(terrainAt(0))?.name ?? 'unloaded'}`,
    `sees=${sees(viewer, mover)}/${sees(mover, viewer)}`
  ].join(', ')
  report(start, 'stationary viewer and mover are hidden just outside tracking distance', detail)
  if (!start) return
  const moveTo = x => {
    mover.entity.position.x = x
    mover._client.write('position', { x, y, z: 0.5, onGround: true, flags: { onGround: true } })
  }
  moveTo(16.1)
  report(await waitFor(() => sees(viewer, mover) && sees(mover, viewer), 2500),
    'movement within a chunk reveals a stationary viewer and the mover to each other')
  moveTo(16.8)
  report(await waitFor(hidden, 2500),
    'movement within a chunk hides both players again without unloading chunks')
}

async function checkLeave (bots) {
  const leaver = bots.at(-1)
  const rest = bots.slice(0, -1)
  leaver.quit()
  for (const other of rest) {
    const ok = await waitFor(() => !other.players[leaver.username], 3000)
    const left = await waitFor(() => other.messages.some((m) => m.includes(`${leaver.username} left the game`)), 3000)
    report(ok && left, `${other.username} sees ${leaver.username} leave`)
  }
  return rest
}

async function main () {
  console.log(`MoreCore bot check: ${HOST}:${PORT}, versions ${VERSIONS.join(', ')}`)
  await checkStatus()

  const wanted = VERSIONS.flatMap((v) => Array.from({ length: PER_VERSION }, (_, n) => [v, n]))
  const results = await Promise.allSettled(wanted.map(([v, n]) => join(v, n)))
  const bots = []
  for (const [i, r] of results.entries()) {
    const name = botName(...wanted[i])
    if (r.status === 'fulfilled') bots.push(r.value)
    report(r.status === 'fulfilled', `${name} joins`, r.status === 'rejected' ? r.reason.message : `entity ${r.value.entity.id}`)
  }
  if (bots.length === 0) return

  await checkWorld(bots)
  if (bots.length > 1) {
    await checkVisibility(bots)
    await checkMovement(bots)
    await checkRotation(bots)
    await checkSneak(bots)
    await checkSwing(bots)
  }
  await checkBuilding(bots)
  await checkChat(bots)
  await checkCommands(bots)
  if (bots.length > 1 && env.MC_REGION_TEST === '1') await checkRegions(bots)
  if (bots.length >= 3 && env.MC_SPLIT_VISIBILITY_TEST === '1') await checkConcurrentSplits(bots)
  if (bots.length > 1 && env.MC_VISIBILITY_TEST === '1') await checkWithinChunkVisibility(bots)

  if (STAY_SECONDS > 0) {
    await sleep(STAY_SECONDS * 1000)
    for (const bot of bots) {
      report(!bot.endReason, `${bot.username} still connected after ${STAY_SECONDS} s`,
        bot.endReason ? `${bot.endReason} ${bot.kickReason ?? ''}` : '')
    }
  }
  const remaining = bots.length > 1 ? await checkLeave(bots) : bots
  for (const bot of remaining) bot.quit()
}

try {
  await main()
} catch (e) {
  report(false, 'check crashed', e.stack)
}
console.log(`\n${passes} passed, ${failures} failed`)
await sleep(300)
process.exit(failures === 0 ? 0 : 1)
