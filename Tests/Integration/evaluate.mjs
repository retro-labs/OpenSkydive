// SPDX-License-Identifier: GPL-3.0-only
// macOS-only, local, opt-in. No credentials, installed agents, microphone or other windows.
import { execFileSync, spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { access, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { homedir, tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { createInterface } from 'node:readline'
import { listen } from './fixtures/ws-server.mjs'
import { cases, exercise, grade } from './fixtures/desktop-eval.mjs'

if (process.platform !== 'darwin') throw Error('原生桌面评测仅支持 macOS')
const model = process.argv.includes('--model')
const rounds = Number(process.env.EVAL_ROUNDS ?? 1)
if (!Number.isInteger(rounds) || rounds < 1 || rounds > 30) throw Error('EVAL_ROUNDS must be 1–30')
const scenarios = Array.from({ length: rounds }, (_, round) => cases.map(c => ({ ...c, id: `${c.id}-${round + 1}` }))).flat()
const dir = await mkdtemp(join(tmpdir(), 'openskydive-eval-'))
const fixture = join(dir, 'Selection')
const mode = model ? 'model' : 'reference'
const versions = { macOS: execFileSync('sw_vers', ['-productVersion'], { encoding: 'utf8' }).trim(), node: process.version }
const children = new Set()
function run(file, args, extra) {
  const child = spawn(file, args, { stdio: ['ignore', 'pipe', 'inherit'], ...extra })
  children.add(child)
  child.once('close', () => children.delete(child))
  return child
}
async function stop() {
  for (const child of children) child.kill()
  await rm(dir, { force: true, recursive: true })
}
for (const signal of ['SIGINT', 'SIGTERM']) process.once(signal, async () => { await stop(); process.exit(1) })

let modelPid, testPid, timer
async function loadModel() {
  const weights = join(homedir(), 'Models/MiniCPM-o-4_5-gguf')
  const binary = process.env.EVAL_SERVER ?? '/Applications/Ollama.app/Contents/Resources/llama-server'
  const gguf = process.env.EVAL_GGUF ?? join(weights, 'MiniCPM-o-4_5-Q4_K_M.gguf')
  const vision = process.env.EVAL_VISION ?? join(weights, 'vision/MiniCPM-o-4_5-vision-F16.gguf')
  await Promise.all([binary, gguf, vision].map(path => access(path)))
  versions.model = basename(gguf)
  versions.projector = basename(vision)
  const info = spawnSync(binary, ['--version'], { encoding: 'utf8' })
  if (info.error) throw info.error
  const version = (info.stdout + info.stderr).trim()
  versions.server = version.split('\n').find(line => line.includes('version:')) ?? version.slice(0, 120)
  const child = run(binary, ['--offline', '--host', '127.0.0.1', '--port', '0', '--no-webui', '--parallel', '1',
    '-c', '4096', '-m', gguf, '--mmproj', vision, '--chat-template', 'chatml'], { stdio: ['ignore', 'ignore', 'pipe'] })
  modelPid = child.pid
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(Error('local model startup timeout')), 90000)
    const fail = error => { clearTimeout(timeout); reject(error) }
    child.once('error', fail)
    child.once('exit', () => fail(Error('local model exited before listening')))
    createInterface({ input: child.stderr }).on('line', line => {
      const port = line.match(/listening on http:\/\/127\.0\.0\.1:(\d+)/)?.[1]
      if (port) { clearTimeout(timeout); resolve(Number(port)) }
      if (/failed|error|abort/i.test(line)) console.error(line.slice(0, 240))
    })
  })
}

// Sample the test process, its children (fixture and connector) and the model separately.
// RSS is the peak observed sum. CPU time is cumulative, including short-lived child samples.
const peakMiB = { desktop: 0, model: 0 }, cpu = new Map()
function sample() {
  const lines = execFileSync('ps', ['-axo', 'pid=,ppid=,rss=,time='], { encoding: 'utf8' }).trim().split('\n')
  const rows = lines.map(line => line.trim().split(/\s+/).map((v, i) => i === 3 ? v : Number(v)))
  const rss = { desktop: 0, model: 0 }
  for (const [pid, ppid, kb, time] of rows) {
    const group = pid === modelPid ? 'model' : (pid === testPid || ppid === testPid) ? 'desktop' : null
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
    Object.assign(row, runs.get(row.id) ?? { receipts: [], proposed: [], decisionsMs: [], error: 'missing session' })
    row.failures = grade(scenario, row)
    row.expected = scenario.expected
    row.interrupt = scenario.interrupt
    results.push(row)
    if (row.failures.length && row.nativeStatus) console.error(row.id, row.nativeStatus)
    console.log(row.failures.length ? 'FAIL' : 'PASS', row.id, row.actual.events, `${row.approvals} reviews`,
      row.cancelUs == null ? `${row.elapsedMs} ms` : `cancel ${row.cancelUs} µs`, row.failures.join(', '))
  } else if (line.trim()) console.log(line)
}
const server = await listen()
try {
  execFileSync('swiftc', ['Tests/Integration/fixtures/Selection.swift', '-o', fixture], { stdio: 'inherit' })
  const port = model ? await loadModel() : undefined
  console.log(mode, versions)
  void (async () => { for (;;) void serve(await server.next(), port).catch(console.error) })()
  const config = scenarios.map(({ id, grant, interrupt, hint = '请选择地区' }) => ({ id, grant, interrupt, hint }))
  const child = run('cargo', ['test', '--offline', '-p', 'openskydive-platform-macos', '--lib', '--', '--exact',
    'evaluation::desktop', '--ignored', '--nocapture'], { env: { ...process.env, OSD_EVAL_FIXTURE: fixture,
    OSD_EVAL_PORT: String(server.port), OSD_EVAL_CASES: JSON.stringify(config), OPENSKYDIVE_DIR: dir } })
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
  await server.close()
  await stop()
}
