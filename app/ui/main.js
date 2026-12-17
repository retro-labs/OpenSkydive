// SPDX-License-Identifier: GPL-3.0-only
// The engine owns the session; the webview owns the draft and local media presentation.
import { duplexPanel } from './duplex.js'
import { controlsPanel } from './controls.js'

const { invoke } = window.__TAURI__.core
const { listen } = window.__TAURI__.event

const $ = id => document.getElementById(id)
const command = (type, value) => invoke('command', { command: value === undefined ? { type } : { type, value } })
const titles = { highlight: '圈出位置', click: '点击控件', type: '插入文字', replace: '替换整框', scrollUp: '向上滚动', scrollDown: '向下滚动' }
const engines = { minicpm: 'MiniCPM-o', gemini: 'Gemini', openai: 'OpenAI', comni: 'Comni' }
const draft = $('draft')
const dialog = $('connect')
const engine = $('realtime')

let view
let prefix = ''
let shownImage
let height = 0
let sessions = []
let folder = ''
// The key the user typed for the chosen service. The engine never sends it back.
let key = ''

function element(tag, className, text) {
  const node = document.createElement(tag)
  if (className) node.className = className
  node.textContent = text
  return node
}

function fit() {
  const open = [dialog, engine].find(candidate => candidate.open)
  const needed = Math.min(screen.availHeight - 80, Math.max($('app').offsetHeight, open ? open.scrollHeight + 48 : 0))
  if (needed === height) return
  height = needed
  invoke('fit', { height: needed, viewport: window.innerHeight })
}

function renderPhase() {
  const demo = view.client === 'demo'
  const { state, text, reply, error } = view.phase
  const nodes = {
    idle: () => [
      element('div', 'headline', demo ? '试试中途改口' : '已连接，可以输入指令'),
      element('div', 'caption', demo ? '发送后 3 秒内可替换内容。连接 Agent 后使用真实会话。' : '取点后可附带目标描述。桌面操作默认逐步确认。')
    ],
    running: () => {
      const row = element('div', 'row')
      row.append(element('span', 'spinner'), element('span', 'grow', text))
      return [row]
    },
    completed: () => [element('div', 'reply', reply)],
    stopped: () => [element('div', '', '已停止本地任务')],
    failed: () => [element('div', 'error reply', error)]
  }
  $('phase').replaceChildren(...nodes[state]())
}

async function renderTarget(target) {
  $('pick-bar').hidden = !!target
  $('target').hidden = !target
  $('pick-hint').textContent = view.captureEnabled ? '将读取指针周围的画面和文字' : '只记录位置与可用的控件信息，截图已关闭'
  if (!target) {
    shownImage = undefined
    $('manual-text').value = ''
    return
  }
  $('target-description').textContent = target.description
  $('sampling').hidden = !view.sampling
  $('preview').hidden = !target.hasImage
  $('preview-words').textContent = target.words || '没有识别到文字'
  $('include-target').checked = view.includeTarget
  $('include-target').disabled = view.client === 'demo'
  $('with-image-label').hidden = !target.hasImage
  $('with-image').checked = view.withImage
  $('with-image').disabled = view.sharing
  $('share').textContent = view.sharing ? '撤销 MCP 共享' : '共享给 MCP'
  $('share').disabled = view.sampling
  $('allow-input').checked = view.allowsInput
  $('manual').hidden = !view.allowsInput || !!view.pending
  if (target.hasImage && shownImage !== target.id) {
    shownImage = target.id
    const jpeg = await invoke('image')
    if (shownImage !== target.id) return
    URL.revokeObjectURL($('preview-image').src)
    $('preview-image').src = URL.createObjectURL(new Blob([jpeg], { type: 'image/jpeg' }))
  }
}

