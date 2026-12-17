// SPDX-License-Identifier: GPL-3.0-only
// No existing browser profile, documents, real network services or personal accounts.
import { execFileSync, spawn } from 'node:child_process'
import { randomInt } from 'node:crypto'
import { once } from 'node:events'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { createInterface } from 'node:readline'
import { pathToFileURL } from 'node:url'

if (process.platform !== 'darwin') throw Error('跨应用评测需要 macOS')
const apps = { Finder: '/System/Library/CoreServices/Finder.app', Numbers: '/Applications/Numbers.app', Chrome: '/Applications/Google Chrome.app' }
const versions = Object.fromEntries(Object.entries(apps).map(([name, path]) => [name,
  execFileSync('/usr/libexec/PlistBuddy', ['-c', 'Print :CFBundleShortVersionString', `${path}/Contents/Info.plist`], { encoding: 'utf8' }).trim()]))
const options = ['NORTH', 'SOUTH', 'EAST', 'WEST']
const expected = process.argv[2] || options[randomInt(options.length)]
if (!options.includes(expected)) throw Error('expected NORTH, SOUTH, EAST or WEST')
const dir = await mkdtemp(join(tmpdir(), 'OSDRun'))
const marker = basename(dir)
const folder = join(dir, `Inbox${marker}`)
const file = join(dir, 'form.html')
let chrome, row
try {
  await mkdir(folder)
  await writeFile(join(folder, `Table${marker}.csv`), `Order,Destination,Quantity\nA102,ZONE ${expected},1\n`)
  await writeFile(file, `<!doctype html><title>Form${marker}</title><meta charset="utf-8">
    <style>body{font:24px system-ui;padding:70px}label{display:block;padding:12px}input{width:22px;height:22px}</style>
    <h2>Destination</h2>${options.map(name => `<label><input type="checkbox" aria-label="${name}"> ${name}</label>`).join('')}`)
  const child = spawn('cargo', ['test', '--offline', '-p', 'openskydive-platform-macos', '--lib', '--', '--exact',
    'evaluation::apps::cross_window', '--ignored', '--nocapture'], { env: { ...process.env, OSD_APPS_DIR: dir, OPENSKYDIVE_DIR: dir }, stdio: ['ignore', 'pipe', 'inherit'] })
  createInterface({ input: child.stdout }).on('line', line => {
    if (line === 'OPEN_BROWSER') {
      chrome = spawn(`${apps.Chrome}/Contents/MacOS/Google Chrome`, [`--user-data-dir=${join(dir, 'profile')}`, '--no-first-run',
        '--no-default-browser-check', '--disable-background-networking', '--force-renderer-accessibility', '--window-size=680,570',
        `--app=${pathToFileURL(file).href}`], { stdio: 'ignore' })
    } else if (line.startsWith('APPS_ROW ')) row = JSON.parse(line.slice(9))
    else console.log(line)
  })
  const [code] = await once(child, 'close')
  const pass = code === 0 && row?.selected?.length === 1 && row.selected[0] === expected && row.approvals === 1
  const report = { versions, expected, row, pass }
  console.log(report)
  await mkdir('target/evaluation', { recursive: true })
  await writeFile('target/evaluation/real-apps.json', JSON.stringify(report, null, 2) + '\n')
  if (!pass) process.exitCode = 1
} finally {
  if (chrome && chrome.exitCode === null && !chrome.signalCode) { chrome.kill(); await once(chrome, 'close') }
  await rm(dir, { recursive: true, force: true, maxRetries: 3 })
}
