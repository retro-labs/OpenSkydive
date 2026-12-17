// SPDX-License-Identifier: GPL-3.0-only
import test from 'node:test'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { connect } from 'node:net'
import { setTimeout as sleep } from 'node:timers/promises'
import { open } from '../../Integrations/realtime.mjs'
import { listen, frame } from './fixtures/ws-server.mjs'

const KEY = 'sk-test-secret-key'
const tools = [{ name: 'scroll', description: '滚动页面', parameters: { type: 'object', properties: { direction: { type: 'string' } }, required: [] } }]
const it = (name, fn) => test(name, { timeout: 10_000 }, fn)

async function server(t, options) {
  const s = await listen(options)
  t.after(() => s.close())
  return s
}
// Collects emitted events; every event ever emitted is checked for the key when the test ends.
function events(t) {
  const queue = [], waiters = [], all = []
  t.after(() => assert.ok(!JSON.stringify(all).includes(KEY), 'the key leaked into an event'))
  return {
    emit(event) { all.push(event); const waiter = waiters.shift(); if (waiter) waiter(event); else queue.push(event) },
    take: () => queue.length ? Promise.resolve(queue.shift()) : new Promise(resolve => waiters.push(resolve)),
    async quiet(ms = 100) { await sleep(ms); assert.deepEqual(queue, []) }
  }
}
async function silent(conn, ms = 100) { await sleep(ms); assert.equal(conn.messages.length, 0) }

const geminiSetup = (extra = {}) => ({
  model: 'models/gemini-4-live',
  generationConfig: { responseModalities: ['AUDIO'] },
  systemInstruction: { parts: [{ text: '你是助手' }] },
  tools: [{ functionDeclarations: tools }],
  inputAudioTranscription: {},
  outputAudioTranscription: {},
  realtimeInputConfig: { activityHandling: 'START_OF_ACTIVITY_INTERRUPTS', automaticActivityDetection: { silenceDurationMs: 300 } },
  contextWindowCompression: { slidingWindow: {} },
  sessionResumption: {},
  ...extra
})
async function gemini(t, extra = {}) {
  const s = await server(t), ev = events(t)
  const pending = open({ provider: 'gemini', key: KEY, rate: 16000, baseUrl: s.url, instructions: '你是助手', tools, ...extra }, ev.emit)
  const conn = await s.next()
  const setup = await conn.json()
  conn.send({ setupComplete: {} })
  const live = await pending
  t.after(() => live.close())
  return { s, ev, conn, setup, live }
}

