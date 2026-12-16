// SPDX-License-Identifier: GPL-3.0-only
import { spawnSync } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { invocation } from './process.mjs'

const file = name => fileURLToPath(new URL(name,import.meta.url))
if (process.argv[2] === 'mcp') {
  console.log(JSON.stringify({mcpServers:{openskydive:{command:process.execPath,args:[file('./mcp.mjs')]}}},null,2))
} else if (process.argv[2] === 'dsh') {
  mkdirSync('.build',{recursive:true})
  const patch = resolve('.build/openskydive.patch.yml')
  writeFileSync(patch, `- insert:\n    - id: openskydive-session-bridge\n      name: ${JSON.stringify(file('./dsh/index.mjs'))}\n`)
  const [command, args, shell] = invocation('dsh',['web','--patch',patch,...process.argv.slice(3)])
  const result = spawnSync(command,args,{stdio:'inherit',...shell})
  if (result.error) console.error(result.error.message)
  process.exitCode = result.status ?? 1
} else throw Error('Usage: node Integrations/config.mjs mcp|dsh')
