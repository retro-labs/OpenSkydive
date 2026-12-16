// SPDX-License-Identifier: GPL-3.0-only
import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { hosts, listen, rpc } from '../../Integrations/dsh/socket.mjs'

test('local hosts are discoverable only while open and reject a foreign token', async t => {
  mkdirSync('.build', { recursive: true })
  const dir = mkdtempSync('.build/ipc-')
  process.env.OPENSKYDIVE_DIR = dir
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const seen = []
  const host = listen('desktop', message => { seen.push(message); return { echo: message.text } })
  await host.ready
  assert.deepEqual(hosts('desktop'), [host.name])
  assert.deepEqual(hosts('dsh'), [])
  assert.deepEqual(await rpc(host.name, { text: '你好' }), { echo: '你好' })

  writeFileSync(join(dir, host.name + '.json'), JSON.stringify({ token: 'f'.repeat(64) }))
  await assert.rejects(rpc(host.name, { text: 'forged' }), /Unauthorized/)
  assert.equal(seen.length, 1)

  host.close()
  assert.deepEqual(hosts('desktop'), [])
  await assert.rejects(rpc(host.name, { text: 'late' }))
})
