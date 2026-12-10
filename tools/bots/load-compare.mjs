// Run exactly the same spread and client load on both schedulers, sequentially.
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

const runner = fileURLToPath(new URL('./load.mjs', import.meta.url))
const order = process.env.MC_BENCH_COMPARE_ORDER ?? 'regions,single'
if (!['regions,single', 'single,regions'].includes(order)) {
  throw new Error('MC_BENCH_COMPARE_ORDER must be regions,single or single,regions')
}
const results = {}
for (const mode of order.split(',')) {
  console.log(`Starting ${mode} scheduler`)
  results[mode] = await new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [runner], {
      env: { ...process.env, MC_BENCH_TOPOLOGY: 'spread', MC_BENCH_THREAD_MODE: mode },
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
console.log(JSON.stringify({ comparison: results }))
