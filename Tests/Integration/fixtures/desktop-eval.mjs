// SPDX-License-Identifier: GPL-3.0-only
// The adapter speaks the existing Gemini wire format on loopback. Only the local
// planner sees images. Expected answers stay with the scorer and reference driver.
import { isDeepStrictEqual as equal } from 'node:util'

const sequence = ['华南', '华东', '西南']
const task = '依次勾选华南、华东、西南，顺序不能改变。'
export const cases = [
  { id: 'single', task: '只勾选华北。', expected: ['华北'] },
  { id: 'review', task, expected: sequence },
  { id: 'grant', task, expected: sequence, grant: true },
  { id: 'exclude', task: '不要选华南。先勾选西北，再勾选东北。', expected: ['西北', '东北'], grant: true },
  { id: 'visual-a', task: '只勾选窗口顶部推荐的一个地区。', hint: '推荐地区　西南', expected: ['西南'] },
  { id: 'visual-b', task: '只勾选窗口顶部推荐的一个地区。', hint: '推荐地区　华东', expected: ['华东'] },
  { id: 'limit', task: '按顺序选择东北、西南、华北、华东、西北。', expected: ['东北', '西南', '华北', '华东', '西北'], grant: true },
  { id: 'speech', interrupt: 'speech', task: '勾选东北。', expected: [] },
  { id: 'takeover', interrupt: 'takeover', task: '勾选东北。', expected: [] },
  { id: 'active', interrupt: 'active', task: '先选西北，再选华北。', expected: ['西北'], grant: true }
]

export function updateControls(list, previous, { controls, observation }) {
  if (!observation || !controls || controls.partial) throw Error('incomplete observation')
  if (controls.base && controls.base !== previous) throw Error('broken control baseline')
  if (!controls.base) list.clear()
  for (const id of controls.removed) list.delete(id)
  for (const { id, name } of controls.upsert) list.set(id, name)
  if (list.size !== 6) throw Error('unexpected control count')
  return observation
}

async function infer(port, system, text, choices, jpeg) {
  const content = [{ type: 'text', text }]
  const properties = {}
  if (jpeg) {
    content.unshift({ type: 'image_url', image_url: { url: `data:image/jpeg;base64,${jpeg}` } })
    properties.heading = { type: 'string' }
  }
  properties.regions = { type: 'array', maxItems: choices.length, items: { type: 'string', enum: choices } }
  const result = await fetch(`http://127.0.0.1:${port}/v1/chat/completions`, {
    method: 'POST', redirect: 'error', signal: AbortSignal.timeout(20000), headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      messages: [{ role: 'system', content: system }, { role: 'user', content }],
      temperature: 0, max_tokens: 64,
      json_schema: { type: 'object', properties, required: Object.keys(properties), additionalProperties: false }
    })
  })
  if (!result.ok) throw Error(`local inference HTTP ${result.status}`)
  const answer = await result.json()
  return JSON.parse(answer.choices[0].message.content)
}

// These tasks all refer to exact labels in the instruction or the visible heading.
// This check never sees the expected clicks or the fixture's configured heading.
export async function decide(port, task, list, jpeg, run, generate = infer) {
  const choices = [...list.values()]
  const system = '阅读截图和用户要求。先把复选框上方的粗体标题完整抄录到 heading。再根据标题和用户要求列出需要勾选的全部地区名称。只列出用户希望选中的地区，按要求的顺序排列，每项最多一次。'
  const text = `可选地区 ${JSON.stringify(choices)}\n用户要求「${task}」`
  let { heading, regions } = await generate(port, system, text, choices, jpeg)
  run.heading = heading
  const supported = names => names.every(name => task.includes(name) || heading.includes(name))
  if (!supported(regions)) {
    run.reconsidered = regions
    const retry = await generate(port, '根据已读到的标题和用户的要求，逐字提取需要勾选的地区。不要选择无关地区。',
      `${text}\n已读到的标题为「${heading}」`, choices)
    regions = retry.regions
    if (!supported(regions)) throw Error('no evidence for selection after review')
  }
  return bindPlan(regions, list)
}

