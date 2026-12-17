// SPDX-License-Identifier: GPL-3.0-only
// Realtime model session over WebSocket: Gemini Live, OpenAI Realtime and the local Comni behind one small interface.
import { comni, refuse } from './comni.mjs'

const services = {
  gemini: { title: 'Gemini Live', hint: '请检查网络、密钥和模型', start: gemini },
  openai: { title: 'OpenAI Realtime', hint: '请检查网络、密钥和模型', start: openai },
  comni: { title: 'Comni', hint: '请确认本机 Comni 服务已启动', start: comni }
}
const decoder = new TextDecoder()
const OPEN = 1
const plain = value => value !== null && typeof value === 'object' && !Array.isArray(value)
const websocketUrl = url => url.replace(/^http/, 'ws')

// Opens a socket and settles `link.ready` once the provider handler calls link.ok(); link.fail(reason) or the
// time limit (default: the shared one) rejects it. `link.late()` may name the reason of a timeout.
// After that, closes of this link go to onEnd.
function dial(ctx, url, headers, onMessage, onEnd, limit = ctx.timeout) {
  const ws = new ctx.WS(url, { headers })
  ws.binaryType = 'arraybuffer'
  const link = { ws, live: false, reason: '', congested: () => ctx.finish('实时连接积压过多') }
  let settled = false, timer
  const settle = (ok, reason) => {
    if (settled) return
    settled = true; clearTimeout(timer)
    if (ok) { link.live = true; link.resolve(link) } else { ws.close(); link.reject(ctx.failure(reason)) }
  }
  link.ready = new Promise((resolve, reject) => { link.resolve = resolve; link.reject = reject })
  link.ready.catch(() => {})
  link.ok = () => settle(true)
  link.fail = reason => settle(false, reason)
  timer = setTimeout(() => link.fail(link.late?.() ?? '连接超时'), limit)
  ctx.links.add(link)
  ws.addEventListener('message', ({ data }) => {
    if (ctx.closed) return
    let message
    try { message = JSON.parse(typeof data === 'string' ? data : decoder.decode(data)) } catch { return }
    onMessage(link, message)
  })
  ws.addEventListener('error', event => { link.reason ||= event.message || '' })
  ws.addEventListener('close', event => {
    ctx.links.delete(link)
    const reason = event.reason || link.reason
    if (!link.live) link.fail(reason)
    else if (!ctx.closed) onEnd(link, reason, event.code)
  })
  return link
}
const sendJson = (link, value) => {
  if (link?.ws.readyState !== OPEN) return
  if (link.ws.bufferedAmount > 4 * 1024 * 1024) return link.congested()
  link.ws.send(JSON.stringify(value))
}
const tools = setup => setup.tools ?? []
const outcome = ({ output, error, status, observation, controls }) => ({
  ...(error === undefined ? { output } : { error }),
  ...(status && { status }), ...(observation && { observation }), ...(observation && controls && { controls })
})

