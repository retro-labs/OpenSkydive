// SPDX-License-Identifier: GPL-3.0-only
// Only for an isolated dsh profile. This provider never performs network I/O.
import { setTimeout as sleep } from 'node:timers/promises'
import { randomUUID } from 'node:crypto'
export const inject = ['sessionController', 'agents']
export function apply(ctx) {
  if (process.env.OPENSKYDIVE_TEST !== 'isolated') throw Error('Requires isolated test profile')
  ctx.on('llm/stream', async function* (options) {
    await sleep(1200, undefined, { signal: options.signal })
    yield { type: 'block-start', index: 0, blockType: 'text' }
    yield { type: 'text-delta', index: 0, text: 'offline reply' }
    yield { type: 'block-end', index: 0, block: { type: 'text', text: 'offline reply' } }
    yield { type: 'finish', reason: { kind: 'stop' } }
  })
  ctx.on('session/event', (session, event) => {
    if (event.type === 'user/message' && event.data.source?.kind === 'user') {
      console.error('USER', session.id, event.data.content[0].text)
    }
  })
  const timer = setTimeout(async () => {
    for (let i = 0; i < 2; i++) {
      await ctx.sessionController.create({ cwd: process.cwd(), sessionId: randomUUID() })
    }
  }, 1200)
  ctx.effect(() => () => clearTimeout(timer))
}