function renderComposer() {
  const demo = view.client === 'demo'
  const live = view.client === 'live'
  const running = view.phase.state === 'running'
  const empty = !draft.value.trim()
  const dictating = view.listening && !view.live
  // The live session runs on the chosen service, connected or still connecting.
  const remote = view.live && !!view.realtime
  $('voice').textContent = dictating ? '结束听写' : '听写'
  $('voice').classList.toggle('recording', dictating)
  // A chosen service is named on the button, so it is clear before pressing where the sound goes.
  $('live').textContent = view.live ? '结束实时' : view.realtime ? `实时 · ${engines[view.realtime.provider]}` : '实时语音'
  $('live').classList.toggle('recording', view.live)
  draft.placeholder = !remote ? (view.live ? '说「停」打断，说「发送」提交' : dictating ? '正在听写…' : '输入指令，按回车发送')
    : view.realtime.provider === 'minicpm' ? '询问屏幕内容，或输入要勾选的项目'
    : view.realtime.streaming ? '实时模型在听，也可以直接输入' : '正在接通实时模型…'
  // The model does not write into the draft, so it stays the user's.
  draft.disabled = view.listening && !remote
  const localTask = remote && view.realtime.provider === 'minicpm'
  $('queue').hidden = localTask || !(running && live)
  $('queue').disabled = empty
  $('send').textContent = localTask ? (view.realtime.localPending ? '替换任务' : '发给本机') : running ? (live ? '改口' : demo ? '替换' : '等待') : '发送'
  $('send').disabled = empty || (localTask ? !view.realtime.streaming : view.busy || view.sampling || (running && !demo && !live))
  $('stop').disabled = view.busy
}

function renderDesktop() {
  const live = view.realtime
  const desktop = live?.desktop
  const visible = live?.streaming && desktop && live.provider !== 'comni'
  $('remote-state').hidden = !visible
  if (!visible) return
  const { stats, controls, paused, grantWindow, remaining, job } = desktop
  const mode = paused ? '已接管 · 通话继续' : remaining ? `连续选择 · 还可选 ${remaining} 项` : '逐步确认'
  $('remote-summary').textContent = [mode, desktop.plan, job, live.shareControls && !paused && `控件 ${controls}`].filter(Boolean).join(' · ')
  $('take-over').textContent = paused ? '恢复单步' : '我来接管'
  $('remote-stats').textContent = live.sees ? [
    stats.streaming ? `连续视频 ${stats.videoFrames} 帧` : '定时截图', `已发 ${stats.frames} 帧`, `去重 ${stats.skipped} 帧`, `采集 P95 ${stats.captureP95Ms} ms`,
    stats.steps && `执行与刷新 P95 ${stats.stepP95Ms} ms`, stats.failures && `捕获失败 ${stats.failures} 次`,
    live.shareControls && stats.treeMisses && `控件不可用 ${stats.treeMisses} 次`
  ].filter(Boolean).join(' · ') : '仅声音'
  $('grant-offer').hidden = !grantWindow || !!remaining || !view.pending || paused
  $('grant-scope').textContent = grantWindow ? `限「${grantWindow}」${desktop.plan ? '计划内的复选框' : '当前可见的复选框和单选按钮'}，60 秒内有效。说话、手动点击、滚轮或按键可结束授权。` : ''
}

function render(next) {
  const heard = view?.listening && view.live === next.live
  view = next
  const remote = view.live && !!view.realtime
  // Shown only once the microphone really goes out.
  const streaming = !!view.realtime?.streaming
  $('client').textContent = view.title
  $('session').textContent = view.client === 'demo' ? '离线回显 · 不会发送给外部服务' : view.sessionId
  $('open-connect').disabled = view.phase.state === 'running' || view.busy
  $('locale').value = view.locale
  $('capture').checked = view.captureEnabled
  renderTarget(view.target)
  renderPhase()
  $('review').hidden = !view.pending
  if (view.pending) {
    $('review-action').textContent = titles[view.pending.action]
    $('review-text').textContent = view.pending.text ?? ''
  }
  // What is heard appends to whatever the draft held when this way of listening started.
  if (!view.controls && view.listening) {
    if (!heard) prefix = draft.value
    if (!remote) draft.value = prefix + view.dictation
  }
  renderComposer()
  renderDesktop()
  // Before a successful read, show the engine's instructions or error next to the read button.
  const needsWindow = view.controls?.total === 0
  $('local-status').textContent = needsWindow ? view.status : ''
  $('status').textContent = needsWindow ? '仅在本机读取控件，不截图，不连接 Agent。' : view.status
  $('streaming').hidden = !streaming
  if (streaming) $('streaming').textContent = view.realtime.provider === 'minicpm' ? '本机识别 · 屏幕 → MiniCPM-o' : `${view.realtime.sees ? '声音和屏幕' : '声音'} → ${view.realtime.title}`
  $('connecting').hidden = !view.connecting
  renderConnect()
  renderDuplex(view)
  renderControls(view)
  fit()
}

