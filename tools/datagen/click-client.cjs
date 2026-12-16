'use strict'
const path = require('node:path')
const readline = require('node:readline')
const [modules, port] = process.argv.slice(2)
const mineflayer = require(path.join(path.resolve(modules), 'mineflayer'))
const { Vec3 } = require(path.join(path.resolve(modules), 'vec3'))
const assert = require('node:assert/strict')
const bot = mineflayer.createBot({
  host: '127.0.0.1', port: Number(port), username: 'NativeDetector',
  auth: 'offline', version: '1.21.11', viewDistance: 'tiny',
})
bot.on('error', (err) => { console.error(err); process.exit(1) })
bot.on('kicked', (reason) => { console.error(reason); process.exit(1) })
bot.once('spawn', () => console.log('fixture-client-ready'))
const delay = ms => new Promise(resolve => setTimeout(resolve, ms))
async function until(get, what) {
  for (let i = 0; i < 80; i++) {
    const found = get()
    if (found) return found
    await delay(50)
  }
  throw new Error('client did not see ' + what)
}
const commands = readline.createInterface({input: process.stdin})
async function run() {
  for await (const line of commands) {
    if (line === 'stop') { bot.quit(); return }
    const [action, item, inversion, power] = line.split(' ')
    const expected = inversion === 'true'
    const pos = new Vec3(3, 100, 3)
    const block = await until(() => {
      if (!bot.entity || bot.entity.position.distanceTo(pos) > 4) return
      const seen = bot.blockAt(pos)
      if (seen?.name !== 'daylight_detector') return
      const props = seen.getProperties()
      if (props.inverted !== expected || Number(props.power) !== Number(power)) return
      if ((bot.heldItem?.name ?? 'empty') !== item) return
      return seen
    }, line)
    if (action === 'click') await bot.activateBlock(block, new Vec3(0, 1, 0), new Vec3(0.5, 0.375, 0.5))
    else assert.equal(action, 'observe')
    console.log('fixture-client-' + action + '-' + item + '-' + inversion + '-' + power)
  }
}
run().catch(err => { console.error(err); process.exit(1) })
