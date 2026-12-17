// SPDX-License-Identifier: GPL-3.0-only
import { createInterface } from 'node:readline'
import { randomUUID } from 'node:crypto'
import { makeClient, sessions } from './clients.mjs'
import { listen } from './dsh/socket.mjs'
import { open as openRealtime } from './realtime.mjs'

const emit = value => process.stdout.write(JSON.stringify(value) + '\n')
const callbacks = new Map()
// A write returning false already queued that line. Resume the FIFO only after drain.
process.stdout.on('drain', () => realtime?.live?.drain())
let client, binding, active, desktop, connecting, stopping, realtime
function forward(command) {
  if (callbacks.size >= 8) throw Error('Desktop busy')
  const id = randomUUID()
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => { callbacks.delete(id); reject(Error('Desktop timeout')) }, 6000)
    callbacks.set(id, result => {
      clearTimeout(timer)
      if (result.error) reject(Error(result.error))
      else resolve(result)
    })
    emit({ ...command, event:'desktop', id })
  })
}
async function stop() {
  if (stopping) return stopping
  if (!active) return '当前无活动请求'
  const current = active
  current.abort()
  stopping = Promise.resolve().then(() => client.stop()).finally(() => { stopping = undefined })
  return stopping
}
// Ends a realtime session whether it is still connecting (queued, loading) or open.
function hangup(entry) {
  entry?.abort.abort()
  entry?.live?.close()
}
// Notes have no id and are never answered, not even on failure.
const notes = new Set(['task', 'audio', 'frame', 'result', 'played', 'hangup'])
function note(p) {
  if (p.session !== realtime?.session) return
  const live = realtime.live
  switch (p.method) {
    case 'task': live?.task?.(p); break
    case 'audio': live?.audio(p.data); break
    case 'frame': live?.frame(p.data, p.observation); break
    case 'played': live?.played(p.samples, p.interrupt); break
    case 'result': live?.result(p); break
    case 'hangup': hangup(realtime); realtime = undefined; break
  }
}
async function handle(p) {
  switch (p.method) {
    case 'realtime': {
      hangup(realtime)
      const session = p.session
      const entry = {session, abort:new AbortController()}
      realtime = entry
      try {
        entry.live = await openRealtime(p, event => emit({event:'realtime', session, ...event}), {
          signal:entry.abort.signal
        })
      } catch (error) { if (realtime === entry) realtime = undefined; throw error }
      return {}
    }
    case 'sessions': return {sessions: await sessions()}
    case 'desktop':
      if (!desktop) desktop = listen('desktop', p => p.tool === 'ping' ? {ok:true} : forward(p))
      try { await desktop.ready } catch (error) {
        desktop.close(); desktop = undefined
        throw Error(`无法开启本机共享通道 (${error.code})`)
      }
      return {host:desktop.name}
    case 'connect': {
      if (active || connecting || stopping) throw Error('请等待上一条请求结束')
      connecting = true
      let candidate
      try {
        candidate = makeClient(p)
        const info = await candidate.connect()
        client?.close()
        client = candidate
        binding = randomUUID()
        return {...info,binding}
      } catch (error) { candidate?.close(); throw error }
      finally { connecting = false }
    }
    case 'disconnect':
      if (active || stopping) await stop()
      client?.close(); client = binding = null
      return {}
  }
  if (!client || binding !== p.binding || connecting) throw Error('会话绑定已失效')
  if (p.method === 'stop') return {text:await stop()}
  if (p.method === 'steer' || p.method === 'queue') {
    if (!active || stopping || !client.revise) throw Error('当前无法更改任务')
    await client.revise(p.method,p.text)
    return {text:p.method === 'steer' ? '宿主接受改口' : '已加入宿主队列'}
  }
  if (p.method !== 'send' || active || stopping) throw Error('会话忙碌或命令无效')
  const controller = active = new AbortController()
  try { return {text:await client.send(p, controller.signal)} }
  finally { if (active === controller) active = null }
}
const lines = createInterface({input:process.stdin})
lines.on('line', async line => {
  let p
  try {
    p = JSON.parse(line)
    if (p.method === 'answer') {
      callbacks.get(p.id)?.(p); callbacks.delete(p.id); return
    }
    if (notes.has(p.method)) {
      try { note(p) } catch {}
      return
    }
    const response = await handle(p)
    emit({ id:p.id, ...response })
  } catch (error) { emit({id:p?.id,error:String(error.message).slice(0,300)}) }
})
let exiting = false
async function shutdown() {
  if (exiting) return
  exiting = true
  desktop?.close()
  hangup(realtime)
  try { await stop() } catch {}
  client?.close()
  process.exit(0)
}
lines.on('close', shutdown)
process.once('SIGTERM', shutdown)
