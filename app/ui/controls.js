// SPDX-License-Identifier: GPL-3.0-only
// A dedicated command line. No paths to submit(), the clipboard or the media bridge.
const $ = id => document.getElementById(id)

export function controlsPanel(command, titles) {
  const query = $('local-query')
  const list = $('matches')
  const actions = [...$('local-actions').querySelectorAll('[data-input]')]
  let panel, pending, selected
  const local = (kind, args = {}) => command('local', { kind, ...args })
  const current = (kind, args) => local(kind, { revision: panel.revision, ...args })
  $('controls-tab').onclick = () => { if (!panel) local('open') }
  $('read-window').onclick = () => local('delay')
  $('clear-window').onclick = () => command('stop')
  $('follow').onclick = () => current('follow', { enabled: !panel.following })
  const mic = $('local-mic')
  const heard = $('local-heard')
  const continuous = $('continuous')
  mic.onclick = () => current('listen', { enabled: mic.getAttribute('aria-pressed') !== 'true' })
  continuous.onclick = () => {
    if (pending && !continuous.hidden && !$('review').hidden) current('continuous', { intent: pending })
  }

  function search() {
    // Even before Rust answers, an edit must make an old approval inaccessible.
    $('review').hidden = true
    $('local-preview').disabled = true
    current('search', { text: query.value })
  }
  query.oninput = search
  for (const button of actions) {
    button.onclick = () => {
      if (!selected || query.value !== panel.query) return
      query.value = `${button.dataset.prefix} #${selected.number}${button.dataset.input === 'type' ? ' ' : ''}`
      search()
      query.focus()
    }
  }
  function choose(number) {
    if (panel.partial || panel.scrolling || query.value !== panel.query) return
    current('select', { number })
    query.focus()
  }
  function preview() {
    if (!selected || $('local-preview').disabled || query.value !== panel.query) return
    current('preview', { number: selected.number, query: query.value })
  }
  $('local-preview').onclick = preview
  query.onkeydown = event => {
    if (event.isComposing || !panel || panel.partial || panel.scrolling || panel.query !== query.value) return
    if (event.key === 'Enter') {
      event.preventDefault()
      if (event.repeat) return
      if (event.ctrlKey && pending && !$('review').hidden) command('confirm', pending)
      else if (!event.ctrlKey && !pending) preview()
    } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
      event.preventDefault()
      const rows = panel.rows
      if (!rows.length) return
      const step = event.key === 'ArrowDown' ? 1 : -1
      const index = selected ? rows.indexOf(selected) + step : step > 0 ? 0 : -1
      choose(rows[(index + rows.length) % rows.length].number)
    }
  }

  function option(row) {
    const entry = document.createElement('div')
    entry.id = `control-${row.number}`
    entry.setAttribute('role', 'option')
    entry.setAttribute('aria-selected', 'false')
    const cell = (style, text) => {
      const el = document.createElement('span')
      el.className = style
      el.textContent = text
      entry.append(el)
      return el
    }
    cell('caption number', `#${row.number}`)
    if (row.depth && !panel.query) cell('level', '· '.repeat(Math.min(5, row.depth)))
    cell('grow ellipsis', row.name || row.role).title = row.name
    cell('caption', row.actions.length ? row.role : `${row.role} · 只读`)
    entry.onclick = () => choose(row.number)
    return entry
  }

  return view => {
    const previous = panel
    panel = view.controls
    pending = view.pending
    $('controls').hidden = !panel
    $('controls-tab').setAttribute('aria-pressed', String(!!panel))
    $('capture').disabled = !!panel
    $('locale').disabled = $('copy-mcp').disabled = !!panel
    continuous.hidden = true
    $('confirm').textContent = '确认执行一次'
    if (!panel) {
      if (previous) {
        query.value = ''
        heard.textContent = heard.title = $('local-region').textContent = ''
        selected = null
        list.replaceChildren()
        $('window-title').textContent = ''
        $('window-title').title = ''
        $('review-action').textContent = ''
        $('review-text').textContent = ''
      }
      return
    }
    const fresh = previous?.revision !== panel.revision
    const loaded = !panel.scanning && panel.total > 0
    mic.disabled = !loaded
    $('read-window').classList.toggle('primary', !loaded && !panel.scanning)
    $('read-guide').hidden = panel.scanning
    // Never overwrite a keystroke that is still on its way to the engine.
    if (fresh || (view.listening && query.value === previous.query && panel.query !== previous.query)) query.value = panel.query
    const locked = panel.partial || panel.scrolling
    mic.setAttribute('aria-pressed', String(view.listening))
    $('local-mic-label').textContent = view.listening ? '结束语音' : '语音操控'
    heard.title = panel.transcript
    $('local-run').hidden = !panel.scrolling
    $('local-region').textContent = ''
    $('window-title').textContent = panel.scanning ? '正在读取窗口…' : panel.title || '未读取窗口'
    $('window-title').title = panel.title
    $('read-window').disabled = panel.scanning
    $('clear-window').hidden = !panel.scanning && !loaded
    $('follow').hidden = !loaded || panel.scrolling
    $('follow').disabled = locked
    $('follow').setAttribute('aria-pressed', String(panel.following))
    $('follow').textContent = panel.following ? '停止跟随' : '跟随指针'
    $('local-intro').hidden = loaded
    $('local-work').hidden = !loaded
    if (!loaded) {
      heard.textContent = '麦克风未开启。控件列表出现后，点「语音操控」或按右侧快捷键。'
      $('review-action').textContent = ''
      $('review-text').textContent = ''
      list.replaceChildren()
      selected = null
      return
    }
    heard.textContent = view.listening ? panel.transcript || (panel.partial ? '正在识别…' : '试说「滚动窗口」或「把输入框改成上海」')
      : '本机普通话 · 试说「滚动窗口」「把输入框改成上海」'
    if (fresh || !previous.total || (!panel.query !== !previous.query) || panel.rows.length !== previous.rows.length ||
        panel.rows.some((row, i) => row.number !== previous.rows[i].number)) {
      list.replaceChildren(...panel.rows.map(option))
      list.scrollTop = 0
    }
    $('local-empty').hidden = !!panel.rows.length
    if (!panel.rows.length) $('local-empty').textContent = panel.action === 'replace' ? '请指定一个可编辑的单行输入框'
      : ['scrollUp', 'scrollDown'].includes(panel.action) ? '此窗口未提供可用的滚动区' : '未找到控件，试试其他名称或动作'
    $('match-count').textContent = `${panel.rows.length} / ${panel.total}${panel.truncated ? '（部分）' : ''}`
    selected = panel.rows.find(row => row.number === panel.selected)
    list.querySelector('[aria-selected=true]')?.setAttribute('aria-selected', 'false')
    query.removeAttribute('aria-activedescendant')
    if (panel.scrolling) {
      $('local-region').textContent = `仅滚动 #${selected.number} ${selected.name || selected.role}`
    } else if (selected) {
      const row = $(`control-${selected.number}`)
      row.setAttribute('aria-selected', 'true')
      query.setAttribute('aria-activedescendant', row.id)
      row.scrollIntoView({ block: 'nearest' })
    }
    for (const button of actions) {
      button.disabled = locked || !selected?.actions.includes(button.dataset.input) || panel.following || !!pending
    }
    $('local-hint').textContent = panel.partial ? '识别中 · 仅预演' : pending ? 'Ctrl + 回车确认一次' : '↑ ↓ 选择　回车预览'
    $('local-preview').textContent = panel.action === 'highlight' ? '高亮' : `预览${titles[panel.action]}`
    $('local-preview').disabled = locked || !selected || panel.following || !!pending || query.value !== panel.query
    if (pending && selected) {
      $('review').hidden = locked || panel.query !== query.value
      continuous.hidden = !view.listening || !['scrollUp', 'scrollDown'].includes(pending.action)
      let title = titles[pending.action]
      if (pending.action === 'scrollDown') $('confirm').textContent = '向下滚一次'
      if (pending.action === 'scrollUp') $('confirm').textContent = '向上滚一次'
      if (pending.action === 'replace') {
        const clear = pending.text === ''
        title = clear ? '清空输入框' : '替换整框'
        const old = pending.expected ? `仅当全文为「${pending.expected}」` : ''
        $('review-text').textContent = clear ? old || '删除全部内容' : `${old ? old + '，' : ''}改为「${pending.text}」`
        $('confirm').textContent = clear ? '确认清空' : '确认替换'
      }
      $('review-action').textContent = `${title} · #${selected.number} ${selected.name || selected.role}`
    }
    if (!panel.scrolling && (fresh || !previous.total || (previous.following && !panel.following) || pending)) query.focus()
  }
}