function gemini(ctx, setup) {
  const { say, finish } = ctx
  let url = setup.baseUrl ? new URL(setup.baseUrl) : new URL('https://generativelanguage.googleapis.com')
  url = /BidiGenerateContent/.test(url.pathname) ? url.href
    : url.origin + '/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent'
  url = websocketUrl(url)
  const model = setup.model || 'gemini-4-live'
  // A tool without arguments has no `parameters` key at all: Gemini rejects an object schema with empty properties.
  const declarations = tools(setup).map(({ name, description, parameters }) => parameters ? { name, description, parameters } : { name, description })
  const hello = resume => JSON.stringify({ setup: {
    model: model.startsWith('models/') ? model : 'models/' + model,
    generationConfig: { responseModalities: ['AUDIO'] },
    systemInstruction: { parts: [{ text: setup.instructions }] },
    ...declarations.length && { tools: [{ functionDeclarations: declarations }] },
    inputAudioTranscription: {},
    outputAudioTranscription: {},
    realtimeInputConfig: { activityHandling: 'START_OF_ACTIVITY_INTERRUPTS', automaticActivityDetection: { silenceDurationMs: 300 } },
    contextWindowCompression: { slidingWindow: {} },
    sessionResumption: resume ? { handle: resume } : {}
  } })
  let handle = '', current, switching = false, heard = '', reply = '', barren = 0
  const held = []
  function hold(message) {
    if (held.length >= 32) return finish('续接期间等待的消息过多')
    held.push(message)
  }
  // Resumed sockets in a row that brought no content stop a session the service keeps closing at once.
  const resumable = () => handle && barren < 3

  function dialGemini(resume) {
    const link = dial(ctx, url, { 'x-goog-api-key': ctx.key }, (from, message) => {
      if (!from.live) { if (message.setupComplete) from.ok() }
      else if (from === current) receive(message)
    }, (from, reason, code) => {
      if (from !== current) return
      current = undefined
      if (switching) return
      if (resumable()) swap(handle, undefined)
      else finish(reason, code)
    })
    link.ws.addEventListener('open', () => link.ws.send(hello(resume)))
    return link
  }
  // Replaces the socket by a resumed one. `old` is the still-open socket of a goAway.
  async function swap(resume, old) {
    switching = true
    try {
      const link = dialGemini(resume)
      await link.ready
      if (ctx.closed) return
      current = link
      barren++
      old?.ws.close()
      for (const message of held.splice(0)) sendJson(current, message)
    } catch (error) {
      old?.ws.close()
      finish(error.reason)
    } finally { switching = false; held.length = 0 }
  }
  function receive(m) {
    if (m.serverContent || m.toolCall) barren = 0
    for (const call of m.toolCall?.functionCalls ?? [])
      say({ kind: 'call', call: call.id, name: call.name, arguments: plain(call.args) ? call.args : {} })
    for (const id of m.toolCallCancellation?.ids ?? []) say({ kind: 'cancel', call: id })
    const resumption = m.sessionResumptionUpdate
    if (resumption?.resumable && resumption.newHandle) handle = resumption.newHandle
    const content = m.serverContent
    if (content) {
      const said = content.inputTranscription?.text
      if (said) say({ kind: 'heard', text: heard += said })
      if (content.interrupted) reply = ''
      else {
        let added = content.outputTranscription?.text ?? ''
        for (const part of content.modelTurn?.parts ?? []) if (!part.thought && typeof part.text === 'string') added += part.text
        if (added) say({ kind: 'reply', text: reply += added })
      }
      if (content.generationComplete || content.turnComplete) { say({ kind: 'turn' }); heard = reply = '' }
    }
    if (m.goAway && !switching) {
      if (resumable()) swap(handle, current)
      else finish('')
    }
  }
  current = dialGemini()
  return {
    ready: current.ready,
    audio: data => { if (!switching) sendJson(current, { realtimeInput: { audio: { mimeType: `audio/pcm;rate=${setup.rate}`, data } } }) },
    frame(data) {
      const message = { realtimeInput: { video: { mimeType: 'image/jpeg', data } } }
      // Keep the picture paired with a delayed result even during session resumption.
      if (switching) {
        if (held.at(-1)?.realtimeInput) held.pop()
        hold(message)
      } else sendJson(current, message)
    },
    result({ call, name, ...result }) {
      const message = { toolResponse: { functionResponses: [{ id: call, name, response: outcome(result) }] } }
      if (switching) hold(message); else sendJson(current, message)
    }
  }
}

function openai(ctx, setup) {
  const { say, finish } = ctx
  const base = (setup.baseUrl || 'https://api.openai.com/v1').replace(/\/+$/, '')
  const url = `${websocketUrl(base)}/realtime?model=${encodeURIComponent(setup.model || 'gpt-realtime-2.1')}`
  let heard = '', reply = '', active = false, wantReply = false, configured = false, images = 0, image, failed = ''
  const calls = new Set(), seen = new Set(), batch = new Set()
  const send = value => sendJson(link, value)
  // At most one response.create per batch of results, and never while a response runs or a call is open.
  const ask = () => {
    if (!wantReply || active || calls.size) return
    wantReply = false; active = true
    send({ type: 'response.create' })
  }
  const link = dial(ctx, url, { Authorization: `Bearer ${ctx.key}` }, (from, m) => {
    if (!from.live) {
      if (m.type === 'session.created' && !configured) {
        configured = true
        send({ type: 'session.update', session: {
          type: 'realtime',
          instructions: setup.instructions,
          output_modalities: ['text'],
          audio: { input: {
            format: { type: 'audio/pcm', rate: setup.rate },
            turn_detection: { type: 'server_vad', silence_duration_ms: 300, create_response: true, interrupt_response: true },
            transcription: { model: 'gpt-4o-mini-transcribe' }
          } },
          tools: tools(setup).map(({ name, description, parameters = { type: 'object', properties: {} } }) => ({ type: 'function', name, description, parameters })),
          tool_choice: 'auto'
        } })
      } else if (m.type === 'session.updated') from.ok()
      else if (m.type === 'error') from.fail(m.error?.message ?? '')
      return
    }
    switch (m.type) {
      case 'response.created': active = true; break
      case 'response.output_text.delta':
      case 'response.output_audio_transcript.delta':
        if (m.delta) say({ kind: 'reply', text: reply += m.delta })
        break
      case 'conversation.item.input_audio_transcription.delta':
        if (m.delta) say({ kind: 'heard', text: heard += m.delta })
        break
      case 'conversation.item.input_audio_transcription.completed':
        if (typeof m.transcript === 'string') say({ kind: 'heard', text: heard = m.transcript })
        break
      case 'response.output_item.done': {
        const item = m.item
        if (item?.type !== 'function_call' || item.status !== 'completed') break
        if (!item.call_id || seen.has(item.call_id)) break
        let args
        try { args = JSON.parse(item.arguments) } catch {}
        seen.add(item.call_id)
        calls.add(item.call_id)
        batch.add(item.call_id)
        say({ kind: 'call', call: item.call_id, name: item.name, arguments: plain(args) ? args : {} })
        break
      }
      case 'response.done':
        active = false
        if (m.response?.status === 'cancelled') {
          // An earlier completed response can still be awaiting review or its Agent reply.
          for (const call of batch) if (calls.delete(call)) say({ kind: 'cancel', call })
          wantReply = false
        }
        batch.clear()
        say({ kind: 'turn' }); heard = reply = ''
        ask()
        break
      case 'error':
        failed = m.error?.message ?? ''
        break
    }
  }, (_, reason, code) => finish(reason || failed, code))
  return {
    ready: link.ready,
    audio: audio => send({ type: 'input_audio_buffer.append', audio }),
    frame(data, observation) {
      const id = `img_${++images}`
      send({ type: 'conversation.item.create', item: { id, type: 'message', role: 'user',
        content: [...(observation ? [{ type: 'input_text', text: `observation=${observation}` }] : []),
          { type: 'input_image', image_url: 'data:image/jpeg;base64,' + data }] } })
      if (image) send({ type: 'conversation.item.delete', item_id: image })
      image = id
    },
    result({ call, ...result }) {
      if (!calls.delete(call)) return
      send({ type: 'conversation.item.create', item: { type: 'function_call_output', call_id: call,
        output: JSON.stringify(outcome(result)) } })
      wantReply = result.status !== 'interrupted'
      ask()
    }
  }
}

