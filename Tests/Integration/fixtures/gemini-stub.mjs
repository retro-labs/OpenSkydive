// SPDX-License-Identifier: GPL-3.0-only
// A stand-in for Gemini Live, run as a process by the Rust bridge test. It prints its port, then
// one JSON line per thing it received. The first sound starts the selected offline scenario.
import { listen } from './ws-server.mjs'

const say = value => process.stdout.write(JSON.stringify(value) + '\n')
const bytes = data => Buffer.from(data, 'base64').length

async function serve(socket) {
  const review = process.argv.includes('--review')
  const structured = process.argv.includes('--controls')
  const background = process.argv.includes('--background')
  let job
  const ids = new Map()
  let heard = false, steps = 0
  const call = (id, name, args) => socket.sendBinary({ toolCall: { functionCalls: [{ id, name, args }] } })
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
      if (background) {
        call('bg', 'ask_agent', { text: 'background-roundtrip', background: true })
        continue
      }
      if (review) {
        call('read', 'observe', {})
        continue
      }
      socket.sendBinary({ serverContent: { inputTranscription: { text: '向下滚动' } } })
      socket.sendBinary({ toolCall: { functionCalls: [{ id: 'c1', name: 'scroll', args: { direction: 'down', amount: 'continuous' } }] } })
    } else if (m.toolResponse) {
      say({ got: 'result', response: m.toolResponse.functionResponses[0] })
      if (background) {
        const { id, response } = m.toolResponse.functionResponses[0]
        if (id === 'bg') {
          job = response.output
          call('read', 'observe', {})
        } else if (id === 'read') call('waiting', 'agent_status', { job, wait: true })
        continue
      }
      if (structured && steps < 3) {
        const { observation, controls } = m.toolResponse.functionResponses[0].response
        if (!controls.base) ids.clear()
        for (const id of controls.removed) ids.delete(id)
        for (const node of controls.upsert) ids.set(node.id, node.name)
        const label = ['华南区', '华北区', '华东区'][steps++]
        const control = [...ids].find(([, name]) => name === label)?.[0]
        call(`select${steps}`, 'propose', { observation, control, action: 'click', label })
        continue
      }
      if (review && steps < 3) {
        const { observation } = m.toolResponse.functionResponses[0].response
        const label = ['筛选', '华南区', '成交额降序'][steps++]
        const action = steps === 2 ? { action: 'type', text: '华南区' } : { action: 'click' }
        call(`step${steps}`, 'propose', { observation, x: steps * 200, y: 300, ...action, label })
        continue
      }
      socket.sendBinary({ serverContent: { outputTranscription: { text: '好的' }, turnComplete: true } })
    }
  }
}

const server = await listen()
say({ port: server.port })
for (;;) serve(await server.next())
