// SPDX-License-Identifier: GPL-3.0-only
// Comni, the local full-duplex omni model, as a realtime session: screen frame and voice in, text and speech out.
// The protocol follows Comni 1.0.22 (apps/frontend/duplex/lib/duplex-session.js, apps/frontend/omni/omni-app.js and
// apps/server/{gateway,worker}.py). Nothing here is configurable from outside: one fixed local address, no key.
import { randomBytes } from 'node:crypto'

export const origin = 'ws://127.0.0.1:8006'
const RATE = 16_000                // Comni listens to Float32 mono at 16 kHz, one second per audio_chunk.
const SECOND = RATE * 4            // bytes of one second of Float32
const FLIGHT = 2                   // chunks sent and not yet answered. The worker keeps 2 queued and drops older ones beyond that.
const BACKLOG = 2                  // whole seconds waiting to be sent; the oldest is dropped first
const STALL = 15_000               // an unanswered chunk stops counting as in flight after this many ms
const KV_LIMIT = 8192              // the page stops a session at this context length (ctx_size of the server)

// Why this request must not open a session, or '' when it may. Comni takes what the user says and the screen, nothing else.
export function refuse({ model, baseUrl, rate, tools }) {
  if (model || baseUrl) return 'Comni 只连接本机服务，不接受自定义地址或模型'
  if (rate !== RATE) return `Comni 只接收 ${RATE} Hz 音频`
  if (tools?.length) return 'Comni 不支持工具调用'
  return ''
}

// Speech from Comni is base64 of little-endian Float32 mono samples at 24 kHz, as AudioPlayer.playChunk reads it.
// Returns it as whole samples within [-1, 1], or '' when nothing is left.
function speech(data) {
  if (typeof data !== 'string') return ''
  const bytes = Buffer.from(data, 'base64')
  const whole = bytes.length & ~3
  for (let at = 0; at < whole; at += 4) {
    const sample = bytes.readFloatLE(at)
    if (!(sample >= -1 && sample <= 1)) bytes.writeFloatLE(sample > 1 ? 1 : sample < -1 ? -1 : 0, at)
  }
  return whole ? bytes.subarray(0, whole).toString('base64') : ''
}

export function comni(ctx, setup) {
  const { say, finish } = ctx
  const url = `${origin}/ws/duplex/omni_${Date.now().toString(36)}${randomBytes(3).toString('hex')}`
  let queue = 0, failed = '', reply = '', image = ''
  const waiting = [], flying = []
  const second = Buffer.allocUnsafe(SECOND)
  let filled = 0

  const link = ctx.dial(url, {}, (from, m) => {
    if (from.live) return receive(m)
    switch (m.type) {
      case 'queued': case 'queue_update': queue = m.position; break
      case 'queue_done':
        ctx.send(from, { type: 'prepare', system_prompt: setup.instructions, config: { length_penalty: 1.1 }, max_slice_nums: 0 })
        break
      case 'prepared': from.ok(); break
      case 'error': from.fail(String(m.error ?? '')); break
    }
  }, (_, reason, code) => finish(reason || failed, code), ctx.queueTimeout)
  link.late = () => `等待本机 Comni 超时${queue ? `（排队第 ${queue} 位）` : ''}`

  // Sends whole seconds while a frame is known and the worker is not already behind.
  function pump() {
    const now = Date.now()
    while (flying.length && now - flying[0] > STALL) flying.shift()
    while (image && waiting.length && flying.length < FLIGHT) {
      ctx.send(link, { type: 'audio_chunk', audio_base64: waiting.shift(), frame_base64_list: [image] })
      flying.push(now)
    }
  }
  function receive(m) {
    switch (m.type) {
      case 'result':
        flying.shift()
        if (typeof m.text === 'string' && m.text) say({ kind: 'reply', text: reply += m.text })
        // Only is_listen ends a turn: every decoded second of speech also says end_of_turn.
        if (m.is_listen) { if (reply) { say({ kind: 'turn' }); reply = '' } }
        else play(m.audio_data)
        if (m.kv_cache_length >= KV_LIMIT) finish('上下文已满，请重新开始')
        else pump()
        break
      case 'audio_only': play(m.audio_data); break
      case 'error':
        failed = String(m.error ?? '')
        flying.shift()
        pump()
        break
    }
  }
  function play(data) {
    if (ctx.congested?.()) return
    const sound = speech(data)
    if (sound) say({ kind: 'playback', data: sound })
  }
  return {
    ready: link.ready,
    // data: base64 PCM16LE mono at 16 kHz. Cut into whole seconds as Float32.
    audio(data) {
      const bytes = Buffer.from(data, 'base64')
      for (let at = 0; at + 1 < bytes.length; at += 2) {
        second.writeFloatLE(bytes.readInt16LE(at) / 32768, filled)
        if ((filled += 4) < SECOND) continue
        filled = 0
        waiting.push(second.toString('base64'))
        if (waiting.length > BACKLOG) waiting.shift()
      }
      pump()
    },
    // data: base64 JPEG. The latest one goes along with every second of voice.
    frame(data) {
      if (typeof data !== 'string' || !data) return
      image = data
      pump()
    }
  }
}