it('Gemini sends the key as a header only and the documented setup', async t => {
  const s = await server(t), ev = events(t)
  let ready = false
  const pending = open({ provider: 'gemini', key: KEY, rate: 16000, baseUrl: s.url, instructions: '你是助手', tools }, ev.emit).then(live => { ready = true; return live })
  const conn = await s.next()
  assert.equal(conn.headers['x-goog-api-key'], KEY)
  assert.equal(conn.url, '/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent')
  assert.deepEqual(await conn.json(), { setup: geminiSetup() })
  await sleep(100)
  assert.equal(ready, false, 'open resolved before setupComplete')
  conn.send({ setupComplete: {} })
  const live = await pending
  assert.equal(ready, true)
  live.close()
})
it('Gemini declares a tool without parameters without that key', async t => {
  const { setup } = await gemini(t, { tools: [{ name: 'refresh', description: '刷新' }, tools[0]] })
  assert.deepEqual(setup.setup.tools, [{ functionDeclarations: [{ name: 'refresh', description: '刷新' }, tools[0]] }])
  assert.equal('parameters' in setup.setup.tools[0].functionDeclarations[0], false)
})
it('Gemini prefixes a custom model and keeps a models/ resource name', async t => {
  const first = await gemini(t, { model: 'gemini-x' })
  assert.equal(first.setup.setup.model, 'models/gemini-x')
  const second = await gemini(t, { model: 'models/tuned/y' })
  assert.equal(second.setup.setup.model, 'models/tuned/y')
})
it('Gemini uses a baseUrl that already names the endpoint as is', async t => {
  const s = await server(t), ev = events(t)
  const pending = open({ provider: 'gemini', key: KEY, rate: 16000, baseUrl: s.url + '/custom/BidiGenerateContent', instructions: 'x', tools: [] }, ev.emit)
  const conn = await s.next()
  assert.equal(conn.url, '/custom/BidiGenerateContent')
  assert.equal('tools' in (await conn.json()).setup, false)
  conn.send({ setupComplete: {} })
  ;(await pending).close()
})
it('Gemini forwards audio and frames with the given rate, including large payloads', async t => {
  const { conn, live } = await gemini(t, { rate: 24000 })
  live.audio('AAEC')
  assert.deepEqual(await conn.json(), { realtimeInput: { audio: { mimeType: 'audio/pcm;rate=24000', data: 'AAEC' } } })
  live.frame('/9j/')
  assert.deepEqual(await conn.json(), { realtimeInput: { video: { mimeType: 'image/jpeg', data: '/9j/' } } })
  for (const size of [300, 70_000]) {
    live.frame('A'.repeat(size))
    assert.equal((await conn.json()).realtimeInput.video.data.length, size)
  }
})
it('Gemini understands JSON in binary frames and turns tool calls into events', async t => {
  const { conn, ev, live } = await gemini(t)
  conn.sendBinary({ toolCall: { functionCalls: [{ id: 'c1', name: 'scroll', args: { direction: 'down' } }, { id: 'c2', name: 'scroll' }, { id: 'c3', name: 'scroll', args: 'x' }] } })
  assert.deepEqual(await ev.take(), { kind: 'call', call: 'c1', name: 'scroll', arguments: { direction: 'down' } })
  assert.deepEqual(await ev.take(), { kind: 'call', call: 'c2', name: 'scroll', arguments: {} })
  assert.deepEqual(await ev.take(), { kind: 'call', call: 'c3', name: 'scroll', arguments: {} })
  live.result({ call: 'c1', name: 'scroll', output: '正在向下滚动' })
  assert.deepEqual(await conn.json(), { toolResponse: { functionResponses: [{ id: 'c1', name: 'scroll', response: { output: '正在向下滚动' } }] } })
  live.result({ call: 'c2', name: 'scroll', error: '滚动需要辅助功能权限' })
  assert.deepEqual(await conn.json(), { toolResponse: { functionResponses: [{ id: 'c2', name: 'scroll', response: { error: '滚动需要辅助功能权限' } }] } })
  conn.send({ toolCallCancellation: { ids: ['c1', 'c3'] } })
  assert.deepEqual(await ev.take(), { kind: 'cancel', call: 'c1' })
  assert.deepEqual(await ev.take(), { kind: 'cancel', call: 'c3' })
})
it('Gemini accumulates transcripts per turn, skips thoughts and honours interruptions', async t => {
  const { conn, ev } = await gemini(t)
  conn.send({ serverContent: { inputTranscription: { text: '向下' } } })
  assert.deepEqual(await ev.take(), { kind: 'heard', text: '向下' })
  conn.send({ serverContent: { inputTranscription: { text: '滚动' }, outputTranscription: { text: '好' } } })
  assert.deepEqual(await ev.take(), { kind: 'heard', text: '向下滚动' })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '好' })
  conn.send({ serverContent: { modelTurn: { parts: [{ text: '思考中', thought: true }, { inlineData: { data: 'AA==', mimeType: 'audio/pcm' } }, { text: '的' }] } } })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '好的' })
  conn.send({ serverContent: { turnComplete: true } })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  conn.send({ serverContent: { outputTranscription: { text: '新' }, inputTranscription: { text: '再' } } })
  assert.deepEqual(await ev.take(), { kind: 'heard', text: '再' })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '新' })
  conn.send({ serverContent: { interrupted: true, outputTranscription: { text: '丢弃' } } })
  conn.send({ serverContent: { outputTranscription: { text: '重来' }, generationComplete: true } })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '重来' })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  await ev.quiet()
})
it('Gemini resumes on goAway, drops audio and keeps the latest picture before a result', async t => {
  const { s, ev, conn, setup, live } = await gemini(t)
  conn.send({ sessionResumptionUpdate: { newHandle: 'h0', resumable: false } })
  conn.send({ sessionResumptionUpdate: { newHandle: 'h1', resumable: true } })
  conn.send({ sessionResumptionUpdate: { newHandle: '', resumable: true } })
  conn.send({ goAway: { timeLeft: '5s' } })
  const next = await s.next()
  assert.equal(next.headers['x-goog-api-key'], KEY)
  assert.deepEqual(await next.json(), { setup: { ...setup.setup, sessionResumption: { handle: 'h1' } } })
  live.audio('ZHJvcA==')
  live.frame('ZHJvcA==')
  live.frame('QQ==', '1.0.2')
  live.result({ call: 'c1', name: 'scroll', output: '保留' })
  next.send({ setupComplete: {} })
  await conn.closed
  live.audio('bmV3')
  assert.deepEqual(await next.json(), { realtimeInput: { video: { mimeType: 'image/jpeg', data: 'QQ==' } } })
  assert.deepEqual(await next.json(), { toolResponse: { functionResponses: [{ id: 'c1', name: 'scroll', response: { output: '保留' } }] } })
  assert.deepEqual(await next.json(), { realtimeInput: { audio: { mimeType: 'audio/pcm;rate=16000', data: 'bmV3' } } })
  next.send({ serverContent: { outputTranscription: { text: '续' } } })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '续' })
  await silent(next)
  await ev.quiet()
})
it('Gemini reconnects once after an unexpected close when it holds a handle', async t => {
  const { s, ev, conn, setup, live } = await gemini(t)
  conn.send({ sessionResumptionUpdate: { newHandle: 'h1', resumable: true } })
  conn.close(1011, 'boom')
  const next = await s.next()
  assert.deepEqual(await next.json(), { setup: { ...setup.setup, sessionResumption: { handle: 'h1' } } })
  next.send({ setupComplete: {} })
  await conn.closed
  await sleep(50)
  live.audio('YQ==')
  assert.deepEqual(await next.json(), { realtimeInput: { audio: { mimeType: 'audio/pcm;rate=16000', data: 'YQ==' } } })
  await ev.quiet()
})
it('Gemini ends the session when the reconnect fails or there is no handle', async t => {
  const { s, ev, conn } = await gemini(t)
  conn.send({ sessionResumptionUpdate: { newHandle: 'h1', resumable: true } })
  conn.send({ goAway: {} })
  const next = await s.next()
  await next.json()
  next.close(1011, 'again')
  assert.deepEqual(await ev.take(), { kind: 'closed', error: 'Gemini Live 已断开 · again' })
  await ev.quiet()
  const bare = await gemini(t)
  bare.conn.send({ goAway: {} })
  assert.deepEqual(await bare.ev.take(), { kind: 'closed', error: 'Gemini Live 已断开' })
  await bare.conn.closed
  assert.equal(bare.s.connections.length, 1)
})
it('Gemini gives up when resumed sockets keep closing without bringing anything', async t => {
  const s = await server(t), ev = events(t)
  const pending = open({ provider: 'gemini', key: KEY, rate: 16000, baseUrl: s.url, instructions: 'x', tools }, ev.emit)
  let sockets = 0
  const serve = async () => {
    for (;;) {
      const conn = await s.next()
      await conn.json()
      conn.send({ setupComplete: {} })
      if (!sockets++) conn.send({ sessionResumptionUpdate: { newHandle: 'h1', resumable: true } })
      conn.close(1011, 'quota exhausted')
    }
  }
  serve()
  const live = await pending
  assert.deepEqual(await ev.take(), { kind: 'closed', error: 'Gemini Live 已断开 · quota exhausted' })
  await ev.quiet(200)
  assert.equal(s.connections.length, 4)
  live.close()
})
it('Gemini keeps switching on goAway while content arrives between switches', async t => {
  const { s, ev, conn, live } = await gemini(t)
  let current = conn
  for (let i = 0; i < 6; i++) {
    current.send({ sessionResumptionUpdate: { newHandle: 'h' + i, resumable: true } })
    current.send({ serverContent: { outputTranscription: { text: String(i) } } })
    assert.equal((await ev.take()).kind, 'reply')
    current.send({ goAway: {} })
    const next = await s.next()
    await next.json()
    next.send({ setupComplete: {} })
    await current.closed
    current = next
  }
  live.audio('YQ==')
  assert.equal((await current.json()).realtimeInput.audio.data, 'YQ==')
  await ev.quiet()
})
it('Gemini reports a server close once, with the reason and without the key', async t => {
  const { conn, ev, live } = await gemini(t)
  conn.close(1008, `额度用完 ${KEY}`)
  assert.deepEqual(await ev.take(), { kind: 'closed', error: 'Gemini Live 已断开 · 额度用完 ***' })
  live.audio('YQ==')
  await ev.quiet()
  const normal = await gemini(t)
  normal.conn.close(1000, '')
  assert.deepEqual(await normal.ev.take(), { kind: 'closed' })
})
it('Gemini rejects when the socket closes, is refused or stalls before setupComplete', async t => {
  const s = await server(t), ev = events(t)
  const base = { provider: 'gemini', key: KEY, rate: 16000, baseUrl: s.url, instructions: 'x', tools }
  const closing = open(base, ev.emit)
  const conn = await s.next()
  await conn.json()
  conn.close(4001, `API key ${KEY} not valid`)
  await assert.rejects(closing, error => error.message === '无法连接 Gemini Live，请检查网络、密钥和模型 · API key *** not valid')
  s.reject = 401
  // Node 22 includes the WebSocket handshake error. Other runtimes can omit it.
  const refusal = '无法连接 Gemini Live，请检查网络、密钥和模型'
  await assert.rejects(open(base, ev.emit), ({ message }) =>
    message === refusal || message === `${refusal} · Received network error or non-101 status code.`)
  s.reject = undefined
  const stalled = open(base, ev.emit, { timeout: 100 })
  const quiet = await s.next()
  await assert.rejects(stalled, /请检查网络、密钥和模型 · 连接超时/)
  await quiet.closed
})
it('Gemini is silent after close()', async t => {
  const { conn, ev, live } = await gemini(t)
  live.close()
  assert.deepEqual(await conn.closed, { code: 1005, reason: '' })
  live.audio('YQ==')
  live.frame('YQ==')
  live.result({ call: 'c', name: 'scroll', output: 'x' })
  live.close()
  await silent(conn)
  await ev.quiet()
})

