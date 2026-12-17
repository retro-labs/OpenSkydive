// SPDX-License-Identifier: GPL-3.0-only
import test from 'node:test'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { open } from '../../Integrations/realtime.mjs'
import { listen } from './fixtures/ws-server.mjs'

const it = (name, fn) => test(name, { timeout: 10_000 }, fn)
const REAL = 'ws://127.0.0.1:8006'
const PREPARE = { type: 'prepare', system_prompt: '你是屏幕助手', config: { length_penalty: 1.1 }, max_slice_nums: 0 }

const setup = (extra = {}) => ({ provider: 'comni', key: '', rate: 16000, instructions: '你是屏幕助手', tools: [], ...extra })
async function server(t) {
  const s = await listen()
  t.after(() => s.close())
  return s
}
// The real address of Comni goes to the stand-in server; every address asked for is recorded.
function redirect(s, seen = []) {
  return class extends WebSocket {
    constructor(url, options) {
      seen.push({ url, options })
      super(url.replace(REAL, `ws://127.0.0.1:${s.port}`), options)
    }
  }
}
function events(t) {
  const queue = [], waiters = []
  return {
    emit(event) { const waiter = waiters.shift(); if (waiter) waiter(event); else queue.push(event) },
    take: () => queue.length ? Promise.resolve(queue.shift()) : new Promise(resolve => waiters.push(resolve)),
    async quiet(ms = 100) { await sleep(ms); assert.deepEqual(queue, []) }
  }
}
async function silent(conn, ms = 100) { await sleep(ms); assert.equal(conn.messages.length, 0) }

// Comni as the gateway behaves: queued, queue_done, then prepare answered by prepared.
async function session(t, extra = {}, options = {}) {
  const s = await server(t), ev = events(t), seen = []
  const pending = open(setup(extra), ev.emit, { WebSocket: redirect(s, seen), ...options })
  const conn = await s.next()
  conn.send({ type: 'queue_done' })
  assert.deepEqual(await conn.json(), PREPARE)
  conn.send({ type: 'prepared', prompt_length: 12 })
  const live = await pending
  t.after(() => live.close())
  return { s, ev, conn, live, seen }
}

// Base64 of n PCM16 samples of one value; its Float32 counterpart is value / 32768.
const pcm = (n, value) => Buffer.from(new Int16Array(n).fill(value).buffer).toString('base64')
const second = marker => pcm(16000, marker * 1000)
const floats = values => { const b = Buffer.alloc(values.length * 4); values.forEach((v, i) => b.writeFloatLE(v, i * 4)); return b.toString('base64') }
const unfloat = data => { const b = Buffer.from(data, 'base64'); return Array.from({ length: b.length / 4 }, (_, i) => b.readFloatLE(i * 4)) }
const marker = chunk => {
  const b = Buffer.from(chunk.audio_base64, 'base64')
  assert.equal(b.length, 64000)
  return Math.round(b.readFloatLE(0) * 32768 / 1000)
}
const JPEG = '/9j/AAAA', JPEG2 = '/9j/BBBB'

