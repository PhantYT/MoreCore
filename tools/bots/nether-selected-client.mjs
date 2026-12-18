// Decode one bounded local MoreCore fixture with the same client-side packet
// and terrain libraries used by Mineflayer. No socket or game world is opened.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import mc from 'minecraft-protocol'
import makeChunk from 'prismarine-chunk'
import { Vec3 } from 'vec3'

const version = '1.21.11'
const maxPacket = 1024 * 1024
const height = 256
const area = 16 * 16
const stateBytes = height * area * 2
const parts = []
let size = 0
for await (const part of process.stdin) {
  size += part.length
  assert.ok(size <= 4 + maxPacket + stateBytes, 'fixture exceeds pipe limit')
  parts.push(part)
}
const source = Buffer.concat(parts)
const packetSize = source.readUInt32BE(0)
assert.ok(packetSize > 1 && packetSize <= maxPacket)
assert.equal(source.length, 4 + packetSize + stateBytes)
const packet = source.subarray(4, 4 + packetSize)
const expected = source.subarray(4 + packetSize)

const parser = mc.createDeserializer({ state: mc.states.PLAY, version })
const decoded = parser.parsePacketBuffer(packet)
assert.equal(decoded.metadata.size, packet.length)
assert.equal(decoded.data.name, 'map_chunk')
const p = decoded.data.params
assert.deepEqual([p.x, p.z], [-1, -16])
assert.equal(p.blockEntities.length, 0)
const Chunk = makeChunk(version)
const column = new Chunk({ minY: 0, worldHeight: height })
column.load(p.chunkData)

const cell = new Vec3(0, 0, 0)
let floor = false
let offset = 0
for (let y = 0; y < height; y++) {
  for (let z = 0; z < 16; z++) {
    for (let x = 0; x < 16; x++) {
      cell.set(x, y, z)
      assert.equal(column.getBlockStateId(cell), expected.readUInt16BE(offset),
        `wrong client block state at ${x},${y},${z}`)
      offset += 2
      if (!floor && y > 0 && y + 1 < 128 &&
          column.getBlock(cell).name === 'air' &&
          column.getBlock(cell.offset(0, 1, 0)).name === 'air' &&
          column.getBlock(cell.offset(0, -1, 0)).boundingBox === 'block') floor = true
    }
  }
}
assert.equal(offset, stateBytes)
assert.ok(floor, 'no collision floor with two empty blocks above')

const java = readFileSync(new URL('../datagen/worldgen-nether-selected-stages-1.21.11.txt', import.meta.url), 'utf8')
  .split('\n')
const lightRows = java.filter(row => row.startsWith('light '))
assert.equal(java[0], 'seed 0 -1 -16')
assert.equal(lightRows.length, 18)
assert.deepEqual([p.skyLightMask, p.emptySkyLightMask, p.skyLight], [[], [], []])
assert.equal(p.blockLightMask.length, 1)
assert.equal(p.emptyBlockLightMask.length, 1)
const [lit] = p.blockLightMask
const [dark] = p.emptyBlockLightMask
assert.equal(lit & dark, 0n)
assert.equal(lit | dark, (1n << 18n) - 1n)
let visited = 0
let lightArray = 0
for (const [layer, row] of lightRows.entries()) {
  const [, section, runs] = row.split(' ')
  assert.equal(Number(section), layer - 1)
  // Packet arrays are packed nibbles, not the big-endian longs used
  // for block palettes. Compare the bytes returned by minecraft-protocol
  // directly; prismarine-chunk's lighting adapter is not the oracle here.
  const present = Boolean(lit & (1n << BigInt(layer)))
  const data = present ? p.blockLight[lightArray++] : null
  assert.ok(!present || data?.length === 2048)
  let i = 0
  for (const run of runs.split(',')) {
    const [count, value] = run.split(':')
    for (let n = 0; n < Number(count); n++, i++) {
      cell.set(i % 16, (layer - 1) * 16 + Math.floor(i / area), Math.floor(i / 16) % 16)
      const actual = data ? (data[i >> 1] >> ((i & 1) * 4)) & 15 : 0
      assert.equal(actual, Number.parseInt(value, 16), `wrong wire block light at ${cell}`)
    }
  }
  assert.equal(i, 4096)
  visited += i
}
assert.equal(visited, 73728)
assert.equal(lightArray, p.blockLight.length)
console.log('PASS 1.21.11 generated Nether client: 65536 block states, 73728 native light cells, walkable fixture floor.')
