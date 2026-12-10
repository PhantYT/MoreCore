// Run exactly the same spread and client load on both schedulers, sequentially.
import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { resolve } from 'node:path'
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { summarizePair } from './load-report.mjs'

const runner = fileURLToPath(new URL('./load.mjs', import.meta.url))
const order = process.env.MC_BENCH_COMPARE_ORDER ?? 'regions,single'
if (!['regions,single', 'single,regions'].includes(order)) {
  throw new Error('MC_BENCH_COMPARE_ORDER must be regions,single or single,regions')
}
const binary = process.env.MC_BENCH_BINARY ? resolve(process.env.MC_BENCH_BINARY)
  : fileURLToPath(new URL('../../target/release/morecore', import.meta.url))
const digest = async () => {
  const sha = createHash('sha256')
  for await (const chunk of createReadStream(binary)) sha.update(chunk)
  return sha.digest('hex')
}
const binarySha256 = await digest()
const requireSameBinary = async () => {
  if (await digest() !== binarySha256) throw new Error('Benchmark binary changed between samples')
}
const results = {}
for (const mode of order.split(',')) {
  await requireSameBinary()
  console.log(`Starting ${mode} scheduler`)
  results[mode] = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [runner], {
      env: { ...process.env, MC_BENCH_BINARY: binary, MC_BENCH_TOPOLOGY: 'spread', MC_BENCH_THREAD_MODE: mode },
      stdio: ['ignore', 'pipe', 'inherit']
    })
    let result
    createInterface({ input: child.stdout }).on('line', line => {
      console.log(line)
      if (!line.startsWith('{"result":')) return
      result = JSON.parse(line)
    })
    child.once('error', reject)
    child.once('close', (code, signal) => {
      if (code === 0 && result?.mode === mode) resolve(result)
      else reject(new Error(`Benchmark failed in ${mode} mode (${signal ?? code})`))
    })
  })
}
await requireSameBinary()
console.log(JSON.stringify({ comparison: results, binarySha256, ...summarizePair(results.regions, results.single) }))