const callDone = (id, name, args) => ({ type: 'response.output_item.done', item: { type: 'function_call', status: 'completed', call_id: id, name, arguments: args } })
async function openai(t, extra = {}) {
  const s = await server(t), ev = events(t)
  const pending = open({ provider: 'openai', key: KEY, rate: 24000, baseUrl: s.url + '/v1/', instructions: '你是助手', tools, ...extra }, ev.emit)
  const conn = await s.next()
  conn.send({ type: 'session.created', session: {} })
  const update = await conn.json()
  conn.send({ type: 'session.updated', session: {} })
  const live = await pending
  t.after(() => live.close())
  return { s, ev, conn, update, live }
}

it('OpenAI sends the bearer header, the model query and the session update', async t => {
  const s = await server(t), ev = events(t)
  let ready = false
  const pending = open({ provider: 'openai', key: KEY, rate: 16000, baseUrl: s.url + '/v1//', instructions: '你是助手', tools, model: 'gpt-x' }, ev.emit).then(live => { ready = true; return live })
  const conn = await s.next()
  assert.equal(conn.headers.authorization, `Bearer ${KEY}`)
  assert.equal(conn.url, '/v1/realtime?model=gpt-x')
  await sleep(50)
  assert.equal(conn.messages.length, 0, 'session.update before session.created')
  conn.send({ type: 'session.created' })
  assert.deepEqual(await conn.json(), { type: 'session.update', session: {
    type: 'realtime',
    instructions: '你是助手',
    output_modalities: ['text'],
    audio: { input: {
      format: { type: 'audio/pcm', rate: 16000 },
      turn_detection: { type: 'server_vad', silence_duration_ms: 300, create_response: true, interrupt_response: true },
      transcription: { model: 'gpt-4o-mini-transcribe' }
    } },
    tools: [{ type: 'function', ...tools[0] }],
    tool_choice: 'auto'
  } })
  await sleep(50)
  assert.equal(ready, false, 'open resolved before session.updated')
  conn.send({ type: 'session.updated' })
  ;(await pending).close()
})
it('OpenAI sends a tool without parameters with an empty object schema', async t => {
  const { update } = await openai(t, { tools: [{ name: 'refresh', description: '刷新' }] })
  assert.deepEqual(update.session.tools, [{ type: 'function', name: 'refresh', description: '刷新', parameters: { type: 'object', properties: {} } }])
})
it('OpenAI uses the default model', async t => {
  const { conn } = await openai(t)
  assert.equal(conn.url, '/v1/realtime?model=gpt-realtime-2.1')
})
it('OpenAI rejects with the server message when an error precedes session.updated', async t => {
  const s = await server(t), ev = events(t)
  const pending = open({ provider: 'openai', key: KEY, rate: 24000, baseUrl: s.url, instructions: 'x', tools }, ev.emit)
  const conn = await s.next()
  conn.send({ type: 'session.created' })
  await conn.json()
  conn.send({ type: 'error', error: { message: `model not found for ${KEY}` } })
  await assert.rejects(pending, error => error.message === '无法连接 OpenAI Realtime，请检查网络、密钥和模型 · model not found for ***')
  await conn.closed
})
it('OpenAI forwards audio and keeps only the newest image item', async t => {
  const { conn, live } = await openai(t)
  live.audio('AAEC')
  assert.deepEqual(await conn.json(), { type: 'input_audio_buffer.append', audio: 'AAEC' })
  const image = data => ({ type: 'conversation.item.create', item: { id: data.id, type: 'message', role: 'user',
    content: [{ type: 'input_image', image_url: 'data:image/jpeg;base64,' + data.b64 }] } })
  live.frame('QQ==')
  assert.deepEqual(await conn.json(), image({ id: 'img_1', b64: 'QQ==' }))
  await silent(conn)
  live.frame('Qg==')
  assert.deepEqual(await conn.json(), image({ id: 'img_2', b64: 'Qg==' }))
  assert.deepEqual(await conn.json(), { type: 'conversation.item.delete', item_id: 'img_1' })
  live.frame('Qw==')
  assert.equal((await conn.json()).item.id, 'img_3')
  assert.deepEqual(await conn.json(), { type: 'conversation.item.delete', item_id: 'img_2' })
})
it('OpenAI keeps the frame reference and returns exactly one delayed tool result', async t => {
  const { conn, ev, live } = await openai(t)
  conn.send({ type: 'response.created' })
  conn.send(callDone('review', 'propose', '{"observation":"1.0.1","x":500,"y":250,"action":"click"}'))
  assert.equal((await ev.take()).arguments.observation, '1.0.1')
  conn.send({ type: 'response.done', response: { status: 'completed' } })
  await ev.take()
  await silent(conn)
  live.frame('QQ==', '1.1.2')
  live.result({ call: 'review', name: 'propose', status: 'accepted', observation: '1.1.2', output: '尚未核实' })
  assert.deepEqual((await conn.json()).item.content, [
    { type: 'input_text', text: 'observation=1.1.2' }, { type: 'input_image', image_url: 'data:image/jpeg;base64,QQ==' }
  ])
  const { item } = await conn.json()
  assert.equal(item.call_id, 'review')
  assert.deepEqual(JSON.parse(item.output), { output: '尚未核实', status: 'accepted', observation: '1.1.2' })
  assert.deepEqual(await conn.json(), { type: 'response.create' })
  await silent(conn)
})
it('OpenAI turns text, transcript and call events into whole-turn events', async t => {
  const { conn, ev } = await openai(t)
  conn.send({ type: 'conversation.item.input_audio_transcription.delta', delta: '向下' })
  conn.send({ type: 'conversation.item.input_audio_transcription.delta', delta: '滚' })
  assert.deepEqual(await ev.take(), { kind: 'heard', text: '向下' })
  assert.deepEqual(await ev.take(), { kind: 'heard', text: '向下滚' })
  conn.send({ type: 'conversation.item.input_audio_transcription.completed', transcript: '向下滚动' })
  assert.deepEqual(await ev.take(), { kind: 'heard', text: '向下滚动' })
  conn.send({ type: 'response.created' })
  conn.send({ type: 'response.output_text.delta', delta: '好' })
  conn.send({ type: 'response.output_audio_transcript.delta', delta: '的' })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '好' })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '好的' })
  conn.send(callDone('c1', 'scroll', '{"direction":"down"}'))
  conn.send(callDone('c2', 'scroll', '{oops'))
  conn.send(callDone('c3', 'scroll', '[1]'))
  conn.send({ type: 'response.output_item.done', item: { type: 'function_call', status: 'incomplete', call_id: 'c4', name: 'scroll', arguments: '{}' } })
  conn.send({ type: 'response.output_item.done', item: { type: 'message', status: 'completed' } })
  assert.deepEqual(await ev.take(), { kind: 'call', call: 'c1', name: 'scroll', arguments: { direction: 'down' } })
  assert.deepEqual(await ev.take(), { kind: 'call', call: 'c2', name: 'scroll', arguments: {} })
  assert.deepEqual(await ev.take(), { kind: 'call', call: 'c3', name: 'scroll', arguments: {} })
  conn.send({ type: 'response.done', response: { status: 'completed' } })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  conn.send({ type: 'response.output_text.delta', delta: '新' })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '新' })
  conn.send({ type: 'conversation.item.input_audio_transcription.delta', delta: '再' })
  assert.deepEqual(await ev.take(), { kind: 'heard', text: '再' })
  await ev.quiet()
})
it('OpenAI asks for the next reply only after the response ended', async t => {
  const { conn, ev, live } = await openai(t)
  conn.send({ type: 'response.created' })
  conn.send(callDone('c1', 'scroll', '{}'))
  assert.equal((await ev.take()).call, 'c1')
  live.result({ call: 'c1', name: 'scroll', output: '正在向下滚动' })
  assert.deepEqual(await conn.json(), { type: 'conversation.item.create', item: { type: 'function_call_output', call_id: 'c1', output: '{"output":"正在向下滚动"}' } })
  await silent(conn)
  conn.send({ type: 'response.done', response: { status: 'completed' } })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  assert.deepEqual(await conn.json(), { type: 'response.create' })
  await silent(conn)
  conn.send({ type: 'response.created' })
  conn.send({ type: 'response.done', response: { status: 'completed' } })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  // Idle again: the next result asks at once, and an error result is carried as {error}.
  conn.send(callDone('c2', 'scroll', '{}'))
  assert.equal((await ev.take()).call, 'c2')
  live.result({ call: 'c2', name: 'scroll', error: '滚动需要辅助功能权限' })
  assert.equal((await conn.json()).item.output, '{"error":"滚动需要辅助功能权限"}')
  assert.deepEqual(await conn.json(), { type: 'response.create' })
})
it('OpenAI waits for every call of a response before asking', async t => {
  const { conn, ev, live } = await openai(t)
  conn.send({ type: 'response.created' })
  conn.send(callDone('c1', 'scroll', '{}'))
  conn.send(callDone('c2', 'scroll', '{}'))
  await ev.take(); await ev.take()
  live.result({ call: 'c1', name: 'scroll', output: 'a' })
  assert.equal((await conn.json()).item.call_id, 'c1')
  conn.send({ type: 'response.done', response: { status: 'completed' } })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  await silent(conn)
  live.result({ call: 'c2', name: 'scroll', output: 'b' })
  assert.equal((await conn.json()).item.call_id, 'c2')
  assert.deepEqual(await conn.json(), { type: 'response.create' })
  await silent(conn)
})
it('OpenAI keeps control deltas and the background job receipt in separate outputs', async t => {
  const { conn, ev, live } = await openai(t)
  conn.send(callDone('read', 'observe', '{}'))
  conn.send(callDone('bg', 'ask_agent', '{"background":true,"text":"整理"}'))
  await ev.take(); await ev.take()
  const controls = { base: '1.0.1', partial: false, removed: ['c1'], upsert: [] }
  live.result({ call: 'read', status: 'ready', output: 'ok', controls, observation: '1.0.2' })
  live.result({ call: 'bg', status: 'running', output: 'job-1' })
  assert.deepEqual(JSON.parse((await conn.json()).item.output), { status: 'ready', output: 'ok', controls, observation: '1.0.2' })
  assert.deepEqual(JSON.parse((await conn.json()).item.output), { status: 'running', output: 'job-1' })
  assert.deepEqual(await conn.json(), { type: 'response.create' })
})
it('OpenAI withdraws only the cancelled response and ignores replays and late results', async t => {
  const { conn, ev, live } = await openai(t)
  conn.send({ type: 'response.created' })
  conn.send(callDone('earlier', 'ask_agent', '{}'))
  conn.send({ type: 'response.done', response: { status: 'completed' } })
  assert.equal((await ev.take()).call, 'earlier')
  assert.equal((await ev.take()).kind, 'turn')
  conn.send({ type: 'response.created' })
  conn.send(callDone('review', 'propose', '{}'))
  conn.send(callDone('review', 'propose', '{}'))
  conn.send({ type: 'response.done', response: { status: 'cancelled' } })
  assert.equal((await ev.take()).call, 'review')
  assert.deepEqual(await ev.take(), { kind: 'cancel', call: 'review' })
  assert.equal((await ev.take()).kind, 'turn')
  live.result({ call: 'review', error: 'late' })
  live.result({ call: 'earlier', status: 'completed', output: 'ok' })
  assert.equal((await conn.json()).item.call_id, 'earlier')
  assert.deepEqual(await conn.json(), { type: 'response.create' })
  conn.send(callDone('review', 'propose', '{}'))
  await ev.quiet()
  await silent(conn)
})
it('OpenAI records a local interruption without starting another reply while the user speaks', async t => {
  const { conn, ev, live } = await openai(t)
  conn.send(callDone('step', 'propose', '{}'))
  assert.equal((await ev.take()).call, 'step')
  live.result({ call: 'step', status: 'interrupted', error: '已撤回' })
  assert.equal((await conn.json()).item.call_id, 'step')
  await silent(conn)
})
it('OpenAI clears the reply of a cancelled response and still reports the turn', async t => {
  const { conn, ev } = await openai(t)
  conn.send({ type: 'response.created' })
  conn.send({ type: 'response.output_text.delta', delta: '被打断' })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '被打断' })
  conn.send({ type: 'response.done', response: { status: 'cancelled' } })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  conn.send({ type: 'response.output_text.delta', delta: '重来' })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '重来' })
})
it('OpenAI remembers a late error for the close and never emits after close()', async t => {
  const { conn, ev } = await openai(t)
  conn.send({ type: 'error', error: { message: 'quota exceeded' } })
  await ev.quiet()
  conn.close(1011, '')
  assert.deepEqual(await ev.take(), { kind: 'closed', error: 'OpenAI Realtime 已断开 · quota exceeded' })
  const other = await openai(t)
  other.live.close()
  other.conn.send({ type: 'response.output_text.delta', delta: 'x' })
  other.conn.send({ type: 'response.done', response: {} })
  other.live.audio('YQ==')
  await silent(other.conn)
  await other.ev.quiet()
})

