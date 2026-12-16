// SPDX-License-Identifier: GPL-3.0-only
import test from 'node:test'
import {mkdtempSync,rmSync,mkdirSync} from 'node:fs'
import {spawn} from 'node:child_process'
import {createInterface} from 'node:readline'
import {once} from 'node:events'
import assert from 'node:assert/strict'
import {listen} from '../../Integrations/dsh/socket.mjs'

test('MCP negotiation, shared context, annotation bounds and explicit proposals', {timeout:8000}, async t => {
  mkdirSync('.build',{recursive:true})
  const dir = mkdtempSync('.build/mcp-')
  process.env.OPENSKYDIVE_DIR = dir
  const calls = []
  const server = listen('desktop',p => {
    if (p.tool === 'ping') return {ok:true}
    calls.push(p)
    return {text:p.tool,image:p.tool === 'openskydive_context' ? 'QQ==' : undefined}
  })
  const child = spawn(process.execPath,['Integrations/mcp.mjs'],{stdio:['pipe','pipe','inherit']})
  const exited = once(child,'close')
  t.after(async () => {
    child.stdin.end(); await exited; server.close(); rmSync(dir,{recursive:true,force:true})
  })
  const replies = createInterface({input:child.stdout})[Symbol.asyncIterator]()
  const send = (id,method,params) => child.stdin.write(JSON.stringify({jsonrpc:'2.0',id,method,params})+'\n')
  let n = 0
  async function request(method,params={}) {
    send(++n,method,params)
    const message = JSON.parse((await replies.next()).value)
    assert.equal(message.id,n); return message
  }
  assert.equal((await request('tools/list')).error.code,-32002)
  const hello = await request('initialize',{protocolVersion:'2025-06-18'})
  assert.equal(hello.result.protocolVersion,'2025-06-18')
  send(undefined,'notifications/initialized',{})
  assert.equal((await request('tools/list')).result.tools.length,3)
  const call = async (name,args) => (await request('tools/call',{name:'openskydive_'+name,arguments:args})).result
  assert.equal((await call('context',{})).content[1].mimeType,'image/jpeg')
  assert.equal((await call('highlight',{target:'x',x:1.1,y:0})).isError,true)
  assert.equal((await call('propose',{target:'x',action:'type'})).isError,true)
  assert.equal((await call('highlight',{target:'x',x:0.25,y:0.6})).content[0].text,'openskydive_highlight')
  assert.equal((await call('propose',{target:'x',action:'click'})).content[0].text,'openskydive_propose')
  assert.equal(calls.length,3)
  assert.ok(calls.every(c => c.channel === calls[0].channel))
})
