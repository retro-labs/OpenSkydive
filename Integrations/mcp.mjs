#!/usr/bin/env node
// SPDX-License-Identifier: GPL-3.0-only
import { createInterface } from 'node:readline'
import { randomUUID } from 'node:crypto'
import { hosts, rpc } from './dsh/socket.mjs'

const channel = randomUUID()
const target = {type:'string',description:'ID returned by openskydive_context'}
const schema = (properties,required=Object.keys(properties)) => ({type:'object',properties,required,additionalProperties:false})
const tools = [
  {name:'openskydive_context',description:'Read the pointer context explicitly shared by the user. Includes an image only if shared.',inputSchema:schema({})},
  {name:'openskydive_highlight',description:'Mark a point within the shared crop. x and y range from 0 to 1 from the top left. Omit both to mark the pointer.',inputSchema:schema({target,x:{type:'number',minimum:0,maximum:1},y:{type:'number',minimum:0,maximum:1},label:{type:'string',maxLength:60}},['target'])},
  {name:'openskydive_propose',description:'Propose one action on the original pointed control for human review. This never confirms execution.',inputSchema:schema({target,action:{type:'string',enum:['click','type','scrollUp','scrollDown']},text:{type:'string',maxLength:500}},['target','action'])}
]
let initialized = false, ready = false, socket
function validate(name,args) {
  const spec = tools.find(t=>t.name === name)?.inputSchema
  if (!spec || !args || typeof args !== 'object' || Array.isArray(args)) return false
  if (spec.required.some(k=>!(k in args))) return false
  for (const [key,value] of Object.entries(args)) {
    const rule = spec.properties[key]
    if (!rule || typeof value !== rule.type || (rule.enum && !rule.enum.includes(value))) return false
    if (typeof value === 'number' && (!Number.isFinite(value) || value < 0 || value > 1)) return false
    if (typeof value === 'string' && value.length > (rule.maxLength || 100)) return false
  }
  return (args.x === undefined) === (args.y === undefined) && (args.action !== 'type' || !!args.text?.trim())
}
async function call({name,arguments:args={}}) {
  if (!validate(name,args)) throw Error('Invalid tool arguments')
  if (!socket) {
    const candidates = hosts('desktop')
    const live = (await Promise.all(candidates.map(async s => {
      try { return (await rpc(s,{tool:'ping'},1500)).ok ? s : null } catch { return null }
    }))).filter(Boolean)
    if (live.length !== 1) throw Error('Open one OpenSkydive app and share a pointer target first')
    socket = live[0]
  }
  let result
  try { result = await rpc(socket,{tool:name,channel,...args}) }
  catch (error) { socket = undefined; throw error }
  const content = [{type:'text',text:result.text}]
  if (result.image) content.push({type:'image',mimeType:'image/jpeg',data:result.image})
  return {content}
}
function write(value) { process.stdout.write(JSON.stringify({jsonrpc:'2.0',...value})+'\n') }
async function receive(line) {
  let request
  try { request = JSON.parse(line) } catch { return write({id:null,error:{code:-32700,message:'Parse error'}}) }
  if (!request || request.jsonrpc !== '2.0' || typeof request.method !== 'string') {
    return write({id:null,error:{code:-32600,message:'Invalid request'}})
  }
  const {method,id,params={}} = request
  if (id == null) {
    if (method === 'notifications/initialized' && initialized) ready = true
    return
  }
  if (method === 'ping') return write({id,result:{}})
  if (method === 'initialize') {
    const versions = ['2025-11-25','2025-06-18','2025-03-26','2024-11-05']
    initialized = true
    return write({id,result:{protocolVersion:versions.includes(params?.protocolVersion) ? params.protocolVersion : versions[0],
      capabilities:{tools:{}},serverInfo:{name:'openskydive',version:'0.2.0'}}})
  }
  if (!ready) return write({id,error:{code:-32002,message:'Not initialized'}})
  if (method === 'tools/list') return write({id,result:{tools}})
  if (method === 'tools/call') {
    try { return write({id,result:await call(params)}) }
    catch (e) { return write({id,result:{isError:true,content:[{type:'text',text:e.message}]}}) }
  }
  write({id,error:{code:-32601,message:'Method not found'}})
}
for await (const line of createInterface({input:process.stdin})) await receive(line)
