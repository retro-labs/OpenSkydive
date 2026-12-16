// SPDX-License-Identifier: GPL-3.0-only
import { ACP, profiles } from '../../Integrations/acp.mjs'
import { mkdtempSync, mkdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
const name = process.argv[2]
if (!Object.hasOwn(profiles,name)) throw Error('Usage: node Tests/Integration/probe.mjs dsh|trae|qoder')
const root = mkdtempSync(join(tmpdir(),'osd-acp-'))
for (const key of Object.keys(process.env)) if (!['PATH','TMPDIR','LANG'].includes(key)) delete process.env[key]
for (const key of ['HOME','DSH_HOME','TRAE_HOME']) { process.env[key] = join(root,key); mkdirSync(process.env[key]) }
process.env.DSH_TELEMETRY_DISABLED = '1'
const agent = new ACP(profiles[name],root)
try {
  const hello = await agent.initialize()
  console.log(name, hello.agentInfo, 'ACP', hello.protocolVersion, 'images:', agent.images)
  const response = await agent.request('session/new',{cwd:root,mcpServers:[]})
  if (!response.sessionId) throw Error('No session ID')
  console.log('session/new OK')
  if (hello.agentCapabilities?.sessionCapabilities?.close) await agent.request('session/close',{sessionId:response.sessionId})
} catch (error) {
  console.error(error.message)
  process.exitCode = 1
} finally {
  agent.close()
  await new Promise(resolve => { if (!agent.child.pid || agent.child.exitCode != null || agent.child.signalCode) resolve(); else agent.child.once('close',resolve) })
  rmSync(root,{recursive:true,force:true})
}
