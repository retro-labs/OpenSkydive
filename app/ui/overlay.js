// SPDX-License-Identifier: GPL-3.0-only
const label = document.getElementById('label')
const cursor = document.getElementById('cursor')
await window.__TAURI__.event.listen('annotation', ({ payload: [text, shape] }) => {
  label.textContent = text
  document.body.classList.toggle('control', !!shape)
  if (!shape) return
  document.body.style.setProperty('--width', `${shape[0]}px`)
  document.body.style.setProperty('--height', `${shape[1]}px`)
  if (!matchMedia('(prefers-reduced-motion: reduce)').matches) {
    cursor.getAnimations().forEach(animation => animation.cancel())
    cursor.animate([{ transform: 'translate(16px, 12px)' }, { transform: 'none' }], { duration: 160, easing: 'ease-out' })
  }
})
