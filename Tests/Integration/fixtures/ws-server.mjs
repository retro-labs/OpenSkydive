// SPDX-License-Identifier: GPL-3.0-only
// Minimal RFC 6455 server for tests: handshake, masked client frames (7/16/64-bit lengths, continuation),
// unmasked server frames, ping/pong and close frames. One connection object per upgraded socket.
import { createServer } from 'node:http'
import { createHash } from 'node:crypto'
import { EventEmitter } from 'node:events'

const GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11'

export function frame(opcode, payload, { fin = true, mask } = {}) {
  const n = payload.length
  const head = n < 126 ? [0x80 * fin + opcode, (mask ? 0x80 : 0) | n]
    : n < 65536 ? [0x80 * fin + opcode, (mask ? 0x80 : 0) | 126, n >> 8, n & 255]
    : null
  let header = head && Buffer.from(head)
  if (!header) {
    header = Buffer.alloc(10)
    header[0] = 0x80 * fin + opcode; header[1] = (mask ? 0x80 : 0) | 127; header.writeBigUInt64BE(BigInt(n), 2)
  }
  if (!mask) return Buffer.concat([header, payload])
  const body = Buffer.from(payload)
  for (let i = 0; i < n; i++) body[i] ^= mask[i & 3]
  return Buffer.concat([header, Buffer.from(mask), body])
}

class Connection extends EventEmitter {
  constructor(socket, req) {
    super()
    this.socket = socket
    this.headers = req.headers
    this.url = req.url
    this.messages = []
    this.waiting = []
    this.pending = Buffer.alloc(0)
    this.fragments = []
    this.opcode = 0
    this.closeSent = false
    this.closed = new Promise(resolve => { this.finish = resolve })
    socket.on('data', chunk => { this.pending = Buffer.concat([this.pending, chunk]); this.parse() })
    socket.on('close', () => this.finish(this.result ?? { code: 1006, reason: '' }))
    socket.on('error', () => {})
  }
  parse() {
    for (;;) {
      const b = this.pending
      if (b.length < 2) return
      let length = b[1] & 127, at = 2
      if (length === 126) { if (b.length < 4) return; length = b.readUInt16BE(2); at = 4 }
      else if (length === 127) { if (b.length < 10) return; length = Number(b.readBigUInt64BE(2)); at = 10 }
      const masked = b[1] & 128
      if (b.length < at + (masked ? 4 : 0) + length) return
      const mask = masked ? b.subarray(at, at + 4) : undefined
      if (masked) at += 4
      const payload = Buffer.from(b.subarray(at, at + length))
      if (mask) for (let i = 0; i < length; i++) payload[i] ^= mask[i & 3]
      this.pending = b.subarray(at + length)
      this.dispatch(b[0] & 15, !!(b[0] & 128), payload)
    }
  }
  dispatch(opcode, fin, payload) {
    if (opcode === 9) { this.write(10, payload); return this.emit('ping', payload) }
    if (opcode === 10) return this.emit('pong', payload)
    if (opcode === 8) {
      this.result = { code: payload.length >= 2 ? payload.readUInt16BE(0) : 1005, reason: payload.subarray(2).toString() }
      if (!this.closeSent) this.write(8, payload)
      this.socket.end()
      this.finish(this.result)
      return this.emit('close', this.result)
    }
    if (opcode !== 0) { this.opcode = opcode; this.fragments = [] }
    this.fragments.push(payload)
    if (!fin) return
    const data = Buffer.concat(this.fragments)
    const message = { binary: this.opcode === 2, data: this.opcode === 2 ? data : data.toString() }
    this.fragments = []
    const waiter = this.waiting.shift()
    if (waiter) waiter(message); else this.messages.push(message)
    this.emit('message', message)
  }
  write(opcode, payload) { if (!this.socket.destroyed) this.socket.write(frame(opcode, payload)) }
  // Objects are sent as JSON text.
  send(value) { this.write(1, Buffer.from(typeof value === 'string' ? value : JSON.stringify(value))) }
  // Objects are sent as JSON in a binary frame, the way Gemini does.
  sendBinary(value) { this.write(2, Buffer.isBuffer(value) ? value : Buffer.from(typeof value === 'string' ? value : JSON.stringify(value))) }
  ping(payload = '') { this.write(9, Buffer.from(payload)) }
  close(code = 1000, reason = '') {
    const payload = Buffer.alloc(2 + Buffer.byteLength(reason))
    payload.writeUInt16BE(code); payload.write(reason, 2)
    this.closeSent = true
    this.write(8, payload)
  }
  destroy() { this.socket.destroy() }
  next() {
    const message = this.messages.shift()
    return message ? Promise.resolve(message) : new Promise(resolve => this.waiting.push(resolve))
  }
  // The next text message parsed as JSON.
  async json() {
    const { binary, data } = await this.next()
    return JSON.parse(binary ? data.toString() : data)
  }
}

// reject: HTTP status to answer the upgrade with instead of switching protocols.
export async function listen({ reject } = {}) {
  const connections = []
  const waiting = []
  const server = createServer((req, res) => { res.writeHead(426).end() })
  const sockets = new Set()
  const result = {
    connections, reject,
    next() { return connections.length > result.taken ? Promise.resolve(connections[result.taken++]) : new Promise(resolve => waiting.push(resolve)) },
    taken: 0,
    async close() {
      for (const socket of sockets) socket.destroy()
      await new Promise(resolve => server.close(resolve))
    }
  }
  server.on('upgrade', (req, socket) => {
    sockets.add(socket)
    socket.on('close', () => sockets.delete(socket))
    if (result.reject) return socket.end(`HTTP/1.1 ${result.reject} Rejected\r\nConnection: close\r\nContent-Length: 0\r\n\r\n`)
    const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + GUID).digest('base64')
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`)
    const connection = new Connection(socket, req)
    connections.push(connection)
    const waiter = waiting.shift()
    if (waiter) { result.taken++; waiter(connection) }
  })
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve))
  result.port = server.address().port
  result.url = `http://127.0.0.1:${result.port}`
  return result
}