// The live session keeps listening after a send, so what it appends to starts over too.
function clearDraft() {
  draft.value = prefix = ''
}

async function send() {
  const localSession = view.realtime?.localSession ?? null
  if (await invoke('submit', { text: draft.value, localSession })) clearDraft()
  renderComposer()
  draft.focus()
}

async function queue() {
  if (await invoke('revise', { mode: 'queue', text: draft.value })) clearDraft()
  renderComposer()
}

function closeMenu() {
  $('settings').open = false
}

// Connection dialog

function kind() {
  return $('kind').value
}

function access() {
  const session = sessions[$('live-session').value]
  switch (kind()) {
    case 'demo': return { kind: 'demo' }
    case 'live': return session && { kind: 'live', host: session.host, sessionId: session.sessionId }
    case 'workbuddy': return $('token').value && { kind: 'workbuddy', token: $('token').value }
    default: return folder && { kind: kind(), cwd: folder }
  }
}

function renderConnect() {
  const shown = ['demo', 'live', 'workbuddy'].includes(kind()) ? kind() : 'acp'
  for (const panel of dialog.querySelectorAll('[data-kind]')) panel.hidden = panel.dataset.kind !== shown
  $('folder').textContent = folder || '未选择工作目录'
  $('do-connect').disabled = !access() || view.connecting
  for (const control of dialog.querySelectorAll('select, input, #refresh, #choose-folder, #cancel-connect')) {
    control.disabled = view.connecting
  }
}

async function refresh() {
  sessions = []
  let message = ''
  try {
    sessions = await invoke('sessions')
    if (!sessions.length) message = '未找到会话，请确认宿主已加载插件。'
  } catch (error) { message = String(error) }
  const options = sessions.map((session, index) =>
    new Option(`${session.title}  ${session.sessionId} ${session.running ? '· 忙碌' : ''}`, index))
  $('live-session').replaceChildren(new Option('请选择会话', ''), ...options)
  if (kind() === 'live') $('connect-message').textContent = message
  renderConnect()
}

async function connect() {
  try {
    await invoke('connect', { access: access() })
    draft.value = ''
    dialog.close()
  } catch (error) { $('connect-message').textContent = String(error) }
}

$('open-connect').onclick = () => {
  $('connect-message').textContent = ''
  dialog.showModal()
  invoke('modal', { open: true })
  refresh()
  fit()
}
dialog.onclose = () => {
  invoke('modal', { open: false })
  fit()
  draft.focus()
}
dialog.oncancel = event => { if (view.connecting) event.preventDefault() }
$('cancel-connect').onclick = () => dialog.close()
$('refresh').onclick = refresh
$('kind').onchange = () => {
  $('connect-message').textContent = ''
  $('token').value = ''
  renderConnect()
}
$('live-session').onchange = renderConnect
$('token').oninput = renderConnect
$('choose-folder').onclick = async () => {
  folder = await invoke('choose_folder') ?? folder
  renderConnect()
}
$('connect-form').onsubmit = event => {
  event.preventDefault()
  connect()
}

// Engine of the live voice session

function renderEngine() {
  const provider = $('rt-provider').value
  const mode = !provider ? 'local' : provider === 'minicpm' ? 'minicpm' : 'remote'
  for (const panel of engine.querySelectorAll('[data-engine]')) panel.hidden = panel.dataset.engine !== mode
  $('rt-save').disabled = mode === 'remote' && !$('rt-key').value.trim()
  fit()
}