it('connects to the fixed local address only, queues, then prepares and resolves after prepared', async t => {
  const s = await server(t), ev = events(t), seen = []
  let ready = false
  // A key, if one slips through, is neither sent nor used.
  const pending = open(setup({ key: 'sk-never-sent' }), ev.emit, { WebSocket: redirect(s, seen) }).then(live => { ready = true; return live })
  const conn = await s.next()
  assert.equal(seen.length, 1)
  assert.match(seen[0].url, /^ws:\/\/127\.0\.0\.1:8006\/ws\/duplex\/omni_[a-z0-9]+$/)
  assert.deepEqual(seen[0].options, { headers: {} })
  assert.equal(conn.url, new URL(seen[0].url).pathname)
  assert.equal(conn.headers.authorization, undefined)
  await silent(conn)
  conn.send({ type: 'queued', position: 2, estimated_wait_s: 9, ticket_id: 'T', queue_length: 3 })
  conn.send({ type: 'queue_update', position: 1, estimated_wait_s: 4, queue_length: 3 })
  await silent(conn)
  assert.equal(ready, false)
  conn.send({ type: 'queue_done' })
  const prepare = await conn.json()
  assert.deepEqual(prepare, PREPARE)
  assert.ok(!JSON.stringify([conn.headers, prepare]).includes('sk-never-sent'))
  await sleep(100)
  assert.equal(ready, false, 'open resolved before prepared')
  conn.send({ type: 'prepared', prompt_length: 5 })
  const live = await pending
  live.close()
  await ev.quiet()
})
it('a gateway that queues for longer than the connect limit still gets its worker', async t => {
  const s = await server(t), ev = events(t)
  const pending = open(setup(), ev.emit, { WebSocket: redirect(s), timeout: 50, queueTimeout: 2000 })
  const conn = await s.next()
  conn.send({ type: 'queued', position: 1, estimated_wait_s: 1, ticket_id: 'T', queue_length: 1 })
  await sleep(300)
  conn.send({ type: 'queue_done' })
  assert.deepEqual(await conn.json(), PREPARE)
  conn.send({ type: 'prepared' })
  const live = await pending
  live.close()
})
it('waiting past the queue limit rejects naming the position and closes the socket', async t => {
  const s = await server(t), ev = events(t)
  const pending = open(setup(), ev.emit, { WebSocket: redirect(s), queueTimeout: 150 })
  const conn = await s.next()
  conn.send({ type: 'queued', position: 3, estimated_wait_s: 90, ticket_id: 'T', queue_length: 5 })
  await assert.rejects(pending, error => error.message === '无法连接 Comni，请确认本机 Comni 服务已启动 · 等待本机 Comni 超时（排队第 3 位）')
  await conn.closed
})
it('a worker that never prepares times out without a queue position', async t => {
  const s = await server(t), ev = events(t)
  const pending = open(setup(), ev.emit, { WebSocket: redirect(s), queueTimeout: 150 })
  const conn = await s.next()
  conn.send({ type: 'queue_done' })
  await conn.json()
  await assert.rejects(pending, error => error.message === '无法连接 Comni，请确认本机 Comni 服务已启动 · 等待本机 Comni 超时')
  await conn.closed
})
it('an error or a close before prepared rejects with the reason and closes the socket', async t => {
  const s = await server(t), ev = events(t)
  const first = open(setup(), ev.emit, { WebSocket: redirect(s) })
  const one = await s.next()
  one.send({ type: 'queue_done' })
  await one.json()
  one.send({ type: 'error', error: 'Prepare failed: model busy' })
  await assert.rejects(first, error => error.message === '无法连接 Comni，请确认本机 Comni 服务已启动 · Prepare failed: model busy')
  await one.closed
  const second = open(setup(), ev.emit, { WebSocket: redirect(s) })
  const two = await s.next()
  two.close(1013, 'Queue full')
  await assert.rejects(second, error => error.message.endsWith(' · Queue full'))
})
it('a request naming an address, model, tools or another rate opens nothing', async () => {
  let sockets = 0
  const WebSocket = class { constructor() { sockets++ } }
  const refused = [
    [{ baseUrl: 'ws://10.0.0.8:8006' }, /本机服务/],
    [{ baseUrl: 'http://127.0.0.1:9999' }, /本机服务/],
    [{ model: 'other' }, /本机服务/],
    [{ rate: 24000 }, /16000/],
    [{ rate: undefined }, /16000/],
    [{ tools: [{ name: 'scroll', description: '滚动' }] }, /工具/]
  ]
  for (const [extra, message] of refused) await assert.rejects(open(setup(extra), () => {}, { WebSocket }), message)
  assert.equal(sockets, 0)
})

it('aborting while queued closes the socket, rejects as cancelled and leaves nothing behind', async t => {
  const s = await server(t), ev = events(t)
  const controller = new AbortController()
  const pending = open(setup(), ev.emit, { WebSocket: redirect(s), signal: controller.signal })
  const conn = await s.next()
  conn.send({ type: 'queued', position: 2, estimated_wait_s: 9, ticket_id: 'T', queue_length: 2 })
  await sleep(50)
  controller.abort()
  await assert.rejects(pending, /实时会话已取消/)
  await conn.closed
  await ev.quiet()
})
it('aborting before the socket is open closes it, and an aborted signal opens none', async t => {
  const closes = []
  let sockets = 0
  const WebSocket = class {
    constructor() { sockets++; this.listeners = {} }
    addEventListener(name, listener) { this.listeners[name] = listener }
    close() { closes.push(this); queueMicrotask(() => this.listeners.close?.({ code: 1006, reason: '' })) }
  }
  const controller = new AbortController()
  const pending = open(setup(), () => {}, { WebSocket, signal: controller.signal })
  controller.abort()
  await assert.rejects(pending, /实时会话已取消/)
  assert.equal(new Set(closes).size, 1)
  await assert.rejects(open(setup(), () => {}, { WebSocket, signal: controller.signal }), /实时会话已取消/)
  assert.equal(sockets, 1)
})
it('aborting after the session opened leaves it running', async t => {
  const controller = new AbortController()
  const { conn, live, ev } = await session(t, {}, { signal: controller.signal })
  controller.abort()
  live.frame(JPEG)
  live.audio(second(1))
  assert.equal(marker(await conn.json()), 1)
  await ev.quiet()
})

