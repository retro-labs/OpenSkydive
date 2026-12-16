// SPDX-License-Identifier: GPL-3.0-only
import { createConnection, createServer } from 'node:net'
import { lstatSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { randomBytes, timingSafeEqual } from 'node:crypto'

const windows = process.platform === 'win32'

// One short-lived connection per command. No TCP listener or shared global session.
// Every host publishes a descriptor in the user's private directory and each command must
// present the token stored there. Windows pipe names are visible to every local user, so the
// token is the boundary on that system. The directory inherits the profile's access control.
function directory() {
  const path = process.env.OPENSKYDIVE_DIR || (windows
    ? join(process.env.LOCALAPPDATA, 'OpenSkydive')
    : join(homedir(), 'Library/Application Support/OpenSkydive'))
  mkdirSync(path, { recursive: true, mode: 0o700 })
  if (windows) return path
  const stat = lstatSync(path)
  if (!stat.isDirectory() || stat.uid !== process.getuid() || (stat.mode & 0o077)) {
    throw Error('OpenSkydive socket directory must be private (0700)')
  }
  return path
}
function descriptor(name) {
  if (!/^(dsh|desktop)-[0-9a-f]{12}$/.test(name)) throw Error('Invalid host')
  return join(directory(), name + '.json')
}
function endpoint(name) {
  if (windows) return '\\\\.\\pipe\\openskydive-' + name
  const path = join(directory(), name + '.sock')
  if (Buffer.byteLength(path) > 103) throw Error('Socket path too long. Set a shorter OPENSKYDIVE_DIR.')
  return path
}
export function hosts(kind) {
  return readdirSync(directory()).filter(n => n.startsWith(kind + '-') && n.endsWith('.json'))
    .map(n => n.slice(0, -5))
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
// `ready` settles once the host is discoverable. A host that fails to bind stays unpublished.
export function listen(kind, handle) {
  const name = `${kind}-${randomBytes(6).toString('hex')}`
  const file = descriptor(name)
  const path = endpoint(name)
  const token = Buffer.from(randomBytes(32).toString('hex'))
  const allowed = given => {
    const bytes = Buffer.from(String(given))
    return bytes.length === token.length && timingSafeEqual(bytes, token)
  }
  const server = createServer(socket => {
    socket.setTimeout(15_000, () => socket.destroy())
    socket.on('error', () => {})
    read(socket, async packet => {
      let result
      try {
        if (!allowed(packet.token)) throw Error('Unauthorized')
        result = { value: await handle(packet.message) }
      } catch (e) { result = { error: e.message || 'Host command failed' } }
      socket.end(JSON.stringify(result) + '\n')
    })
  })
  let closed = false
  const ready = new Promise((resolve, reject) => {
    server.on('error', e => {
      console.error('OpenSkydive IPC:', e.code)
      reject(e)
    })
    server.listen(path, () => {
      if (!closed) writeFileSync(file, JSON.stringify({ token: token.toString() }), { mode: 0o600 })
      resolve()
    })
  })
  ready.catch(() => {})
  return {
    name, ready,
    close() {
      closed = true
      rmSync(file, { force: true })
      server.close()
    }
  }
}
export function rpc(name, message, timeout = 10_000) {
  return new Promise((resolve, reject) => {
    const { token } = JSON.parse(readFileSync(descriptor(name), 'utf8'))
    const socket = createConnection(endpoint(name))
    socket.setTimeout(timeout, () => socket.destroy(Error('Local host timed out')))
    socket.once('error', reject)
    socket.once('close', () => reject(Error('Host closed')))
    socket.once('connect', () => socket.write(JSON.stringify({ token, message }) + '\n'))
    read(socket, result => {
      socket.destroy()
      if (result.error) reject(Error(result.error))
      else resolve(result.value)
    })
  })
}
