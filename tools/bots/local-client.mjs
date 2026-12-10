// Test clients deliberately connect only to a local fixture.
import mc from 'minecraft-protocol'
import { connect } from 'node:net'

export const versions = ['1.16.5', '1.21.4', '1.21.11']

export function openClient (port, version, username, source = '127.0.0.1') {
  if (!['127.0.0.1', '127.0.0.2'].includes(source)) throw new Error('test source must be loopback')
  const client = mc.createClient({
    host: '127.0.0.1',
    port,
    username,
    version,
    auth: 'offline',
    clientSettings: { viewDistance: 2 },
    connect: c => c.setSocket(connect({ host: '127.0.0.1', port, localAddress: source }))
  })
  const state = { client, username, version, joined: false, chunks: 0, x: undefined, ended: false, error: undefined }
  client.once('login', () => {
    state.joined = true
    if (version === '1.16.5') {
      client.write('settings', { locale: 'en_us', viewDistance: 2, chatFlags: 0, chatColors: true, skinParts: 127, mainHand: 1 })
    }
  })
  let loaded = false
  client.on('position', p => {
    state.x = p.x
    state.z = p.z
    state.centerChunkReady = false
    client.write('teleport_confirm', { teleportId: p.teleportId })
  })
  client.on('map_chunk', ({ x, z }) => {
    state.chunks++
    if (x === Math.floor(state.x / 16) && z === Math.floor(state.z / 16)) state.centerChunkReady = true
    if (!loaded && version !== '1.16.5') {
      loaded = true
      client.write('player_loaded', {})
    }
  })
  client.on('chunk_batch_finished', () => client.write('chunk_batch_received', { chunksPerTick: 8 }))
  client.on('error', e => { state.error = e.message })
  client.on('kick_disconnect', p => { state.error = JSON.stringify(p.reason) })
  client.on('disconnect', p => { state.error = JSON.stringify(p.reason) })
  client.on('end', reason => { state.ended = true; state.error ??= reason })
  return state
}