it('voice is held until a frame arrives, the freshest two seconds go first and each carries the latest frame', async t => {
  const { conn, live } = await session(t)
  for (const m of [1, 2, 3]) live.audio(second(m))
  await silent(conn)
  live.frame(JPEG)
  const first = await conn.json(), next = await conn.json()
  assert.deepEqual(Object.keys(first), ['type', 'audio_base64', 'frame_base64_list'])
  assert.equal(first.type, 'audio_chunk')
  assert.deepEqual([marker(first), marker(next)], [2, 3])
  assert.deepEqual([first.frame_base64_list, next.frame_base64_list], [[JPEG], [JPEG]])
  conn.send({ type: 'result', is_listen: true })
  conn.send({ type: 'result', is_listen: true })
  await sleep(50)
  // The same frame goes along with the next second; a newer frame replaces it.
  live.audio(second(4))
  assert.deepEqual(await conn.json().then(m => [marker(m), m.frame_base64_list]), [4, [JPEG]])
  live.frame(JPEG2)
  await silent(conn)
  live.audio(second(5))
  assert.deepEqual(await conn.json().then(m => [marker(m), m.frame_base64_list]), [5, [JPEG2]])
})
it('voice is cut into exact seconds of Float32 whatever the size of each piece', async t => {
  const { conn, live } = await session(t)
  live.frame(JPEG)
  live.audio(pcm(11200, 8192))
  await silent(conn)
  // A stray odd byte at the end of a piece is not a sample.
  const odd = Buffer.concat([Buffer.from(pcm(9600, 8192), 'base64'), Buffer.from([7])]).toString('base64')
  live.audio(odd)
  const one = Buffer.from((await conn.json()).audio_base64, 'base64')
  assert.equal(one.length, 64000)
  assert.equal(one.readFloatLE(0), 0.25)
  assert.equal(one.readFloatLE(4 * 15999), 0.25)
  await silent(conn)
  live.audio(pcm(11200, -16384))
  const two = Buffer.from((await conn.json()).audio_base64, 'base64')
  assert.equal(two.readFloatLE(4 * 4799), 0.25)
  assert.equal(two.readFloatLE(4 * 4800), -0.5)
  assert.equal(two.readFloatLE(4 * 15999), -0.5)
})
it('no more than two seconds are in flight, the newest wait and stale ones are dropped', async t => {
  const { conn, live } = await session(t)
  live.frame(JPEG)
  for (const m of [1, 2, 3, 4, 5, 6]) live.audio(second(m))
  assert.deepEqual([marker(await conn.json()), marker(await conn.json())], [1, 2])
  await silent(conn)
  conn.send({ type: 'result', is_listen: true })
  assert.equal(marker(await conn.json()), 5)
  await silent(conn)
  // An error stands for the answer to a chunk too.
  conn.send({ type: 'error', error: 'Worker is paused' })
  assert.equal(marker(await conn.json()), 6)
  await silent(conn)
})
it('a chunk that was never answered stops counting as in flight after a while', async t => {
  t.mock.timers.enable({ apis: ['Date'], now: 1_000_000 })
  const { conn, live } = await session(t)
  live.frame(JPEG)
  live.audio(second(1)); live.audio(second(2)); live.audio(second(3))
  assert.deepEqual([marker(await conn.json()), marker(await conn.json())], [1, 2])
  live.audio(second(4))
  await silent(conn)
  t.mock.timers.tick(16_000)
  live.audio(second(5))
  assert.deepEqual([marker(await conn.json()), marker(await conn.json())], [4, 5])
})

