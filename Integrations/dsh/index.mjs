// SPDX-License-Identifier: GPL-3.0-only
import { basename } from 'node:path'
import { listen } from './socket.mjs'

export const inject = ['agents', 'sessionController']

function pending(agent) {
  return [...agent.inbox.nextTurn, ...agent.inbox.nextStep]
}

// Never infer the destination from the currently focused window. Serialize mutations so
// a cancellation racing admission cannot miss a newly queued message.
export function sessionCommands(ctx) {
  const owned = new Map()
  const controller = ctx.sessionController
  let tail = Promise.resolve()
  async function execute({ method, sessionId, id, text, mode, parent }) {
    for (const [key, job] of owned) {
      if (ctx.agents.get(key) !== job.agent) owned.delete(key)
    }
    if (method === 'list') {
      return ctx.agents.list().filter(a => !a.parentAgent).map(a => ({
        sessionId: a.session.id, running: a.status === 'running',
        title: basename(a.session.header?.cwd || '')
      }))
    }
    const agent = ctx.agents.get(sessionId)
    if (!agent || agent.parentAgent || agent.session.id !== sessionId) throw Error('会话已关闭，请重新绑定')
    const run = owned.get(sessionId)
    if (method === 'send') {
      if (!['start', 'steer', 'queue'].includes(mode) || typeof text !== 'string' || !text.trim()
          || typeof id !== 'string' || !/^[a-f0-9-]{36}$/i.test(id)) throw Error('无效的指令')
      if (mode === 'start' && (agent.status === 'running' || pending(agent).length)) {
        throw Error('目标会话正忙，请在原窗口确认任务状态')
      }
      if (mode !== 'start' && (!run || run.agent !== agent || agent.status !== 'running' || !run.ids.has(parent))) {
        throw Error('此任务已不接受改口或排队')
      }
      const current = mode === 'start' ? { agent, ids: new Set(), start: agent.session.snapshotEvents().length } : run
      const receipt = await controller.prompt({
        sessionId, requestId: id, mode: mode === 'steer' ? 'steer' : 'queue', content: [{ type: 'text', text }]
      }, AbortSignal.timeout(7000))
      if (!receipt.accepted) throw Error('宿主拒绝了指令')
      current.ids.add(id)
      owned.set(sessionId, current)
      return { accepted: true }
    }
    if (!run || run.agent !== agent || !run.ids.has(id)) throw Error('请求不属于当前绑定')
    const events = agent.session.snapshotEvents().slice(run.start)
    const mine = m => run.ids.has(m.source?.rpcId)
    const messages = events.filter(e => e.type === 'user/message' && e.data.source?.kind === 'user')
    const ownPending = pending(agent).filter(mine)
    if (method === 'stop') {
      let removed = 0
      for (const item of ownPending) {
        const receipt = await controller.updateQueue({ sessionId, itemId: item.id, action: { kind: 'remove' } })
        if (receipt.accepted) removed++
      }
      const latest = agent.session.snapshotEvents().slice(run.start).findLast(e => e.type === 'user/message' && e.data.source?.kind === 'user')
      const accepted = agent.status === 'running' && (!latest || mine(latest.data))
        ? !!(await controller.cancel({ sessionId })).accepted : false
      owned.delete(sessionId)
      return { accepted, removed, pending: pending(agent).filter(mine).length }
    }
    if (method !== 'poll') throw Error('Unknown command')
    if (messages.some(e => !mine(e.data))) {
      owned.delete(sessionId)
      throw Error('原窗口已接手，已停止跟随')
    }
    if (agent.status === 'running' || ownPending.length) return { running: true }
    owned.delete(sessionId)
    const reply = messages.length ? events.filter(e => e.type === 'assistant/message')
      .flatMap(e => e.data.message?.content || e.data.content || []).filter(b => b.type === 'text').map(b => b.text).join('\n') : ''
    return { running: false, reply, status: events.findLast(e => e.type === 'turn/end')?.data?.reason }
  }
  return message => {
    const result = tail.then(() => execute(message))
    tail = result.catch(() => {})
    return result
  }
}

export function apply(ctx) {
  ctx.effect(() => {
    const socket = listen('dsh', sessionCommands(ctx))
    return () => socket.close()
  })
}
