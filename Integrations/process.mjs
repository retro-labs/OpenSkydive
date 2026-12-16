// SPDX-License-Identifier: GPL-3.0-only
import { spawn } from 'node:child_process'
import { isAbsolute } from 'node:path'

// npm installs Windows command-line clients as .cmd shims, which CreateProcess cannot start.
// Bare command names therefore go through cmd.exe, which also applies PATHEXT.
export function invocation(exe, args) {
  if (process.platform !== 'win32' || isAbsolute(exe)) return [exe, args, {}]
  if (args.some(arg => arg.includes('"'))) throw Error('Unsupported argument')
  return [[exe, ...args.map(arg => `"${arg}"`)].join(' '), [], { shell: true }]
}

// Ends the whole tree on Windows. Killing only a .cmd shim leaves the real client running.
export function terminate(child) {
  if (child.exitCode != null || child.signalCode || !child.pid) return
  if (process.platform === 'win32') {
    spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore', windowsHide: true })
    return
  }
  child.kill('SIGTERM')
  setTimeout(() => { if (child.exitCode == null && !child.signalCode) child.kill('SIGKILL') }, 1500).unref()
}