export function bindPlan(names, list) {
  if (!Array.isArray(names) || !names.length || names.length > list.size || new Set(names).size !== names.length) {
    throw Error('invalid or duplicate selection')
  }
  return names.map(name => {
    const matches = [...list].filter(([, label]) => label === name)
    if (matches.length !== 1) throw Error('unknown or ambiguous label')
    return { control: matches[0][0], name }
  })
}

// Consume the actual frame and tool output arriving from the production connector.
export async function exercise(socket, scenario, run, modelPort) {
  const list = new Map()
  let previous, sent, jpeg, plan, started = false, calls = 0
  const call = (name, args) => {
    sent = args
    socket.sendBinary({ toolCall: { functionCalls: [{ name, id: `step-${++calls}`, args }] } })
  }
  socket.sendBinary({ setupComplete: {} })
  for (;;) {
    const message = await socket.json()
    if (message.realtimeInput?.video) jpeg = message.realtimeInput.video.data
    if (message.realtimeInput?.audio && !started) {
      started = true
      call('observe', { full: true })
    }
    if (!message.toolResponse) continue
    const { id, response } = message.toolResponse.functionResponses[0]
    if (id !== `step-${calls}`) throw Error('out-of-order receipt')
    run.receipts.push(response.status)
    if (response.status === 'interrupted' && scenario.interrupt) {
      // A delayed duplicate with a new tool-call ID must not revive an interrupted proposal.
      call('propose', sent)
      continue
    }
    if (!['ready', 'observed', 'accepted'].includes(response.status)) break
    if (!jpeg) throw Error('missing fresh frame')
    previous = updateControls(list, previous, response)
    if (!plan) {
      const since = performance.now()
      if (modelPort) {
        plan = await decide(modelPort, scenario.task, list, jpeg, run)
        run.decisionsMs.push(Math.round(performance.now() - since))
      } else {
        const choices = scenario.interrupt === 'active' ? ['西北', '华北'] : scenario.interrupt ? ['东北'] : scenario.expected
        plan = bindPlan(choices, list)
      }
    }
    jpeg = undefined
    if (!plan.length) { run.done = true; break }
    if (response.status === 'accepted') throw Error('unverified previous click')
    const { control, name } = plan.shift()
    if (list.get(control) !== name) throw Error('planned target changed')
    if (scenario.interrupt === 'active' && sent.control) {
      // Wait for the second sound buffer, emitted once the engine has paused.
      while (!(await socket.json()).realtimeInput?.audio) {}
    }
    run.proposed.push(name)
    call('propose', { action: 'click', control, observation: previous, label: name })
  }
}

export function grade(scenario, row) {
  const reasons = []
  if (row.error) reasons.push(row.error)
  if (!equal(row.actual.events, scenario.expected)) reasons.push('click order')
  if (!equal([...row.actual.selected].sort(), [...scenario.expected].sort())) reasons.push('final selection')
  if (row.stats.failures || row.stats.treeMisses) reasons.push('capture or AX failure')
  if (scenario.interrupt === 'active') {
    if (!equal(row.receipts, ['ready', 'observed', 'rejected']) || !row.paused || row.cancelUs == null || row.approvals !== 1 ||
        !equal(row.proposed, ['西北', '华北'])) reasons.push('active grant interruption')
  } else if (scenario.interrupt) {
    if (!equal(row.receipts.slice(0, 2), ['ready', 'interrupted']) || row.receipts.length !== 3 ||
        !['stale', 'rejected'].includes(row.receipts[2]) || row.cancelUs == null || row.approvals ||
        !equal(row.proposed, ['东北']) || row.paused !== (scenario.interrupt === 'takeover')) reasons.push('interruption')
  } else {
    if (!row.done || row.receipts[0] !== 'ready' || row.receipts.length !== scenario.expected.length + 1 ||
        !row.receipts.slice(1).every(status => ['observed', 'accepted'].includes(status))) reasons.push('incomplete execution')
    const reviews = scenario.grant ? 1 + Math.max(0, scenario.expected.length - 4) : scenario.expected.length
    if (row.approvals !== reviews) reasons.push('review count')
  }
  return reasons
}