it('an empty key rejects without opening a socket and an unknown provider rejects', async t => {
  let sockets = 0
  const WebSocket = class { constructor() { sockets++ } }
  for (const provider of ['gemini', 'openai'])
    for (const key of ['', '   ', undefined])
      await assert.rejects(open({ provider, key, rate: 16000, instructions: 'x', tools }, () => {}, { WebSocket }), /请填写 API 密钥/)
  await assert.rejects(open({ provider: 'claude', key: KEY, rate: 16000, instructions: 'x', tools }, () => {}, { WebSocket }), /不支持/)
  await assert.rejects(open({ provider: 'constructor', key: KEY, rate: 16000, instructions: 'x', tools }, () => {}, { WebSocket }), /不支持/)
  assert.equal(sockets, 0)
})

it('the fixture server decodes continuation frames and every length form', async t => {
  const s = await server(t)
  const socket = connect(s.port, '127.0.0.1')
  t.after(() => socket.destroy())
  socket.write(`GET /x HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n`)
  const conn = await s.next()
  const mask = Buffer.from([1, 2, 3, 4])
  socket.write(Buffer.concat([frame(1, Buffer.from('hel'), { fin: false, mask }), frame(0, Buffer.from('lo'), { mask })]))
  assert.deepEqual(await conn.next(), { binary: false, data: 'hello' })
  for (const size of [125, 126, 65_535, 65_536]) {
    socket.write(frame(2, Buffer.alloc(size, 7), { mask }))
    const message = await conn.next()
    assert.equal(message.binary, true)
    assert.equal(message.data.length, size)
    assert.ok(message.data.every(byte => byte === 7))
  }
  const pong = once(conn, 'pong')
  socket.write(frame(9, Buffer.from('p'), { mask }))
  socket.write(frame(10, Buffer.from('q'), { mask }))
  assert.equal((await pong)[0].toString(), 'q')
  socket.write(frame(8, Buffer.from([0x0f, 0xa0, 0x62, 0x79, 0x65]), { mask }))
  assert.deepEqual(await conn.closed, { code: 4000, reason: 'bye' })
})

