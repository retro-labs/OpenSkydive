// SPDX-License-Identifier: GPL-3.0-only
import test from 'node:test'
import assert from 'node:assert/strict'
import { ACP } from '../../Integrations/acp.mjs'
import { WorkBuddy } from '../../Integrations/workbuddy.mjs'

async function agent(t) {
  const acp = new ACP([process.execPath,'Tests/Integration/fixtures/acp.mjs'],process.cwd())
  t.after(() => acp.close())
  assert.deepEqual(await acp.connect(), {sessionId:'a',images:true})
  return acp
}
test('ACP joins only bound chunks, carries images and survives multiple turns', async t => {
  const acp = await agent(t)
  assert.equal(await acp.send({text:'hi'}), 'hi done')
  assert.equal(await acp.send({text:'file ',image:'QQ=='}),'file image/jpeg')
})
test('ACP waits for cancelled and rejects parallel prompts', async t => {
  const acp = await agent(t)
  const task = assert.rejects(acp.send({text:'wait'}), /cancelled/)
  await assert.rejects(acp.send({text:'second'}),/忙碌/)
  assert.match(await acp.stop(),/确认取消/)
  await task
})
test('ACP permission requests never silently approve', async t => {
  const acp = await agent(t)
  assert.match(await acp.send({text:'permission'}),/没有授予/)
})
test('WorkBuddy posts text and reads only messages after returned ID', async () => {
  const routes = []
  const data = [{online:true},{message_id:'a /'},{messages:[{role:'assistant',content:['hi'],msg_type:'text',message_id:'b'}]}]
  const client = new WorkBuddy('sample',async (url,options) => {
    assert.equal(options.headers.Authorization,'Bearer sample')
    if (options.method === 'POST') assert.deepEqual(JSON.parse(options.body),{content:'问好',msg_type:'text'})
    routes.push(url.split('/localassistant')[1]); return Response.json({code:0,data:data.shift()})
  })
  await client.connect()
  assert.equal(await client.send({text:'问好'},new AbortController().signal),'hi')
  assert.deepEqual(routes,['','/message','/message?message_id=a%20%2F'])
  assert.match(client.stop(),/可能仍在执行/)
})
test('WorkBuddy avoids misattributing replies when someone else posts', async () => {
  const client = new WorkBuddy('sample',async (_,options) => Response.json({code:0,data:options.method === 'POST' ? {message_id:'a'} : {messages:[{role:'user',message_id:'other'}]}}))
  await assert.rejects(client.send({text:'hello'},new AbortController().signal), /其他消息/)
})
