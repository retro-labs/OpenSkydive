// SPDX-License-Identifier: GPL-3.0-only
const label = document.getElementById('label')
await window.__TAURI__.event.listen('annotation', event => { label.textContent = event.payload })
