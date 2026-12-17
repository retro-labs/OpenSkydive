// SPDX-License-Identifier: GPL-3.0-only
// Runs on all platforms without native windows, models or permissions.
import test from 'node:test'
import assert from 'node:assert/strict'
import { bindPlan, decide } from '../../Integrations/minicpm.mjs'
import { grade, updateControls } from './fixtures/desktop-eval.mjs'

const list = new Map([['c3', '华北'], ['c8', '西北']])
test('unsupported selections require one independent review and stop on persistent conflicts', async () => {
  const first = { heading: '推荐地区 西北', regions: ['华北'] }
  const run = {}
  let calls = 0
  const infer = async () => ++calls === 1 ? first : { regions: ['西北'] }
  const plan = await decide(0, '勾选推荐地区', list, 'image', run, infer)
  assert.deepEqual(plan, [{ name: '西北', control: 'c8' }])
  assert.deepEqual(run.reconsidered, ['华北'])
  assert.equal(calls, 2)
  await assert.rejects(decide(0, '勾选推荐地区', list, 'image', {}, async () => first), /no evidence/)
})

test('a plan must resolve to distinct and unambiguous original controls', () => {
  assert.deepEqual(bindPlan(['西北', '华北'], list), [{ name: '西北', control: 'c8' }, { name: '华北', control: 'c3' }])
  for (const plan of [[], ['西北', '西北'], ['华东']]) assert.throws(() => bindPlan(plan, list))
  assert.throws(() => bindPlan(['西北'], new Map([...list, ['c9', '西北']])))
})

test('broken observation chains and incomplete lists cannot continue a plan', () => {
  const controls = { base: '1.1.2', partial: false, upsert: [], removed: [] }
  assert.throws(() => updateControls(new Map(), '1.1.1', { controls, observation: '1.1.3' }), /baseline/)
  assert.throws(() => updateControls(new Map(), '1.1.2', { controls: { ...controls, partial: true }, observation: '1.1.3' }), /incomplete/)
})

test('the scorer detects extra toggles even if final state and model receipts look correct', () => {
  const scenario = { expected: ['华北'] }
  const row = { stats: {}, approvals: 1, actual: { selected: ['华北'], events: ['华北', '西北', '西北'] },
    done: true, receipts: ['ready', 'observed'] }
  assert.deepEqual(grade(scenario, row), ['click order'])
  row.actual = { selected: [], events: ['华北'] }
  assert.deepEqual(grade(scenario, row), ['final selection'])
})

test('a cancelled proposal only passes when the late attempt is also blocked', () => {
  const scenario = { interrupt: 'speech', expected: [] }
  const row = { stats: {}, approvals: 0, proposed: ['东北'], cancelUs: 42000, paused: false,
    actual: { selected: [], events: [] }, receipts: ['ready', 'interrupted'] }
  assert.deepEqual(grade(scenario, row), ['interruption'])
  row.receipts.push('stale')
  assert.deepEqual(grade(scenario, row), [])
})
