// SPDX-License-Identifier: GPL-3.0-only
// The engine owns capture and the call. This panel only probes readiness and renders media.
const $ = id => document.getElementById(id)
const { invoke } = window.__TAURI__.core
const { listen } = window.__TAURI__.event
const labels = {
  checking: '正在检查本机服务', ready: '本机模型已就绪', warming: '正在加载模型',
  occupied: '模型正在使用中', offline: '本机服务未运行', unavailable: '服务暂不可用'
}
const privacy = $('video-info').textContent

// Schedule samples on the output clock, not the timing of individual IPC callbacks.
// Closing the context discards the whole queue, including sources not started yet.
class Speaker {
  open() {
    this.close()
    const audio = this.audio = new AudioContext()
    this.next = 0
    audio.resume().catch(() => {
      if (audio === this.audio) $('video-status').textContent = '无法播放语音，请检查声音输出设备'
    })
  }

  play(base64) {
    const audio = this.audio
    if (!audio || !base64 || this.next > audio.currentTime + 3) return
    const raw = atob(base64)
    if (!raw.length || raw.length % 4) return
    const bytes = new Uint8Array(raw.length)
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i)
    const samples = new Float32Array(bytes.buffer)
    const buffer = audio.createBuffer(1, samples.length, 24000)
    buffer.copyToChannel(samples, 0)
    const source = audio.createBufferSource()
    source.buffer = buffer
    source.connect(audio.destination)
    if (this.next < audio.currentTime || !this.next) this.next = audio.currentTime + 0.16
    source.start(this.next)
    this.next += buffer.duration
  }

  close() {
    this.audio?.close()
    this.audio = null
  }
}

export async function duplexPanel(macos, command) {
  const speaker = new Speaker()
  const action = $('video-action')
  const preview = $('desktop-frame')
  const status = $('video-status')
  const check = $('check-model')
  const elapsed = $('elapsed')
  const tabs = [$('assistant-tab'), $('video-tab')]
  let selected = false
  let active = false
  let streamId, url, timer, nextProbe
  let probeId = 0
  let availability = 'checking'
  let launchUntil = 0
  let starting = false

  function dispose() {
    speaker.close()
    clearInterval(timer)
    elapsed.hidden = true
    streamId = null
    preview.hidden = true
    preview.removeAttribute('src')
    $('standby').hidden = false
    if (url) URL.revokeObjectURL(url)
    url = null
  }

  await listen('playback', ({ payload: [tag, data] }) => {
    if (streamId && tag === streamId) speaker.play(data)
  })
  await listen('preview', ({ payload: [tag, jpeg] }) => {
    if (!streamId || tag !== streamId) return
    if (url) URL.revokeObjectURL(url)
    const raw = atob(jpeg)
    const bytes = new Uint8Array(raw.length)
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i)
    preview.src = url = URL.createObjectURL(new Blob([bytes], { type: 'image/jpeg' }))
    preview.hidden = false
    $('standby').hidden = true
  })

  function paint() {
    const pending = availability === 'checking' || availability === 'warming'
    const running = active || starting
    $('availability').textContent = running ? (streamId ? '本机对话中' : '正在连接模型') : labels[availability]
    $('indicator').dataset.state = running ? (streamId ? 'ready' : 'warming') : availability
    $('stage-caption').textContent = running ? (streamId ? '正在获取画面…' : '正在准备会话…') : '尚未共享屏幕'
    check.hidden = running || !macos
    check.disabled = pending
    $('video-info').textContent = !macos ? '当前平台尚不支持麦克风采集。' : availability === 'offline' && !running
      ? '启动本机脚本 ~/.comni/local/start.command。模型就绪后再选择是否共享。' : privacy
    action.disabled = starting || !macos || (!active && (pending || availability === 'occupied'))
    action.classList.toggle('end', active)
    action.textContent = active ? (streamId ? '结束共享' : '取消连接') : starting ? '正在连接…'
      : availability === 'offline' ? '启动 Comni' : availability === 'unavailable' ? '重新检查' : '开始共享'
    tabs[0].disabled = running
    $('open-realtime').disabled = running
  }

  function cancelProbe() {
    ++probeId
    clearTimeout(nextProbe)
  }

  async function probe() {
    cancelProbe()
    const id = probeId
    const result = await invoke('comni_status').catch(() => 'unavailable')
    if (id !== probeId) return
    const launching = launchUntil > Date.now() && result === 'offline'
    availability = launching ? 'warming' : result
    if (!launching) launchUntil = 0
    paint()
    if (availability === 'warming' || availability === 'occupied') nextProbe = setTimeout(probe, 1500)
  }

  function refresh() {
    availability = macos ? 'checking' : 'unavailable'
    paint()
    if (macos) probe()
  }

  function select(video) {
    selected = video
    tabs[0].setAttribute('aria-pressed', String(!video))
    tabs[1].setAttribute('aria-pressed', String(video))
    $('assistant').hidden = $('composer').hidden = $('status').hidden = video
    $('video').hidden = status.hidden = !video
    $('settings').open = false
    if (video) {
      status.textContent = '仅连接 127.0.0.1:8006 · 建议佩戴耳机'
      refresh()
    } else {
      cancelProbe()
      $('draft').focus()
    }
  }
  tabs[0].onclick = () => select(false)
  tabs[1].onclick = () => { if (!selected) select(true) }
  check.onclick = refresh
  action.onclick = async () => {
    if (active) {
      await command('endDuplex')
      return
    }
    if (availability === 'unavailable') return refresh()
    if (availability === 'offline') {
      cancelProbe()
      const id = probeId
      availability = 'warming'
      paint()
      try {
        await invoke('open_comni')
        launchUntil = Date.now() + 90000
        if (id === probeId) probe()
      } catch (error) {
        if (id !== probeId) return
        status.textContent = String(error)
        refresh()
      }
      return
    }
    starting = true
    paint()
    try {
      // WebKit requires playback to be unlocked by the user's own gesture.
      speaker.open()
      await command('toggleDuplex')
      // A repeated refusal can leave the view identical, with no new event to paint.
      const current = await invoke('view')
      if (starting && !current.live) {
        starting = false
        dispose()
        status.textContent = current.status
        refresh()
      }
    } catch (error) {
      starting = false
      dispose()
      status.textContent = String(error)
      paint()
    }
  }
  window.addEventListener('pagehide', () => {
    cancelProbe()
    if (active || starting) command('endDuplex')
    dispose()
  })

  return view => {
    const wasActive = active
    active = view.live && view.realtime?.provider === 'comni'
    tabs[1].disabled = !selected && (view.listening || !!view.pending || view.phase.state === 'running')
    if (!selected) return
    if (!active && (view.listening || view.pending || view.phase.state === 'running')) {
      select(false)
    }
    if (!active && !wasActive) return
    starting = false
    status.textContent = view.status
    if (!active) {
      dispose()
      if (selected) refresh()
      else paint()
      return
    }
    if (view.realtime.streamId && !streamId) {
      streamId = view.realtime.streamId
      const start = performance.now()
      elapsed.hidden = false
      const tick = () => {
        const seconds = Math.floor((performance.now() - start) / 1000)
        elapsed.textContent = [Math.floor(seconds / 60), seconds % 60].map(v => String(v).padStart(2, '0')).join(':')
      }
      tick()
      timer = setInterval(tick, 1000)
    }
    paint()
  }
}