$('open-realtime').onclick = () => {
  closeMenu()
  const chosen = view.realtime
  $('rt-provider').value = chosen?.provider ?? ''
  $('rt-key').value = chosen ? key : ''
  $('rt-model').value = chosen?.model ?? ''
  $('rt-base').value = chosen?.baseUrl ?? ''
  $('rt-select').checked = chosen?.provider === 'minicpm' && chosen.acts
  $('rt-acts').checked = chosen?.provider !== 'minicpm' && !!chosen?.acts
  $('rt-controls').checked = !!chosen?.shareControls
  $('rt-share-reply').checked = !!chosen?.shareAgentReply
  engine.showModal()
  invoke('modal', { open: true })
  renderEngine()
}
engine.onclose = () => {
  invoke('modal', { open: false })
  fit()
  draft.focus()
}
$('rt-cancel').onclick = () => engine.close()
$('rt-provider').onchange = () => {
  $('rt-select').checked = $('rt-acts').checked = false
  $('rt-key').value = ''
  $('rt-controls').checked = false
  $('rt-share-reply').checked = false
  renderEngine()
}
$('rt-key').oninput = renderEngine
$('rt-base').oninput = () => {
  $('rt-share-reply').checked = false
  $('rt-controls').checked = false
}
$('realtime-form').onsubmit = event => {
  event.preventDefault()
  const provider = $('rt-provider').value
  key = provider ? $('rt-key').value.trim() : ''
  command('realtime', provider === 'minicpm' ? { provider, key: '', acts: $('rt-select').checked, shareControls: $('rt-select').checked } : provider ? {
    provider, key, model: $('rt-model').value.trim(), baseUrl: $('rt-base').value.trim(), acts: $('rt-acts').checked,
    shareControls: $('rt-controls').checked, shareAgentReply: $('rt-share-reply').checked
  } : null)
  engine.close()
}

// Main window

$('composer').onsubmit = event => {
  event.preventDefault()
  send()
}
draft.oninput = renderComposer
$('queue').onclick = queue
$('stop').onclick = () => command('stop')
$('voice').onclick = () => command('toggleVoice')
$('live').onclick = () => command('toggleLive')
$('schedule-pick').onclick = () => command('schedulePick')
$('annotate').onclick = () => command('annotate')
$('clear-target').onclick = () => command('clearTarget')
$('include-target').onchange = event => command('includeTarget', event.target.checked)
$('with-image').onchange = event => command('withImage', event.target.checked)
$('share').onclick = () => command('toggleShare')
$('allow-input').onchange = event => command('allowInput', event.target.checked)
$('manual-action').onchange = () => {
  const typing = $('manual-action').value === 'type'
  $('manual-text').hidden = !typing
  $('manual-hint').hidden = typing
}
$('preview-step').onclick = () => {
  const action = $('manual-action').value
  command('propose', { action, text: action === 'type' ? $('manual-text').value : null })
}
$('reject').onclick = () => command('reject')
$('grant').onclick = () => { if (view.pending) command('grant', view.pending) }
$('take-over').onclick = () => command(view.realtime?.desktop?.paused ? 'resumeRemote' : 'takeOver')
$('confirm').onclick = () => command('confirm', view.pending)
$('locale').onchange = event => command('locale', event.target.value)
$('capture').onchange = event => {
  command('capture', event.target.checked)
  closeMenu()
}
$('check-accessibility').onclick = () => {
  command('checkAccessibility')
  closeMenu()
}
$('copy-mcp').onclick = () => {
  command('copyMcpConfig')
  closeMenu()
}
document.addEventListener('pointerdown', event => {
  if (!$('settings').contains(event.target)) closeMenu()
})
window.addEventListener('keydown', event => {
  if (event.key === 'Escape' && !dialog.open && !engine.open) {
    closeMenu()
    command('stop')
  }
})

new ResizeObserver(fit).observe($('app'))
new ResizeObserver(fit).observe(dialog)
new ResizeObserver(fit).observe(engine)

const environment = await invoke('environment')
document.body.classList.toggle('mac', environment.macos)
const renderDuplex = await duplexPanel(environment.macos, command)
const renderControls = controlsPanel(command, titles)
for (const key of document.querySelectorAll('kbd[data-key]')) key.textContent = environment.keys[key.dataset.key]
$('check-accessibility').hidden = !environment.macos

await listen('view', event => render(event.payload))
await listen('draft', event => {
  if (!draft.value) draft.value = event.payload
  renderComposer()
})
await listen('send', send)
render(await invoke('view'))
draft.focus()
