import { createHash } from 'node:crypto'
import { spawn } from 'node:child_process'
import { createReadStream } from 'node:fs'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { createInterface } from 'node:readline'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as sleep } from 'node:timers/promises'
import { makeDriverPool } from './worker-pool.mjs'
import { makePlan } from './worker-topology.mjs'
import { parseSelfTeleportTiming, summarizeSpreadWaves } from './load-report.mjs'

const binaryPath = process.env.MC_BENCH_BINARY
if (!binaryPath) throw new Error('MC_BENCH_BINARY is required')
const binary = resolve(binaryPath)
const players = Number(process.env.MC_BENCH_PLAYERS ?? 17)
const waveSize = Number(process.env.MC_BENCH_SPREAD_WAVE_SIZE ?? 5)
const mode = process.env.MC_BENCH_THREAD_MODE ?? 'regions'
const order = process.env.MC_BENCH_WORKER_ORDER ?? '1,2'
if (!['1,2','2,1'].includes(order) || !['regions','single'].includes(mode)) throw new Error('Invalid fixed workload mode')
const { cohort, waves } = makePlan(players, 1, waveSize)
const PREWARM_MS = 500
const expectedMoved = waves.reduce((total, w) => total + w.ids.length, 0)
const hashBinary = async () => {
  const sha=createHash('sha256')
  for await (const chunk of createReadStream(binary)) sha.update(chunk)
  return sha.digest('hex')
}
const sha256 = await hashBinary()
const requireSame = async () => { if (await hashBinary() !== sha256) throw new Error('Binary changed during worker trial') }
function operator ({ name }) {
  const buf=createHash('md5').update(`OfflinePlayer:${name}`).digest()
  buf[6]=(buf[6]&15)|48
  buf[8]=(buf[8]&63)|128
  const hex=buf.toString('hex')
  return { name, uuid:`${hex.slice(0,8)}-${hex.slice(8,12)}-${hex.slice(12,16)}-${hex.slice(16,20)}-${hex.slice(20)}`,level:2,bypassesPlayerLimit:false }
}
const wait = async (condition, deadline, gameActive) => {
  while (!condition()) {
    if (!gameActive() || performance.now() >= deadline) throw new Error('Local worker trial timed out or server exited')
    await sleep(20)
  }
}
async function trial (workers) {
  const dir=await mkdtemp(join(tmpdir(),'mc-driver-worker-'))
  let server, pool, status, diagnostic, port, done=false, failure
  const lines=[]
  try {
    await writeFile(join(dir,'eula.txt'),'eula=true\n')
    await writeFile(join(dir,'server.properties'),`online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nmax-players=${players+1}\nview-distance=2\nsimulation-distance=2\nlevel-type=minecraft:flat\nplayer-idle-timeout=0\n`)
    await writeFile(join(dir,'morecore.toml'),`[threading]\nmode = "${mode}"\ntick-threads = 4\n`)
    await writeFile(join(dir,'ops.json'), JSON.stringify(cohort.map(operator)))
    server=spawn(binary,[],{cwd:dir,stdio:['pipe','pipe','pipe'],
      env:{...process.env,RUST_LOG:'info',NO_COLOR:'1',MORECORE_TIMING_SELF_TP:'1',MORECORE_TIMING_SLOW_TICKS:'0'}})
    server.on('error', e=>{failure=e; done=true})
    server.on('exit',()=>{done=true})
    for (const stream of [server.stdout,server.stderr]) createInterface({input:stream}).on('line',line=>{
      lines.push(line)
      if (lines.length > 10) lines.shift()
      const m=line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && m) port=Number(m[1])
      const stats=line.match(/TPS: ([\d.]+), MSPT: ([\d.]+) ms average, ([\d.]+) ms max.*players: (\d+), chunks: (\d+).*regions: (\d+).*tick workers: (\d+)/)
      if (stats) status={tps:+stats[1],players:+stats[4],chunks:+stats[5],regions:+stats[6],workers:+stats[7]}
      const parsed=parseSelfTeleportTiming(line)
      if (parsed) {
        if (diagnostic) failure=new Error('Duplicate server diagnostic')
        diagnostic=parsed
      }
    })
    await wait(()=>port,performance.now()+10_000,()=>!done)
    pool=await makeDriverPool({players,workers,waveSize,port})
    for (const { id } of cohort) {
      pool.open(id)
      if (id%15===14) await sleep(80)
    }
    await pool.waitJoined(performance.now()+75_000)
    await sleep(PREWARM_MS)
    pool.check()
    const clocks=pool.clocks
    const begin=performance.now()
    const { records, dispatchWindows }=await pool.transfer(begin+180_000)
    const waveSummary=summarizeSpreadWaves(records,begin)
    const dispatchSpansMs=dispatchWindows.map(w=>Math.round(w.sendSpanMs*100)/100)
    await sleep(5000)
    pool.check()
    server.stdin.write('tps\n')
    await wait(()=>status?.players===players,performance.now()+10_000,()=>!done)
    if (status.regions !== (mode==='regions'?Math.min(players,8):1) ||
        status.workers !== (mode==='regions'?4:1)) throw new Error('Server scheduler snapshot does not match the workload')
    await pool.stop()
    pool=undefined
    server.stdin.end('stop\n')
    await wait(()=>done,performance.now()+10_000,()=>true)
    if (failure) throw failure
    if (!diagnostic || diagnostic.reserved!==expectedMoved || diagnostic.sampled!==expectedMoved) throw new Error('Incomplete server timing sample')
    return { driverWorkers:workers,clocks,serverStatus:status,waveSummary,dispatchSpansMs,dispatchWindows,serverTiming:diagnostic }
  } catch (e) {
    console.error(lines.slice(-2).join('\n'))
    throw e
  } finally {
    if (pool) await pool.stop()
    if (server && !done) {
      if (!server.stdin.writableEnded) server.stdin.end('stop\n')
      for (let i=0;i<30 && !done;i++) await sleep(100)
      if (!done) server.kill()
    }
    await rm(dir,{recursive:true,force:true})
  }
}
const attempts=[]
for (const workers of order.split(',').map(Number)) {
  await requireSame()
  console.log(`Starting isolated worker trial with ${workers} Node driver worker(s)`)
  const result=await trial(workers)
  console.log(JSON.stringify(result))
  attempts.push(result)
}
await requireSame()
const dispatchMatchedWithin10Ms=attempts.every(a=>a.dispatchWindows.every(w=>w.valid))
console.log(JSON.stringify({
  binarySha256:sha256, mode, players, moved:expectedMoved, waveSizes:waves.map(w=>w.ids.length), order,
  groupCounts:Array.from({length:Math.min(players,8)},(_,g)=>cohort.filter(c=>c.destinationGroup===g).length),
  versions:Object.fromEntries([...new Set(cohort.map(c=>c.version))].map(v=>[v,cohort.filter(c=>c.version===v).length])),
  prewarmMs:PREWARM_MS,
  dispatchMatchedWithin10Ms,
  attempts
}))
if (process.env.MC_BENCH_REQUIRE_MATCH === '1' && !dispatchMatchedWithin10Ms) {
  console.error('Rejected controlled comparison: at least one wave missed its actual-send timing window.')
  process.exitCode = 2
}
