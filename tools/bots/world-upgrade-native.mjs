// Shared native acceptance fixture for verified vanilla 1.16.5/1.21.4 terrain upgrades.
import assert from 'node:assert/strict'
import { spawn, execFile } from 'node:child_process'
import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { access, cp, mkdir, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { promisify } from 'node:util'
import { gunzipSync } from 'node:zlib'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import nbt from 'prismarine-nbt'
import { Vec3 } from 'vec3'

const cases = {
  '1.16.5': { jarEnv: 'MC_JAVA_1165_JAR', sha1: '1b557e7b033b583cd9f66746b7a9ab1ec1673ced', dataVersion: 2586, markerY: 4, flatPreset: 'flat' },
  '1.21.4': { jarEnv: 'MC_JAVA_1214_JAR', sha1: '4707d00eb834b446575d89a61a11b5d548d8c001', dataVersion: 4189, markerY: -60, flatPreset: 'minecraft\\:flat' }
}

export async function testNativeUpgrade (legacy, terrain = 'flat') {
  const fixture = cases[legacy]
  assert.ok(fixture, 'Unsupported legacy vanilla fixture version')
  const nether = terrain === 'nether'
  const reopen = process.env.MC_TEST_VANILLA_REOPEN === '1'
  assert.ok(!reopen || !nether, 'Vanilla reopening fixture is scoped to the imported flat Overworld')
  assert.ok(terrain === 'flat' || (nether && legacy === '1.16.5'), 'Unsupported legacy terrain fixture')
  const legacyJar = process.env[fixture.jarEnv]
  if (process.env.MC_ACCEPT_EULA !== '1' || !legacyJar || !process.env.MC_JAVA_12111_JAR) {
    throw Error(`Provide verified local Mojang JARs in ${fixture.jarEnv} and MC_JAVA_12111_JAR, and MC_ACCEPT_EULA=1 only if you accept the Minecraft EULA.`)
  }
  const oldJar = resolve(legacyJar)
  const newJar = resolve(process.env.MC_JAVA_12111_JAR)
  const java = process.env.MC_JAVA_BIN ?? 'java'
  const binary = resolve(process.env.MC_UPGRADE_BINARY ?? '../../target/debug/morecore')
  await access(binary)
  // Exact official server-bundler hashes from the matching Mojang version manifests.
  for (const [file, digest] of [
    [oldJar, fixture.sha1],
    [newJar, '64bb6d763bed0a9f1d632ec347938594144943ed']
  ]) {
    const sha = createHash('sha1')
    for await (const chunk of createReadStream(file)) sha.update(chunk)
    assert.equal(sha.digest('hex'), digest, `Unexpected Mojang JAR hash: ${file}`)
  }
  const dir = await mkdtemp(join(tmpdir(), `mc-local-upgrade-${legacy.replaceAll('.', '')}-${terrain}-`))
  const old = join(dir, 'original')
  const stage = join(dir, 'staging')
  const imported = join(dir, 'imported')
  const marker = nether ? new Vec3(164, 82, 164) : new Vec3(160, fixture.markerY, 160)
  const edited = marker.offset(1, 0, 0)
  const floor = new Vec3(162, 81, 162)
  const witness = 'UpgradeWitness'
  const witnessId = createHash('md5').update(`OfflinePlayer:${witness}`).digest()
  witnessId[6] = (witnessId[6] & 15) | 48
  witnessId[8] = (witnessId[8] & 63) | 128
  const witnessUuid = witnessId.toString('hex').replace(/^(........)(....)(....)(....)/, '$1-$2-$3-$4-')
  const run = promisify(execFile)
  let originalFlatSeed

  const properties = 'online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nlevel-name=world\n'
    + 'view-distance=2\nsimulation-distance=3\nspawn-protection=0\n'
    + 'enable-query=false\nenable-rcon=false\nenable-command-block=false\n'
    + 'gamemode=creative\nlevel-seed=1\ngenerate-structures=false\n'

  async function configure (cwd, preset = 'minecraft\\:flat') {
    await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
    await writeFile(join(cwd, 'server.properties'), properties + `level-type=${preset}\n`)
  }

  async function manifest (cwd, relative = '') {
    const files = {}
    for (const entry of (await readdir(join(cwd, relative), { withFileTypes: true })).sort((a, b) => a.name.localeCompare(b.name))) {
      const key = join(relative, entry.name)
      if (entry.isDirectory()) Object.assign(files, await manifest(cwd, key))
      else if (entry.isFile()) files[key] = createHash('sha256').update(await readFile(join(cwd, key))).digest('hex')
      else throw Error(`Fixture unexpectedly contains nonregular file: ${key}`)
    }
    return files
  }

  function launch (exe, args, cwd) {
    const child = spawn(exe, args, { cwd, env: { ...process.env, NO_COLOR: '1' }, stdio: ['pipe', 'pipe', 'pipe'] })
    const log = []
    let failure
    const exit = new Promise((resolve) => {
      child.once('error', error => { failure = error; resolve({ code: null, signal: null }) })
      child.once('close', (code, signal) => resolve({ code, signal }))
    })
    for (const output of [child.stdout, child.stderr]) {
      createInterface({ input: output }).on('line', line => log.push(line))
    }
    child.stdin.on('error', error => { failure = error })
    const alive = () => !failure && child.exitCode === null && child.signalCode === null
    return {
      log,
      alive,
      error: () => `${failure ?? ''}\n${log.slice(-30).join('\n')}`,
      async command (line) {
        assert.ok(alive(), log.slice(-30).join('\n'))
        child.stdin.write(`${line}\n`)
      },
      async stop () {
        child.stdin.end('stop\n')
        const timer = setTimeout(() => child.kill('SIGKILL'), 20_000)
        try { assert.deepEqual(await exit, { code: 0, signal: null }) } finally { clearTimeout(timer) }
      },
      async close () {
        if (child.pid && child.exitCode === null && child.signalCode === null) child.kill('SIGKILL')
        await exit
      }
    }
  }

  async function until (server, ready, message, ms = 30_000) {
    const deadline = performance.now() + ms
    while (!(await ready())) {
      if (!server.alive() || performance.now() >= deadline) throw Error(`${message}${server.error()}`)
      await sleep(50)
    }
  }

  async function waitForMarker (server, seed) {
    const prefix = nether ? 'execute in minecraft:the_nether run ' : ''
    if (seed) await server.command(prefix + `forceload add ${marker.x} ${marker.z}`)
    await until(server, async () => {
      if (server.log.some(line => line.includes('Test passed'))) return true
      if (seed) {
        if (nether) {
          // A dry enclosed room inside one old Nether chunk; preserves the surrounding noise terrain.
          await server.command(prefix + 'fill 160 81 160 165 85 165 minecraft:obsidian')
          await server.command(prefix + 'fill 161 82 161 164 84 164 minecraft:air')
        }
        await server.command(prefix + `setblock ${marker.x} ${marker.y} ${marker.z} minecraft:diamond_block`)
      }
      await server.command(prefix + `execute if block ${marker.x} ${marker.y} ${marker.z} minecraft:diamond_block`)
      await sleep(250)
      return false
    }, 'Official Java server did not see the remote marker.')
  }

  async function checkVanillaReopen (server) {
    assert.ok(originalFlatSeed, 'Expected source vanilla seed')
    await server.command('seed')
    await until(server, () => server.log.some(line => line.includes(`Seed: [${originalFlatSeed}]`)),
      'Official Java did not restore the source seed from the re-opened MoreCore copy.')
    await server.command(`forceload add ${marker.x} ${marker.z}`)
    await until(server, async () => {
      if (server.log.some(line => line.includes('MoreCore fixture: both markers match'))) return true
      await server.command(`execute if block ${marker.x} ${marker.y} ${marker.z} minecraft:diamond_block if block ${edited.x} ${edited.y} ${edited.z} minecraft:emerald_block run say MoreCore fixture: both markers match`)
      await sleep(250)
      return false
    }, 'Official Java could not see both unchanged imported diamond and MoreCore emerald on the offline copy.')
  }

  async function official (cwd, jar, version, phase) {
    const upgrading = phase === 'upgrade'
    const jre = phase === 'seed' ? (process.env.MC_JAVA_LEGACY_BIN ?? java) : java
    const server = launch(jre, ['-Xms256M', '-Xmx1G', '-XX:ActiveProcessorCount=4', '-jar', jar, '--nogui', ...(upgrading ? ['--forceUpgrade'] : [])], cwd)
    try {
      await until(server, () => server.log.some(line => line.includes('Done (')), `Java ${version} did not boot.`, 150_000)
      assert.ok(server.log.some(line => line.includes(`Starting minecraft server version ${version}`)), server.error())
      const forced = server.log.some(line => line.includes('Forcing world upgrade!'))
      assert.equal(forced, upgrading, server.error())
      if (phase === 'reopen') await checkVanillaReopen(server)
      else await waitForMarker(server, phase === 'seed')
      await server.stop()
    } finally { await server.close() }
  }

  async function core (cwd, firstBoot) {
    const server = launch(binary, [], cwd)
    let bot
    let clientError
    try {
      const port = () => Number(server.log.find(line => line.includes('Starting Minecraft server on 127.0.0.1:'))?.match(/:(\d+)$/)?.[1])
      await until(server, () => port() && server.log.some(line => line.includes('Done (')), 'Imported MoreCore did not boot.')
      if (originalFlatSeed) {
        await server.command('seed')
        await until(server, () => server.log.some(line => line.includes(`commands.seed.success ${originalFlatSeed}`)),
          'MoreCore did not report the original vanilla world seed.')
      }
      bot = mineflayer.createBot({
        host: '127.0.0.1', port: port(), username: witness,
        version: '1.21.11', auth: 'offline', physicsEnabled: false, hideErrors: true
      })
      bot.on('error', error => { clientError = error })
      await until(server, () => bot.entity || clientError, 'MoreCore client did not spawn.')
      assert.ifError(clientError)
      if (nether) {
        assert.match(bot.game.dimension, /the_nether/)
        assert.ok(bot.entity.position.distanceTo(floor) < 4, 'Client did not enter at the supplied Nether spawn')
        await until(server, () => bot.blockAt(marker) && bot.blockAt(floor), 'Nether spawn chunk did not arrive.')
        assert.equal(bot.blockAt(floor).name, 'obsidian')
      } else {
        if (firstBoot) assert.ok(bot.entity.position.distanceTo(marker) > 80, 'Marker is not remote from initial spawn')
        bot.chat(`/tp ${marker.x - 0.5} ${marker.y} ${marker.z - 0.5}`)
        await until(server, () => bot.entity.position.distanceTo(marker) < 3 && bot.blockAt(marker), 'Teleport or remote chunk did not arrive.')
      }
      assert.equal(bot.blockAt(marker).name, 'diamond_block')
      if (reopen) {
        const support = edited.offset(0, -1, 0)
        await until(server, () => bot.blockAt(edited) && bot.blockAt(support), 'Adjacent edit chunk did not arrive.')
        if (firstBoot) {
          assert.equal(bot.game.gameMode, 'creative')
          assert.equal(bot.blockAt(edited).name, 'air')
          assert.equal(bot.blockAt(support).name, 'grass_block')
          const Item = prismarineItem(bot.registry)
          await bot.creative.setInventorySlot(36, new Item(bot.registry.itemsByName.emerald_block.id, 1))
          bot.setQuickBarSlot(0)
          await sleep(100)
          await bot.placeBlock(bot.blockAt(support), new Vec3(0, 1, 0))
          await until(server, () => bot.blockAt(edited)?.name === 'emerald_block',
            'MoreCore did not accept the authorized fixture block placement.')
        } else {
          assert.equal(bot.blockAt(edited).name, 'emerald_block', 'MoreCore did not persist the emerald after restart')
        }
      }
      await server.stop()
    } finally {
      if (bot && !bot._client.ended) bot.quit()
      await server.close()
    }
  }

  try {
    await mkdir(old)
    await configure(old, nether ? 'default' : fixture.flatPreset)
    await official(old, oldJar, legacy, 'seed')
    const source = join(old, 'world')
    const original = await manifest(source)
    assert.ok(original['session.lock'])
    const inspect = async (world, expected) => {
      const { stdout } = await run(binary, ['world-inspect', '--deep', world], { timeout: 45_000 })
      assert.match(stdout, new RegExp(`DataVersion: ${expected}`))
      const dimension = nether ? 'minecraft:the_nether' : 'minecraft:overworld'
      const chunks = stdout.match(new RegExp(`${dimension}.*DataVersions \\{(\\d+): (\\d+)\\}`))
      assert.ok(chunks && Number(chunks[1]) === expected && Number(chunks[2]) > 0, stdout)
      const placeholders = [...stdout.matchAll(/zero-byte placeholders: (\d+)/g)]
        .reduce((sum, match) => sum + Number(match[1]), 0)
      return { chunks: Number(chunks[2]), placeholders }
    }
    const oldCount = await inspect(source, fixture.dataVersion)
    const rejectDirect = async (world, suffix, options, reason) => {
      const destination = join(dir, `refused-${suffix}`)
      await assert.rejects(run(binary, ['world-import', ...options, world, destination], { timeout: 45_000 }), {
        code: 1,
        stderr: reason
      })
      await assert.rejects(access(destination), { code: 'ENOENT' })
    }
    const versionRefusal = /only a vanilla Java 1\.21\.11 source is supported/
    const netherImport = ['--pregen-only', '--dimension', 'nether', '--spawn', String(floor.x), String(floor.y + 1), String(floor.z)]
    await rejectDirect(source, 'legacy-flat', [], versionRefusal)
    await rejectDirect(source, 'legacy-pregen', ['--pregen-only'], versionRefusal)
    await rejectDirect(source, 'legacy-nether', netherImport, versionRefusal)
    assert.deepEqual(await manifest(source), original)
    await run(binary, ['world-upgrade-prepare', source, stage], { timeout: 45_000 })
    const stagedWorld = join(stage, 'world')
    const { 'session.lock': _lock, ...data } = original
    assert.deepEqual(await manifest(stagedWorld), data)
    for (const file of ['eula.txt', 'server.jar', 'server.properties']) {
      await assert.rejects(access(join(stage, file)), { code: 'ENOENT' })
    }
    await configure(stage, nether ? 'minecraft\\:normal' : undefined)
    await official(stage, newJar, '1.21.11', 'upgrade')
    const canonicalCount = await inspect(stagedWorld, 4671)
    if (!nether) {
      const data = nbt.parseUncompressed(gunzipSync(await readFile(join(stagedWorld, 'level.dat')))).value.Data.value
      const tag = data.WorldGenSettings.value.seed
      assert.equal(tag.type, 'long')
      originalFlatSeed = String(tag.value)
      assert.equal(originalFlatSeed, '1', 'Official upgrade did not retain the nonzero fixture seed')
    }
    const upgraded = await manifest(stagedWorld)
    if (nether) {
      // The settings check should still stop a noise world on the separate flat route.
      await rejectDirect(stagedWorld, 'upgraded-noise-flat', [], /only a vanilla flat Overworld is supported/)
    } else {
      await rejectDirect(stagedWorld, 'upgraded-flat-nether', netherImport,
        /only the three canonical vanilla dimensions and supported vanilla noise\/biome presets are accepted/)
    }
    assert.deepEqual(await manifest(stagedWorld), upgraded)
    const outcome = await run(binary, ['world-import', ...(nether ? netherImport : []), stagedWorld, imported], { timeout: 45_000 })
    const importedRecords = outcome.stdout.match(/Imported (\d+) (?:Overworld|minecraft:the_nether) terrain chunks.*omitted (\d+) known incomplete protochunks; normalized (\d+) legacy flat records/)
    assert.ok(importedRecords && Number(importedRecords[1]) > 0, outcome.stdout)
    const normalized = Number(importedRecords[3])
    if (legacy === '1.16.5' && !nether) {
      assert.ok(normalized > 0, 'Legacy fixture did not exercise post-upgrade section-origin normalization')
    }
    await configure(imported)
    await writeFile(join(imported, 'ops.json'), JSON.stringify([{ name: witness, uuid: witnessUuid, level: 3 }]))
    await core(imported, true)
    await core(imported, false)
    if (reopen) {
      // Only a private copy goes to the official server; preserve all bytes including metadata.
      const managed = join(imported, 'morecore-world')
      const managedBefore = await manifest(managed)
      const canonicalManaged = await inspect(managed, 4671)
      const vanillaReplay = join(dir, 'reopened-in-vanilla')
      await mkdir(vanillaReplay)
      await configure(vanillaReplay)
      const replay = join(vanillaReplay, 'world')
      await cp(managed, replay, { recursive: true, force: false, errorOnExist: true })
      assert.deepEqual(await manifest(replay), managedBefore)
      await official(vanillaReplay, newJar, '1.21.11', 'reopen')
      assert.deepEqual(await manifest(managed), managedBefore)
      console.log(`Java 1.21.11 reopened a byte-for-byte copy of the stopped MoreCore world without --forceUpgrade (${canonicalManaged.chunks} canonical Overworld records inspected); old diamond, gameplay-placed emerald and original seed matched. Managed output unchanged.`)
    }
    assert.deepEqual(await manifest(source), original)
    assert.deepEqual(await manifest(stagedWorld), upgraded)
    console.log(`Java ${legacy} → 1.21.11 → MoreCore: ${oldCount.chunks} legacy / ${canonicalCount.chunks} canonical ${nether ? 'Nether' : 'Overworld'} records inspected, ${importedRecords[1]} imported, ${importedRecords[2]} protochunks omitted, ${normalized} section origins normalized; zero-byte placeholders (all inspected dimensions) ${oldCount.placeholders}/${canonicalCount.placeholders}; diamond survived import and clean restart, unsuitable routes refused before destination; SHA-256 manifests unchanged.`)
  } finally {
    if (process.env.MC_KEEP_UPGRADE_FIXTURE === '1') console.log(`Fixture saved: ${dir}`)
    else await rm(dir, { recursive: true, force: true })
  }
}
