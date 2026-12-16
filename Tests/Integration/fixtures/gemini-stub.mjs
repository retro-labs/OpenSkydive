// SPDX-License-Identifier: GPL-3.0-only
// A stand-in for Gemini Live, run as a process by the Rust bridge test. It prints its port, then
// one JSON line per thing it received. The first sound is answered as a spoken "scroll down".
import { listen } from './ws-server.mjs'

const say = value => process.stdout.write(JSON.stringify(value) + '\n')
const bytes = data => Buffer.from(data, 'base64').length

async function serve(socket) {
  let heard = false
  say({ got: 'socket', key: socket.headers['x-goog-api-key'] })
  socket.on('close', () => say({ got: 'close' }))
  for (;;) {
    const m = await socket.json()
    if (m.setup) {
      say({ got: 'setup', model: m.setup.model, tools: m.setup.tools?.[0].functionDeclarations.map(tool => tool.name) ?? [] })
      socket.sendBinary({ setupComplete: {} })
    } else if (m.realtimeInput?.video) say({ got: 'frame', bytes: bytes(m.realtimeInput.video.data) })
    else if (m.realtimeInput?.audio && !heard) {
      heard = true
      say({ got: 'audio', mime: m.realtimeInput.audio.mimeType, bytes: bytes(m.realtimeInput.audio.data) })
      socket.sendBinary({ serverContent: { inputTranscription: { text: '向下滚动' } } })
      socket.sendBinary({ toolCall: { functionCalls: [{ id: 'c1', name: 'scroll', args: { direction: 'down', amount: 'continuous' } }] } })
    } else if (m.toolResponse) {
      say({ got: 'result', response: m.toolResponse.functionResponses[0] })
      socket.sendBinary({ serverContent: { outputTranscription: { text: '好的' }, turnComplete: true } })
    }
  }
}

const server = await listen()
say({ port: server.port })
for (;;) serve(await server.next())