it('turns carry the accumulated text, only listening ends them, and speech is played in order', async t => {
  const { conn, ev } = await session(t)
  conn.send({ type: 'result', is_listen: true, text: '', end_of_turn: false })
  conn.send({ type: 'result', is_listen: false, text: '这是', end_of_turn: true, audio_data: floats([0.25, -0.5]) })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '这是' })
  assert.deepEqual(await ev.take(), { kind: 'playback', data: floats([0.25, -0.5]) })
  conn.send({ type: 'result', is_listen: false, text: '表格', end_of_turn: true })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '这是表格' })
  conn.send({ type: 'audio_only', audio_data: floats([0.125]) })
  assert.deepEqual(await ev.take(), { kind: 'playback', data: floats([0.125]) })
  // Audio of a listening result is not speech.
  conn.send({ type: 'result', is_listen: true, text: '', audio_data: floats([0.5]) })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  conn.send({ type: 'result', is_listen: false, text: '好', end_of_turn: false })
  assert.deepEqual(await ev.take(), { kind: 'reply', text: '好' })
  conn.send({ type: 'result', is_listen: true })
  assert.deepEqual(await ev.take(), { kind: 'turn' })
  conn.send({ type: 'result', is_listen: true })
  await ev.quiet()
})
it('playback is whole Float32 samples within range, and silence or garbage is not sent', async t => {
  const { conn, ev } = await session(t)
  const odd = Buffer.concat([Buffer.from(floats([0.5, -0.5]), 'base64'), Buffer.from([1, 2, 3])]).toString('base64')
  conn.send({ type: 'audio_only', audio_data: odd })
  assert.deepEqual(await ev.take(), { kind: 'playback', data: floats([0.5, -0.5]) })
  conn.send({ type: 'audio_only', audio_data: floats([NaN, Infinity, -Infinity, 2.5, -3, 1, -1, 0.75]) })
  const clamped = (await ev.take()).data
  assert.deepEqual(unfloat(clamped), [0, 1, -1, 1, -1, 1, -1, 0.75])
  assert.match(clamped, /^[A-Za-z0-9+/]+={0,2}$/)
  for (const audio_data of ['', Buffer.from([1, 2, 3]).toString('base64'), undefined, null, 7]) conn.send({ type: 'audio_only', audio_data })
  conn.send({ type: 'result', is_listen: false, text: '', audio_data: '' })
  await ev.quiet()
})
it('a blocked pipe resumes in order, including speech after the text ended', async t => {
  const s = await server(t), heard = []
  let full = true
  const turn = Promise.withResolvers()
  const opening = open(setup(), e => {
    heard.push(e)
    if (e.kind === 'turn') turn.resolve()
    return !full
  }, { WebSocket: redirect(s) })
  const conn = await s.next()
  conn.send({ type: 'queue_done' })
  await conn.json()
  conn.send({ type: 'prepared' })
  const live = await opening
  t.after(() => live.close())
  conn.send({ type: 'audio_only', audio_data: floats([0.5]) })
  conn.send({ type: 'audio_only', audio_data: floats([0.25]) })
  conn.send({ type: 'result', is_listen: false, text: '字' })
  conn.send({ type: 'result', is_listen: true })
  await turn.promise
  assert.deepEqual(heard.map(e => e.kind), ['playback', 'reply', 'turn'])
  full = false
  live.drain()
  assert.deepEqual(heard.filter(e => e.kind === 'playback').map(e => unfloat(e.data)), [[0.5], [0.25]])
})
it('native credits pace large bursts without losing samples and a cut discards only the tail', async t => {
  const { conn, live, ev } = await session(t)
  const samples = Buffer.alloc(4 * 24000 * 4)
  samples.writeFloatLE(0.5, 3 * 24000 * 4)
  conn.send({ type: 'audio_only', audio_data: samples.toString('base64') })
  for (let i = 0; i < 3; i++) assert.equal(Buffer.from((await ev.take()).data, 'base64').length, 96000)
  live.played(72001, false)
  await ev.quiet()
  live.played(1, false)
  assert.deepEqual(unfloat((await ev.take()).data), [0.5])
  live.played(72000, true)
  conn.send({ type: 'audio_only', audio_data: floats([0.75]) })
  assert.deepEqual(unfloat((await ev.take()).data), [0.75])
})
it('a permanently stalled output ends explicitly rather than skipping words', async t => {
  const { conn, ev } = await session(t)
  const data = Buffer.alloc(96000).toString('base64')
  for (let i = 0; i < 9; i++) conn.send({ type: 'audio_only', audio_data: data })
  for (let i = 0; i < 3; i++) assert.equal((await ev.take()).kind, 'playback')
  assert.match((await ev.take()).error, /输出积压/)
  await conn.closed
})
it('timings distinguish total worker time from generation and count skipped input', async t => {
  const { conn, live, ev } = await session(t)
  for (const m of [1, 2, 3]) live.audio(second(m))
  live.frame(JPEG)
  await conn.json()
  conn.send({ type: 'result', is_listen: true, wall_clock_ms: 421.7, cost_all_ms: 202.1, vision_tokens: 64 })
  assert.deepEqual(await ev.take(), { kind: 'timing', wallMs: 422, decodeMs: 202, visionTokens: 64, droppedInput: 1 })
})
it('a full context ends the session with an error and stops sending', async t => {
  const { conn, live, ev } = await session(t)
  live.frame(JPEG)
  conn.send({ type: 'result', is_listen: true, kv_cache_length: 8000 })
  await ev.quiet()
  conn.send({ type: 'result', is_listen: true, kv_cache_length: 8192 })
  assert.deepEqual(await ev.take(), { kind: 'closed', error: 'Comni 已断开 · 上下文已满，请重新开始' })
  await conn.closed
  live.audio(second(1))
  await ev.quiet()
})
it('the end of the session is reported once: normal close without error, a failure with its reason', async t => {
  const normal = await session(t)
  normal.conn.close(1000, '')
  assert.deepEqual(await normal.ev.take(), { kind: 'closed' })
  const failing = await session(t)
  failing.conn.send({ type: 'error', error: 'worker crashed' })
  failing.conn.close(1011, '')
  assert.deepEqual(await failing.ev.take(), { kind: 'closed', error: 'Comni 已断开 · worker crashed' })
  await failing.ev.quiet()
})
it('close() sends nothing more, says nothing more and closes the socket', async t => {
  const { conn, live, ev } = await session(t)
  live.frame(JPEG)
  live.close()
  live.audio(second(1))
  live.frame(JPEG2)
  conn.send({ type: 'result', is_listen: false, text: '晚了', audio_data: floats([0.5]) })
  conn.send({ type: 'audio_only', audio_data: floats([0.5]) })
  await conn.closed
  assert.equal(conn.messages.length, 0)
  await ev.quiet()
})
it('a result note for the model that has no tools is ignored', async t => {
  const { conn, live, ev } = await session(t)
  live.result({ call: 'c1', name: 'scroll', output: 'x' })
  await silent(conn)
  await ev.quiet()
})

