// SPDX-License-Identifier: GPL-3.0-only
import { randomUUID } from 'node:crypto'
import { setTimeout as sleep } from 'node:timers/promises'
import { ACP, profiles } from './acp.mjs'
import { WorkBuddy } from './workbuddy.mjs'
import { rpc, hosts } from './dsh/socket.mjs'

export async function sessions() {
  const lists = await Promise.all(hosts('dsh').map(async host => {
    try { return (await rpc(host,{method:'list'},1800)).map(item => ({...item,host})) }
    catch { return [] }
  }))
  return lists.flat()
}
export class LiveSession {
  constructor({host,sessionId}) {
    if (!host?.startsWith('dsh-')) throw Error('请选择 DSH 实例')
    this.host = host
    this.sessionId = sessionId
  }
  async connect() {
    const items = await rpc(this.host,{method:'list'})
    if (!items.some(item => item.sessionId === this.sessionId)) throw Error('绑定已失效')
    return {sessionId:this.sessionId, images:false}
  }
  call(method, args = {}) {
    return rpc(this.host,{method,sessionId:this.sessionId,id:this.id,...args})
  }
  async send({text,id},signal) {
    this.id = id
    this.admission = this.call('send',{text,mode:'start'})
    await this.admission
    while (!signal.aborted) {
      await sleep(300,undefined,{signal})
      const state = await this.call('poll')
      if (!state.running) {
        if (state.status?.kind === 'error') throw Error('DSH 任务失败，请检查原窗口中的模型和账号')
        return state.reply || '该轮已结束，请在原对话查看结果'
      }
    }
    throw Error('已停止')
  }
  async revise(mode,text) {
    const admission = this.admission
    await admission
    if (admission !== this.admission) throw Error('会话已改变')
    return this.call('send',{mode,text,id:randomUUID(),parent:this.id})
  }
  async stop() {
    await this.admission
    const result = await this.call('stop')
    return `宿主${result.accepted ? '接受取消' : '未确认取消'} · 本应用移除 ${result.removed} 条，剩余 ${result.pending} 条`
  }
  close() {}
}
export function makeClient(p) {
  if (p.kind === 'live') return new LiveSession(p)
  if (p.kind === 'workbuddy') return new WorkBuddy(p.token)
  if (!Object.hasOwn(profiles,p.kind)) throw Error('Unknown client')
  return new ACP(profiles[p.kind], p.cwd)
}
