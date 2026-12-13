// Run exactly the same spread and client load on both schedulers, sequentially.
import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { resolve } from 'node:path'
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { comparisonOrders, summarizePair, summarizeRepeatedPairs } from './load-report.mjs'

const runner = fileURLToPath(new URL('./load.mjs', import.meta.url))
const orders = comparisonOrders(process.env.MC_BENCH_COMPARE_ORDER ?? 'regions,single',
  process.env.MC_BENCH_COMPARE_PAIRS)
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
async function takePair (order) {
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
  return { order, ...results }
}
const pairs = []
for (const order of orders) pairs.push(await takePair(order))
await requireSameBinary()
if (pairs.length === 1) {
  const { regions, single } = pairs[0]
  console.log(JSON.stringify({ comparison: { regions, single }, binarySha256, ...summarizePair(regions, single) }))
} else {
  console.log(JSON.stringify({ comparisons: pairs, binarySha256, ...summarizeRepeatedPairs(pairs) }))
}
