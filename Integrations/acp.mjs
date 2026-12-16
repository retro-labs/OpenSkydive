// SPDX-License-Identifier: GPL-3.0-only
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { isAbsolute } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'

export const profiles = {
  dsh: ['dsh', '--profile', 'acp'], trae: ['traecli', 'acp', 'serve'], qoder: ['qoder', '--acp']
}
export class ACP {
  pending = new Map()
  serial = 0
  constructor(command, cwd) {
    if (!isAbsolute(cwd)) throw Error('请选择本地工作目录')
    this.cwd = cwd
    const [exe, ...args] = command
    this.child = spawn(exe, args, { cwd, stdio: ['pipe','pipe','ignore'] })
    this.child.once('error', e => this.close(Error(`无法启动 ${exe} (${e.code})`)))
    this.child.stdin.on('error', () => this.close())
    this.child.once('exit', () => this.close())
    createInterface({ input: this.child.stdout }).on('line', line => {
      try { this.receive(JSON.parse(line)) } catch { this.close(Error('无效的 ACP 响应')) }
    })
  }
  receive({ id, method, params, error, result }) {
    if (method) {
      if (method === 'session/update' && params.sessionId === this.sessionId && this.active) {
        const { sessionUpdate, content } = params.update
        if (sessionUpdate === 'agent_message_chunk' && content.type === 'text') {
          this.active.text += content.text
          if (this.active.text.length > 2_000_000) this.close(Error('ACP 回复过长'))
        }
      }
      if (id != null) {
        if (method === 'session/request_permission') {
          this.write({id, result:{outcome:{outcome:'cancelled'}}})
          if (this.active) this.active.denied = true
        } else this.write({id, error:{code:-32601,message:'Unsupported client request'}})
      }
      return
    }
    const task = this.pending.get(id)
    if (!task) return
    this.pending.delete(id)
    clearTimeout(task.timer)
    if (error) task.reject(Error(error.code === -32000 && /authentication/i.test(error.message)
      ? '客户端要求身份验证，请在终端完成登录后重新连接 (ACP -32000)'
      : `ACP ${error.code}: ${String(error.message).slice(0,230)}`))
    else task.resolve(result)
  }
  write(message) {
    if (this.closed) throw Error('ACP 已断开，请重新连接')
    this.child.stdin.write(JSON.stringify({jsonrpc:'2.0',...message})+'\n')
  }
  request(method, params, timeout = 25_000) {
    return new Promise((resolve, reject) => {
      const id = ++this.serial
      this.write({id,method,params})
      const timer = setTimeout(() => this.close(Error(`ACP ${method} 超时`)), timeout)
      this.pending.set(id,{resolve,reject,timer})
    })
  }
  async initialize() {
    const hello = await this.request('initialize', {protocolVersion:1,clientCapabilities:{},clientInfo:{name:'openskydive',version:'0.2.0'}})
    if (hello.protocolVersion !== 1) throw Error('当前仅支持 ACP v1')
    this.images = hello.agentCapabilities?.promptCapabilities?.image === true
    return hello
  }
  async connect() {
    await this.initialize()
    const result = await this.request('session/new',{cwd:this.cwd,mcpServers:[]})
    if (!result.sessionId) throw Error('未取得 ACP 会话 ID')
    this.sessionId = result.sessionId
    return {sessionId:this.sessionId, images:this.images}
  }
  async send({text,image}) {
    if (this.active || !this.sessionId) throw Error('会话不可用或忙碌')
    const prompt = [{type:'text',text}]
    if (image && !this.images) throw Error('这个客户端不支持图片')
    if (image) prompt.push({type:'image',data:image,mimeType:'image/jpeg'})
    const turn = this.active = {text:''}
    try {
      turn.result = this.request('session/prompt',{sessionId:this.sessionId,prompt},600_000)
      const end = await turn.result
      if (end.stopReason !== 'end_turn') throw Error(`ACP · ${end.stopReason}`)
      if (turn.denied) turn.text += '\n[此客户端没有授予工具所请求的权限]'
      if (!turn.text.trim()) throw Error('该轮已结束，没有文字回复')
      return turn.text
    } finally { this.active = undefined }
  }
  async stop() {
    const turn = this.active
    if (!turn) return '本地已停止，当前无活动轮次'
    this.write({method:'session/cancel',params:{sessionId:this.sessionId}})
    const end = await Promise.race([turn.result.catch(() => null),sleep(3000,null,{ref:false})])
    if (end?.stopReason === 'cancelled') return 'ACP 已确认取消'
    this.close()
    return '未收到取消回执，已断开 ACP，需重新连接'
  }
  close(error = Error('ACP 已断开，请重新连接')) {
    if (this.closed) return
    this.closed = true
    for (const job of this.pending.values()) { clearTimeout(job.timer); job.reject(error) }
    this.pending.clear()
    this.child.stdin.end()
    if (this.child.exitCode == null && this.child.pid) {
      this.child.kill('SIGTERM')
      setTimeout(() => { if (this.child.exitCode == null && !this.child.signalCode) this.child.kill('SIGKILL') },1500).unref()
    }
  }
}
