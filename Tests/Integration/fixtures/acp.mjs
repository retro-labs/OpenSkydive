// SPDX-License-Identifier: GPL-3.0-only
import {createInterface} from 'node:readline'
const send = data => console.log(JSON.stringify({jsonrpc:'2.0',...data}))
let prompt
for await (const line of createInterface({input:process.stdin})) {
  const {id,method,params,result} = JSON.parse(line)
  if (method === 'initialize') send({id,result:{protocolVersion:1,agentCapabilities:{promptCapabilities:{image:true}}}})
  if (method === 'session/new') send({id,result:{sessionId:'a'}})
  if (method === 'session/prompt') {
    prompt = id
    const text = params.prompt[0].text
    if (text === 'wait') continue
    if (text === 'permission') { send({id:121,method:'session/request_permission',params:{}}); continue }
    for (const [sessionId,part] of [['a',text],['foreign','unexpected'],['a',params.prompt[1]?.mimeType || ' done']]) {
      send({method:'session/update',params:{sessionId,update:{sessionUpdate:'agent_message_chunk',content:{type:'text',text:part}}}})
    }
    send({id,result:{stopReason:'end_turn'}})
  }
  if (method === 'session/cancel') send({id:prompt,result:{stopReason:'cancelled'}})
  if (id === 121 && result?.outcome?.outcome === 'cancelled') send({id:prompt,result:{stopReason:'end_turn'}})
}
