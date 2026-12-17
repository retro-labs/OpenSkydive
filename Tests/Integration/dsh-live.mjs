// SPDX-License-Identifier: GPL-3.0-only
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { setTimeout as sleep } from 'node:timers/promises'
import { resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { once } from 'node:events'
import assert from 'node:assert/strict'
import { rpc, hosts } from '../../Integrations/dsh/socket.mjs'

const base = mkdtempSync(resolve(tmpdir(), 'osd-'))
const root = process.cwd()
process.chdir(base)
process.env.OPENSKYDIVE_DIR = 'ipc'
for (const path of ['home', 'dsh']) mkdirSync(path)
writeFileSync('test.yml', '- insert:\n' + ['Integrations/dsh/index.mjs', 'Tests/Integration/fixtures/dsh-host.mjs']
  .map((f,i) => `    - id: openskydive-test-${i}\n      name: ${JSON.stringify(resolve(root,f))}\n`).join(''))
const child = spawn('dsh', ['web','--patch',resolve('test.yml'),'--no-open','--port','0'], {
  env: { PATH: process.env.PATH, HOME: resolve('home'), DSH_HOME: resolve('dsh'), OPENSKYDIVE_DIR: 'ipc',
    OPENSKYDIVE_TEST: 'isolated', DSH_TELEMETRY_DISABLED: '1' }, stdio: ['ignore','ignore','pipe']
})
const exited = once(child,'close')
let log = ''
child.stderr.on('data', chunk => { log += chunk })
async function waitFor(check, max = 80) {
  for (let i = 0; i < max; i++) {
    if (child.exitCode !== null) throw Error('Host exited')
    const value = await check()
    if (value) return value
    await sleep(150)
  }
  throw Error('Timeout waiting for isolated DSH host')
}
try {
  const socket = await waitFor(() => hosts('dsh')[0])
  const list = () => rpc(socket, { method: 'list' })
  const [a,b] = await waitFor(async () => { const items = await list(); return items.length === 2 && items })
  const call = (id,method,mode,text,parent) => rpc(socket, { method, sessionId:a.sessionId,id,mode,text,parent })
  const first = randomUUID()
  await call(first,'send','start','test-one')
  const result = await waitFor(async () => { const r = await call(first,'poll'); return !r.running && r })
  assert.equal(result.reply, 'offline reply')
  assert.ok(log.includes(`USER ${a.sessionId} test-one`))
  assert.ok(!log.includes(`USER ${b.sessionId}`))
  const second = randomUUID()
  await call(second,'send','start','test-two')
  await waitFor(async () => (await list()).some(s => s.sessionId === a.sessionId && s.running))
  await call(randomUUID(),'send','steer','revise',second)
  await call(randomUUID(),'send','queue','must-not-run',second)
  const receipt = await call(second,'stop')
  assert.ok(receipt.accepted && receipt.removed >= 1 && !receipt.pending, JSON.stringify(receipt))
  await waitFor(async () => (await list()).every(s => !s.running))
  await sleep(1400)
  assert.ok(!log.includes('must-not-run') && !log.includes(`USER ${b.sessionId}`))
  const engine = spawn('cargo', ['test','-p','openskydive-bridge','--test','live','--','--ignored'],{cwd:root,
    env:{...process.env,OPENSKYDIVE_DIR:resolve('ipc')},stdio:'inherit'})
  assert.equal((await once(engine,'close'))[0],0)
  assert.ok(log.includes('native-roundtrip') && log.includes(`USER ${a.sessionId} background-roundtrip`) && !log.includes(`USER ${b.sessionId}`))
  console.log('PASS: DSH two live sessions, background task and concurrent observation, isolated reply, steer accepted, cancel, queue cleanup', receipt)
} catch (e) {
  console.error(log.split('\n').filter(x => !x.includes('token=')).slice(-10).join('\n'))
  throw e
} finally {
  child.kill()
  const timeout = setTimeout(() => child.kill('SIGKILL'), 2500)
  await exited.finally(() => clearTimeout(timeout))
  process.chdir(root)
  rmSync(base, { recursive: true, force: true })
}