// bridge.mjs as a child process whose Comni address leads to the stand-in server
function bridge(t, s, redirected = true) {
  // --import resolves an ESM specifier, including on Windows drive-letter paths.
  const preload = new URL('./fixtures/comni-redirect.mjs', import.meta.url).href
  const child = spawn(process.execPath, [...redirected ? ['--import', preload] : [], 'Integrations/bridge.mjs'], {
    stdio: ['pipe', 'pipe', 'inherit'], env: { ...process.env, COMNI_TEST_PORT: String(s.port) }
  })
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
const dial = (id, session, extra = {}) => ({ id, method: 'realtime', session, provider: 'comni', key: '', rate: 16000, instructions: '你是屏幕助手', tools: [], ...extra })

it('bridge: hangup while Comni queues closes the socket and answers the request with an error', async t => {
  const s = await server(t), b = bridge(t, s)
  b.send(dial('r1', 's1'))
  const conn = await s.next()
  conn.send({ type: 'queued', position: 4, estimated_wait_s: 30, ticket_id: 'T', queue_length: 4 })
  await sleep(50)
  b.send({ method: 'hangup', session: 's1' })
  await conn.closed
  assert.deepEqual(await b.line(), { id: 'r1', error: '实时会话已取消' })
  await b.quiet()
})
it('bridge: a hangup for another session leaves a connecting one alone', async t => {
  const s = await server(t), b = bridge(t, s)
  b.send(dial('r1', 's1'))
  const conn = await s.next()
  conn.send({ type: 'queue_done' })
  await conn.json()
  b.send({ method: 'hangup', session: 'other' })
  await silent(conn)
  conn.send({ type: 'prepared' })
  assert.deepEqual(await b.line(), { id: 'r1' })
})
it('bridge: a new session replaces one still connecting, whose socket closes and request fails', async t => {
  const s = await server(t), b = bridge(t, s)
  b.send(dial('r1', 's1'))
  const first = await s.next()
  first.send({ type: 'queued', position: 1, estimated_wait_s: 5, ticket_id: 'T', queue_length: 1 })
  await sleep(50)
  b.send(dial('r2', 's2'))
  const later = await s.next()
  await first.closed
  assert.deepEqual(await b.line(), { id: 'r1', error: '实时会话已取消' })
  later.send({ type: 'queue_done' })
  assert.deepEqual(await later.json(), PREPARE)
  later.send({ type: 'prepared' })
  assert.deepEqual(await b.line(), { id: 'r2' })
  // The replaced session is gone for notes; the new one works end to end.
  b.send({ method: 'frame', session: 's1', data: JPEG })
  b.send({ method: 'audio', session: 's1', data: second(1) })
  b.send({ method: 'audio', session: 's2', data: second(1) })
  await silent(later)
  b.send({ method: 'frame', session: 's2', data: JPEG })
  assert.equal((await later.json()).frame_base64_list[0], JPEG)
  later.send({ type: 'result', is_listen: false, text: '你好', audio_data: floats([0.5]) })
  assert.deepEqual(await b.line(), { event: 'realtime', session: 's2', kind: 'reply', text: '你好' })
  assert.deepEqual(await b.line(), { event: 'realtime', session: 's2', kind: 'playback', data: floats([0.5]) })
  later.send({ type: 'result', is_listen: true })
  assert.deepEqual(await b.line(), { event: 'realtime', session: 's2', kind: 'turn' })
  await b.quiet()
})
it('bridge: a four-second burst survives stdout backpressure and waits for actual device credits', async t => {
  const s = await server(t), b = bridge(t, s)
  b.send(dial('r1', 'voice'))
  const conn = await s.next()
  conn.send({ type: 'queue_done' })
  await conn.json()
  conn.send({ type: 'prepared' })
  assert.deepEqual(await b.line(), { id: 'r1' })
  const audio = Buffer.alloc(4 * 96000)
  for (let i = 0; i < 4; i++) audio.writeFloatLE((i + 1) / 4, i * 96000)
  conn.send({ type: 'audio_only', audio_data: audio.toString('base64') })
  const next = async () => Buffer.from((await b.line()).data, 'base64').readFloatLE()
  assert.deepEqual([await next(), await next(), await next()], [0.25, 0.5, 0.75])
  b.send({ method: 'played', session: 'old', samples: 24000, interrupt: false })
  await b.quiet()
  b.send({ method: 'played', session: 'voice', samples: 24000, interrupt: false })
  assert.equal(await next(), 1)
})
it('bridge: closing stdin while Comni queues closes the socket and exits', async t => {
  const s = await server(t), b = bridge(t, s)
  b.send(dial('r1', 's1'))
  const conn = await s.next()
  conn.send({ type: 'queued', position: 1, estimated_wait_s: 5, ticket_id: 'T', queue_length: 1 })
  await sleep(50)
  b.child.stdin.end()
  const [code] = await once(b.child, 'exit')
  assert.equal(code, 0)
  await conn.closed
})
it('bridge: a request naming an address is refused without a connection', async t => {
  const s = await server(t), b = bridge(t, s)
  b.send(dial('r1', 's1', { baseUrl: 'ws://10.0.0.8:8006' }))
  assert.deepEqual(await b.line(), { id: 'r1', error: 'Comni 只连接本机服务，不接受自定义地址或模型' })
  assert.equal(s.connections.length, 0)
})
it('bridge: hangup while a Gemini session connects closes its socket too', async t => {
  const s = await server(t), b = bridge(t, s, false)
  b.send({ id: 'g1', method: 'realtime', session: 's1', provider: 'gemini', key: 'k', rate: 16000, baseUrl: s.url, instructions: 'x', tools: [] })
  const conn = await s.next()
  await conn.json()
  b.send({ method: 'hangup', session: 's1' })
  await conn.closed
  assert.deepEqual(await b.line(), { id: 'g1', error: '实时会话已取消' })
})
