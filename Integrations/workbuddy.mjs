// SPDX-License-Identifier: GPL-3.0-only
import { setTimeout as sleep } from 'node:timers/promises'

export class WorkBuddy {
  constructor(token, http = fetch) {
    if (!token?.trim()) throw Error('请提供 WorkBuddy 的访问令牌')
    this.http = http
    this.token = token.trim()
  }
  async request(path, signal, body) {
    const response = await this.http('https://www.workbuddy.cn/openapi/v2/localassistant' + path, {
      redirect:'error', signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
      headers: {Authorization:`Bearer ${this.token}`, 'Content-Type':'application/json'},
      method:body ? 'POST' : 'GET', body: body ? JSON.stringify(body) : undefined
    })
    if (!response.ok) throw Error(`WorkBuddy HTTP ${response.status}`)
    const json = await response.json()
    if (json.code !== 0 || !json.data) throw Error(`WorkBuddy ${json.code}，请检查授权范围`)
    return json.data
  }
  async connect() {
    if (!(await this.request('',AbortSignal.timeout(15000))).online) throw Error('WorkBuddy 本地助理不在线')
    return {sessionId:'local-assistant',images:false}
  }
  async send({text},signal) {
    const data = await this.request('/message',signal,{content:text,msg_type:'text'})
    if (!data.message_id) throw Error('未收到消息 ID')
    const url = '/message?message_id=' + encodeURIComponent(data.message_id)
    for (let i = 0; i < 120; i++) {
      const {messages} = await this.request(url,signal)
      const newer = messages.filter(m => m.message_id !== data.message_id)
      if (newer.some(m => m.role === 'user')) throw Error('有其他消息进入渠道，请在 WorkBuddy 中核对回复')
      if (newer.some(m => /permission|question/i.test(m.msg_type))) return '请到 WorkBuddy 确认待处理请求'
      const reply = newer.filter(m => m.role === 'assistant' && m.msg_type === 'text')
        .flatMap(m => m.content).filter(c => typeof c === 'string').join('\n')
      if (reply) return reply
      await sleep(1500,undefined,{signal})
    }
    throw Error('回复等待超时，请在 WorkBuddy 中查看进度')
  }
  stop() { return '已停止本地等待，WorkBuddy 可能仍在执行' }
  close() { this.token = '' }
}
