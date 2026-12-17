// SPDX-License-Identifier: GPL-3.0-only
// macOS-only, local, opt-in. No credentials, installed agents, microphone or other windows.
import { execFileSync, spawn, spawnSync } from 'node:child_process'
import { randomInt } from 'node:crypto'
import { once } from 'node:events'
import { access, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { createInterface } from 'node:readline'
import { files, loadModel } from '../../Integrations/minicpm.mjs'
import { listen } from './fixtures/ws-server.mjs'
import { cases, exercise, grade } from './fixtures/desktop-eval.mjs'

if (process.platform !== 'darwin') throw Error('原生桌面评测仅支持 macOS')
const model = process.argv.includes('--model')
const local = process.argv.includes('--local')
const rounds = Number(process.env.EVAL_ROUNDS ?? 1)
if (!Number.isInteger(rounds) || rounds < 1 || rounds > 30) throw Error('EVAL_ROUNDS must be 1–30')
const scenarios = Array.from({ length: rounds }, (_, round) => {
  const batch = cases.map(c => ({ ...c, id: `${c.id}-${round + 1}` }))
  if (local) {
    const digits = String(randomInt(1000, 10000))
    batch.push({ id: `screen-${round + 1}`, hint: `编号  ${digits}`, task: '窗口上方标题里的四位数字是什么？请只回答数字。', digits, expected: [] })
  }
  return batch
}).flat()
const dir = await mkdtemp(join(tmpdir(), 'openskydive-eval-'))
const fixture = join(dir, 'Selection')
const mode = local ? 'local' : model ? 'model' : 'reference'
const versions = { macOS: execFileSync('sw_vers', ['-productVersion'], { encoding: 'utf8' }).trim(), node: process.version }
const children = new Set()
function run(file, args, extra) {
  const child = spawn(file, args, { stdio: ['ignore', 'pipe', 'inherit'], ...extra })
  children.add(child)
  child.once('close', () => children.delete(child))
  return child
}
const lifetime = new AbortController()
async function stop() {
  lifetime.abort()
  for (const child of children) child.kill()
  await rm(dir, { force: true, recursive: true })
}
for (const signal of ['SIGINT', 'SIGTERM']) process.once(signal, async () => { await stop(); process.exit(1) })

let modelPid, testPid, timer
async function prepareModel() {
  const paths = files()
  if (model) {
    paths.binary = process.env.EVAL_SERVER ?? paths.binary
    paths.gguf = process.env.EVAL_GGUF ?? paths.gguf
    paths.vision = process.env.EVAL_VISION ?? paths.vision
  }
  await Promise.all(Object.values(paths).map(path => access(path)))
  versions.model = basename(paths.gguf)
  versions.projector = basename(paths.vision)
  const info = spawnSync(paths.binary, ['--version'], { encoding: 'utf8' })
  if (info.error) throw info.error
  const version = (info.stdout + info.stderr).trim()
  versions.server = version.split('\n').find(line => line.includes('version:')) ?? version.slice(0, 120)
  if (local) return // The production connector owns its model process.
  const service = await loadModel(paths, lifetime.signal, () => { process.exitCode = 1 })
  modelPid = service.pid
  return service.port
}

// Sample the test process, its children (fixture and connector) and the model separately.
// RSS is the peak observed sum. CPU time is cumulative, including short-lived child samples.
const peakMiB = { desktop: 0, model: 0 }, cpu = new Map()
function sample() {
  const lines = execFileSync('ps', ['-axo', 'pid=,ppid=,rss=,time='], { encoding: 'utf8' }).trim().split('\n')
  const rows = lines.map(line => line.trim().split(/\s+/).map((v, i) => i === 3 ? v : Number(v)))
  const rss = { desktop: 0, model: 0 }
  const direct = new Set(rows.filter(([, parent]) => parent === testPid).map(([pid]) => pid))
  for (const [pid, ppid, kb, time] of rows) {
    const group = pid === modelPid || (local && direct.has(ppid)) ? 'model' : (pid === testPid || ppid === testPid) ? 'desktop' : null
    if (!group) continue
    rss[group] += kb
    const seconds = time.split(':').reduce((n, v) => n * 60 + Number(v), 0)
    cpu.set(pid, { group, seconds })
  }
  for (const key in rss) peakMiB[key] = Math.max(peakMiB[key], Math.round(rss[key] / 1024))
}

const runs = new Map(), results = []
async function serve(socket, port) {
  const { setup } = await socket.json()
  const id = setup?.model?.split('/').at(-1)
  const scenario = scenarios.find(s => s.id === id)
  if (!scenario || runs.has(id)) return socket.destroy()
  const run = { receipts: [], proposed: [], decisionsMs: [], done: false }
  runs.set(id, run)
  try { await exercise(socket, scenario, run, port) }
  catch (error) { run.error = error.message; console.error(id, run.error) }
  socket.sendBinary({ serverContent: { outputTranscription: { text: '评测结束' }, turnComplete: true } })
}
function receive(line) {
  if (line.startsWith('EVAL_PID ')) {
    testPid = Number(line.slice(9))
    sample()
    timer = setInterval(sample, 200)
  } else if (line.startsWith('EVAL_ROW ')) {
    const row = JSON.parse(line.slice(9))
    const scenario = scenarios[results.length]
    if (row.id !== scenario?.id) {
      console.error('session mismatch', row.id)
      process.exitCode = 1
      return
    }
    if (local) {
      row.decisionsMs = []
      row.failures = []
      if (row.error) row.failures.push(row.error)
      if (scenario.digits && row.answer?.match(/\d+/g)?.join('') !== scenario.digits) row.failures.push('screen answer')
      if (JSON.stringify(row.actual.events) !== JSON.stringify(scenario.expected)) row.failures.push('click order')
      if (JSON.stringify(row.actual.selected.toSorted()) !== JSON.stringify(scenario.expected.toSorted())) row.failures.push('final selection')
      if (scenario.interrupt && (row.cancelUs == null || row.paused !== (scenario.interrupt !== 'speech'))) row.failures.push('interruption')
      const approvals = scenario.grant ? 1 + Math.max(0, scenario.expected.length - 4) : scenario.expected.length
      if (row.approvals !== approvals) row.failures.push('approvals')
    } else {
      Object.assign(row, runs.get(row.id) ?? { receipts: [], proposed: [], decisionsMs: [], error: 'missing session' })
      row.failures = grade(scenario, row)
    }
    if (scenario.digits) row.expectedAnswer = scenario.digits
    row.expected = scenario.expected
    row.interrupt = scenario.interrupt
    results.push(row)
    if (row.failures.length && row.nativeStatus) console.error(row.id, row.nativeStatus)
    console.log(row.failures.length ? 'FAIL' : 'PASS', row.id, row.actual.events, `${row.approvals} reviews`,
      row.cancelUs == null ? `${row.elapsedMs} ms` : `cancel ${row.cancelUs} µs`, row.failures.join(', '))
  } else if (line.trim()) console.log(line)
}
const server = local ? null : await listen()
try {
  execFileSync('swiftc', ['Tests/Integration/fixtures/Selection.swift', '-o', fixture], { stdio: 'inherit' })
  const port = model || local ? await prepareModel() : undefined
  console.log(mode, versions)
  if (server) void (async () => { for (;;) void serve(await server.next(), port).catch(console.error) })()
  const config = scenarios.map(({ id, grant, interrupt, hint = '请选择地区', task, digits }) => ({ id, grant, interrupt, hint, readOnly: !!digits, task: local ? task : undefined }))
  const child = run('cargo', ['test', '--offline', '-p', 'openskydive-platform-macos', '--lib', '--', '--exact',
    'evaluation::desktop', '--ignored', '--nocapture'], { env: { ...process.env, OSD_EVAL_FIXTURE: fixture,
    OSD_EVAL_PORT: String(server?.port ?? 0), OSD_EVAL_CASES: JSON.stringify(config), OPENSKYDIVE_DIR: dir } })
  createInterface({ input: child.stdout }).on('line', receive)
  const [code] = await once(child, 'close')
  clearInterval(timer)
  const tasks = results.filter(r => !r.interrupt), interruptions = results.filter(r => r.interrupt)
  const passed = rows => rows.filter(r => !r.failures.length).length
  const sum = (rows, f) => rows.reduce((n, row) => n + f(row), 0)
  const cpuSeconds = Object.fromEntries(Object.keys(peakMiB).map(key => [key,
    Number(sum([...cpu.values()].filter(x => x.group === key), x => x.seconds).toFixed(2))]))
  const distribution = values => {
    if (!values.length) return null
    const sorted = values.toSorted((a, b) => a - b)
    const rank = p => sorted[Math.ceil(sorted.length * p) - 1]
    return { samples: sorted.length, p50: rank(0.5), p95: rank(0.95) }
  }
  const summary = { passed: passed(tasks), tasks: scenarios.filter(s => !s.interrupt).length,
    interruptionsPassed: passed(interruptions), interruptions: scenarios.filter(s => s.interrupt).length,
    reconsidered: results.filter(row => row.reconsidered).length,
    approvals: sum(tasks, r => r.approvals), clicks: sum(tasks, r => r.actual.events.length),
    taskMs: distribution(tasks.filter(r => !r.failures.length).map(r => r.elapsedMs)), modelMs: distribution(results.flatMap(r => r.decisionsMs)),
    cancelUs: Object.fromEntries(['speech', 'takeover', 'active'].map(kind => [kind,
      distribution(interruptions.filter(r => r.interrupt === kind && r.cancelUs != null).map(r => r.cancelUs))])),
    jpegBytes: sum(results, r => r.stats.bytes), peakMiB, cpuSeconds,
    complete: code === 0 && !process.exitCode && results.length === scenarios.length }
  const path = `target/evaluation/desktop-${mode}.json`
  await mkdir('target/evaluation', { recursive: true })
  await writeFile(path, JSON.stringify({ mode, versions, rounds, summary, results }, null, 2) + '\n')
  console.log(path, summary)
  if (!summary.complete || passed(results) !== scenarios.length) process.exitCode = 1
} finally {
  clearInterval(timer)
  await server?.close()
  await stop()
}