// setup: {provider, key, rate, model?, baseUrl?, instructions, tools}
//   comni has no key, model, address or tools: the address is fixed in comni.mjs and refused here when given.
// emit(event): receives the realtime events without `event` and `session`.
// options: WebSocket (constructor, default globalThis.WebSocket), timeout (connect + setup limit in ms, default 15000),
//   queueTimeout (comni only: limit in ms for waiting in its queue and for the worker to load, default 120000),
//   Comni's emit may return false for a full pipe; call drain once the pipe is writable again.
//   signal (AbortSignal: aborting while connecting closes the sockets and rejects).
export async function open(setup, emit, options = {}) {
  if (setup.provider === 'minicpm') {
    const { openMini } = await import('./minicpm.mjs')
    return openMini(setup, emit, options)
  }
  const service = Object.hasOwn(services, setup.provider) ? services[setup.provider] : undefined
  if (!service) throw Error(`不支持的实时服务：${String(setup.provider).slice(0, 40)}`)
  const { title, hint } = service
  const { signal } = options
  let key = ''
  if (setup.provider === 'comni') {
    const refusal = refuse(setup)
    if (refusal) throw Error(refusal)
  } else {
    key = typeof setup.key === 'string' ? setup.key.trim() : ''
    if (!key) throw Error('请填写 API 密钥')
  }
  const cancelled = () => Error('实时会话已取消')
  if (signal?.aborted) throw cancelled()
  const needle = JSON.stringify(key).slice(1, -1)
  const clean = text => key ? text.split(key).join('***') : text
  const cap = text => clean(text).slice(0, 300)
  const ctx = {
    key, links: new Set(), closed: false,
    WS: options.WebSocket ?? globalThis.WebSocket,
    timeout: options.timeout ?? 15_000,
    queueTimeout: options.queueTimeout ?? 120_000,
    dial: (...args) => dial(ctx, ...args),
    send: sendJson,
    failure: reason => Object.assign(Error(cap(`无法连接 ${title}，${hint}${reason ? ' · ' + reason : ''}`)), { reason: clean(reason ?? '') }),
    say(event) {
      if (ctx.closed) return
      if (!key) return emit(event)
      const text = JSON.stringify(event)
      emit(text.includes(needle) ? JSON.parse(text.split(needle).join('***')) : event)
    },
    // The service ended the session. A normal close (code 1000, no reason) carries no error.
    finish(reason, code) {
      if (ctx.closed) return
      const normal = code === 1000 && !reason
      ctx.say(normal ? { kind: 'closed' } : { kind: 'closed', error: cap(`${title} 已断开${reason ? ' · ' + reason : ''}`) })
      stop()
    }
  }
  function stop() {
    ctx.closed = true
    for (const link of ctx.links) link.ws.close()
  }
  const session = service.start(ctx, setup)
  const abort = () => stop()
  signal?.addEventListener('abort', abort, { once: true })
  try { await session.ready } catch (error) { stop(); throw signal?.aborted ? cancelled() : error } finally { signal?.removeEventListener('abort', abort) }
  if (signal?.aborted) { stop(); throw cancelled() }
  const guard = action => (...args) => { if (!ctx.closed) action?.(...args) }
  return {
    audio: guard(session.audio), frame: guard(session.frame), result: guard(session.result),
    drain: guard(session.drain), played: guard(session.played), close: stop
  }
}
