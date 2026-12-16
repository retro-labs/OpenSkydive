// SPDX-License-Identifier: GPL-3.0-only
import { createConnection, createServer } from 'node:net'
import { lstatSync, mkdirSync, readdirSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'

// One short-lived connection per command. No TCP listener or shared global session.
function directory() {
  const path = process.env.OPENSKYDIVE_DIR || join(homedir(), 'Library/Application Support/OpenSkydive')
  mkdirSync(path, { recursive: true, mode: 0o700 })
  const stat = lstatSync(path)
  if (!stat.isDirectory() || stat.uid !== process.getuid() || (stat.mode & 0o077)) {
    throw Error('OpenSkydive socket directory must be private (0700)')
  }
  return path
}
function endpoint(name) {
  if (!/^(dsh|desktop)-[0-9a-f]{12}\.sock$/.test(name)) throw Error('Invalid host')
  const path = join(directory(), name)
  if (Buffer.byteLength(path) > 103) throw Error('Socket path too long. Set a shorter OPENSKYDIVE_DIR.')
  return path
}
export function hosts(kind) {
  return readdirSync(directory()).filter(n => n.startsWith(kind + '-') && n.endsWith('.sock'))
}
function read(socket, handle) {
  let buffer = ''
  socket.setEncoding('utf8')
  socket.on('data', chunk => {
    buffer += chunk
    if (buffer.length > 3_000_000) return socket.destroy()
    const end = buffer.indexOf('\n')
    if (end < 0) return
    socket.pause()
    try { handle(JSON.parse(buffer.slice(0, end))) } catch { socket.destroy() }
  })
}
export function listen(kind, handle) {
  const name = `${kind}-${randomUUID().replaceAll('-', '').slice(0, 12)}.sock`
  const server = createServer(socket => {
    socket.setTimeout(15_000, () => socket.destroy())
    socket.on('error', () => {})
    read(socket, async message => {
      let result
      try { result = { value: await handle(message) } }
      catch (e) { result = { error: e.message || 'Host command failed' } }
      socket.end(JSON.stringify(result) + '\n')
    })
  })
  server.on('error', e => console.error('OpenSkydive IPC:', e.code))
  server.listen(endpoint(name))
  return { name, close: () => server.close() }
}
export function rpc(name, message, timeout = 10_000) {
  return new Promise((resolve, reject) => {
    const socket = createConnection(endpoint(name))
    socket.setTimeout(timeout, () => socket.destroy(Error('Local host timed out')))
    socket.once('error', reject)
    socket.once('close', () => reject(Error('Host closed')))
    socket.once('connect', () => socket.write(JSON.stringify(message) + '\n'))
    read(socket, result => {
      socket.destroy()
      if (result.error) reject(Error(result.error))
      else resolve(result.value)
    })
  })
}