// bridge.mjs as a child process
function bridge(t) {
  const child = spawn(process.execPath, ['Integrations/bridge.mjs'], { stdio: ['pipe', 'pipe', 'inherit'] })
  t.after(() => child.kill())
  const queue = [], waiters = []
  createInterface({ input: child.stdout }).on('line', line => {
    const value = JSON.parse(line)
    const waiter = waiters.shift()
    if (waiter) waiter(value); else queue.push(value)
  })
  return {
    child,
    send: value => child.stdin.write(JSON.stringify(value) + '\n'),
    line: () => queue.length ? Promise.resolve(queue.shift()) : new Promise(resolve => waiters.push(resolve)),
    async quiet(ms = 150) { await sleep(ms); assert.deepEqual(queue, []) }
  }
}
async function session(t, s, id = 'r1', sessionId = 's1', key = KEY) {
  const b = bridge(t)
  b.send({ id, method: 'realtime', session: sessionId, provider: 'gemini', key, rate: 16000, baseUrl: s.url, instructions: '你是助手', tools })
  const conn = await s.next()
  await conn.json()
  conn.send({ setupComplete: {} })
  assert.deepEqual(await b.line(), { id })
  return { b, conn }
}

it('bridge answers realtime with its id and relays notes and events', async t => {
  const s = await server(t)
  const { b, conn } = await session(t, s)
  b.send({ method: 'audio', session: 's1', data: 'AAEC' })
  assert.deepEqual(await conn.json(), { realtimeInput: { audio: { mimeType: 'audio/pcm;rate=16000', data: 'AAEC' } } })
  b.send({ method: 'frame', session: 's1', data: '/9j/', observation: '1.0.1' })
  assert.equal((await conn.json()).realtimeInput.video.data, '/9j/')
  conn.send({ toolCall: { functionCalls: [{ id: 'c1', name: 'scroll', args: { direction: 'down' } }] } })
  assert.deepEqual(await b.line(), { event: 'realtime', session: 's1', kind: 'call', call: 'c1', name: 'scroll', arguments: { direction: 'down' } })
  b.send({ method: 'result', session: 's1', call: 'c1', name: 'scroll', output: '好' })
  assert.deepEqual(await conn.json(), { toolResponse: { functionResponses: [{ id: 'c1', name: 'scroll', response: { output: '好' } }] } })
  b.send({ method: 'result', session: 's1', call: 'c2', name: 'scroll', error: '失败' })
  assert.equal((await conn.json()).toolResponse.functionResponses[0].response.error, '失败')
  conn.send({ serverContent: { outputTranscription: { text: '好的' } } })
  assert.deepEqual(await b.line(), { event: 'realtime', session: 's1', kind: 'reply', text: '好的' })
  // Notes never produce a line: unknown session, malformed and well formed ones alike.
  b.send({ method: 'audio', session: 'other', data: 'AAEC' })
  b.send({ method: 'result', session: 'other', call: 'c', name: 'n', output: 'x' })
  b.send({ method: 'hangup', session: 'other' })
  b.send({ method: 'frame', session: 's1' })
  b.send({ method: 'result', session: 's1' })
  await b.quiet()
  b.send({ id: 'p', method: 'sessions' })
  assert.equal((await b.line()).id, 'p')
})
it('bridge answers a failing realtime request with the error', async t => {
  const b = bridge(t)
  b.send({ id: 'e1', method: 'realtime', session: 's1', provider: 'openai', key: '', rate: 16000, instructions: 'x', tools: [] })
  assert.deepEqual(await b.line(), { id: 'e1', error: '请填写 API 密钥' })
  b.send({ method: 'audio', session: 's1', data: 'AA==' })
  await b.quiet()
})
it('bridge hangup closes the socket and no closed line follows', async t => {
  const s = await server(t)
  const { b, conn } = await session(t, s)
  b.send({ method: 'hangup', session: 's1' })
  assert.equal((await conn.closed).code, 1005)
  await b.quiet()
  b.send({ method: 'audio', session: 's1', data: 'AAEC' })
  await b.quiet()
})
it('bridge closes the socket when stdin closes', async t => {
  const s = await server(t)
  const { b, conn } = await session(t, s)
  b.child.stdin.end()
  const [code] = await once(b.child, 'exit')
  assert.equal(code, 0)
  await conn.closed
})
it('bridge closes the previous session silently when a new one opens', async t => {
  const s = await server(t)
  const { b, conn } = await session(t, s)
  b.send({ id: 'r2', method: 'realtime', session: 's2', provider: 'gemini', key: KEY, rate: 16000, baseUrl: s.url, instructions: 'x', tools: [] })
  const second = await s.next()
  await second.json()
  second.send({ setupComplete: {} })
  assert.deepEqual(await b.line(), { id: 'r2' })
  await conn.closed
  b.send({ method: 'audio', session: 's1', data: 'AAEC' })
  b.send({ method: 'audio', session: 's2', data: 'BBEC' })
  assert.equal((await second.json()).realtimeInput.audio.data, 'BBEC')
  await b.quiet()
})
