// SPDX-License-Identifier: GPL-3.0-only
// Preloaded into a bridge child process by the Comni tests (node --import). Comni has one fixed address; this sends
// that address to the stand-in server on COMNI_TEST_PORT and refuses any other, so a test never reaches a real Comni.
const port = process.env.COMNI_TEST_PORT
if (!/^\d+$/.test(port ?? '')) throw Error('COMNI_TEST_PORT is required')
const Real = globalThis.WebSocket
globalThis.WebSocket = class extends Real {
  constructor(url, options) {
    if (!url.startsWith('ws://127.0.0.1:8006/ws/duplex/')) throw Error('unexpected address ' + url)
    super(url.replace(':8006/', `:${port}/`), options)
  }
}
