// SPDX-License-Identifier: GPL-3.0-only
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { setImmediate as tick } from 'node:timers/promises'
import { openMini } from '../../Integrations/minicpm.mjs'

const setup = { rate: 16000, key: '', tools: [{ name: 'observe' }, { name: 'select' }] }
async function fixture(generate, tools = setup.tools) {
  const events = []
  const launch = async () => ({ port: 1, close() {} })
  const live = await openMini({ ...setup, tools }, e => events.push(e), { launch, generate })
  function observe(observation, id = 'c1') {
    live.frame('image', observation)
    live.result({ call: events.at(-1).call, name: 'observe', observation, controls: {
      partial: false, upsert: [{ id, name: '华南', role: '复选框', actions: ['click'] }]
    } })
    return tick()
  }
  return { live, events, observe }
}

test('a plan is proposed once after a second matching observation', async () => {
  const { live, events, observe } = await fixture(async () => ({ heading: '地区', regions: ['华南'] }))
  live.task({ turn: 't1', text: '勾选华南' })
  await observe('1.0.1')
  await observe('1.0.2')
  assert.deepEqual(events.map(e => e.name), ['observe', 'observe', 'select'])
  assert.deepEqual(events[2].arguments, { observation: '1.0.2', controls: ['c1'] })
  live.result({ call: 't1-select', name: 'select', output: '核验成功' })
  live.result({ call: 't1-select', name: 'select', output: '重复' })
  assert.deepEqual(events.slice(3), [{ kind: 'localReply', turn: 't1', text: '核验成功' }])
  live.close()
})

test('same label in a replacement window cannot inherit a plan', async () => {
  const { live, events, observe } = await fixture(async () => ({ heading: '地区', regions: ['华南'] }))
  live.task({ turn: 't2', text: '勾选华南' })
  await observe('2.1.1')
  await observe('2.1.2', 'c5')
  assert.equal(events.some(e => e.name === 'select'), false)
  assert.match(events.at(-1).text, /变化/)
  live.close()
})

test('late inference results are ignored on replacement and hangup, even without cancellation support', async () => {
  const jobs = []
  const { live, events, observe } = await fixture(() => new Promise(resolve => jobs.push(resolve)), [])
  for (const turn of ['t3', 't4']) {
    live.task({ turn, text: '屏幕上有什么？' })
    await observe('3.0.1')
  }
  jobs[0]('旧答复')
  await tick()
  live.close()
  jobs[1]('迟到的答复')
  await tick()
  assert.deepEqual(events.map(e => e.kind), ['call', 'call'])
})

test('local session refuses credentials and remote addresses before launching a process', async () => {
  for (const extra of [{ key: 'sample' }, { baseUrl: 'https://example.invalid' }, { model: 'cloud' }]) {
    await assert.rejects(openMini({ ...setup, ...extra }, () => {}, { launch: () => assert.fail() }), /不接受/)
  }
})

test('screen answers show only the final answer, including when generation ends early', async () => {
  for (const [answer, expected] of [['<think>intermediate</think> 6789', '6789'], ['<think>incomplete', '没有得到完整回答，请缩短问题后重试']]) {
    const { live, events, observe } = await fixture(async () => answer, [])
    live.task({ turn: 't1', text: '屏幕上有什么？' })
    await observe('1.0.1')
    assert.equal(events.at(-1).text, expected)
    live.close()
  }
})
