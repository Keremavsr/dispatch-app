// Bellyflop bench: the same small computer jobs, run by a cheap model through Bellyflop, scored for success, time,
// steps and cost, and compared with the last run. Run it after a change to see that it really helped.
//
//   node bench/run.mjs                      all tasks with Claude Haiku and target/release/bellyflop.exe
//   node bench/run.mjs --only calc-add      some tasks (comma separated)
//   node bench/run.mjs --model claude-sonnet-5-5 --label sonnet
//   node bench/run.mjs --exe C:\path\bellyflop.exe
//
// It uses the screen: windows open and close while it runs. Browser tasks use a separate, throw-away Chrome profile,
// so the user's own Chrome windows and sign-ins are never touched.

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const arg = (name, def) => { const i = process.argv.indexOf('--' + name); return i > 0 ? process.argv[i + 1] : def; };
const model = arg('model', 'claude-haiku-5-5');
const exe = path.resolve(arg('exe', path.join(here, '..', 'target', 'release', 'bellyflop.exe')));
const only = arg('only', '') ? arg('only', '').split(',') : null;
const label = arg('label', '');
const chrome = arg('chrome', 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe');
const profile = path.join(os.tmpdir(), 'bellyflop-bench-chrome');

const tasks = JSON.parse(fs.readFileSync(path.join(here, 'tasks.json'), 'utf8')).filter(t => !only || only.includes(t.name));
const pilotFile = path.join(here, '..', '..', '..', 'desktop', 'electron', 'builtin-agents', 'pilot.md');
const pilot = fs.existsSync(pilotFile)
  ? fs.readFileSync(pilotFile, 'utf8').replace(/^---[\s\S]*?---\s*/, '').trim()
  : 'You operate the user\'s Windows computer with the Bellyflop tools. Start with look, act by element number, and reply in one or two short lines.';

const mcpFile = path.join(os.tmpdir(), 'bellyflop-bench-mcp.json');
fs.writeFileSync(mcpFile, JSON.stringify({ mcpServers: { bellyflop: { command: exe, args: ['mcp'], env: {
  BELLYFLOP_INNER: '1',
  DISPATCH_BELLYFLOP_SETTINGS: path.join(os.homedir(), '.dispatch', 'bellyflop.json'),
} } } }, null, 2));

const sleep = ms => new Promise(r => setTimeout(r, ms));
const ps = cmd => spawnSync('powershell', ['-NoProfile', '-Command', cmd], { encoding: 'utf8', windowsHide: true });
const claudeExe = (spawnSync('where', ['claude'], { encoding: 'utf8' }).stdout || '').split(/\r?\n/).find(l => l.endsWith('.exe')) || 'claude';

function closeBenchChrome() {
  ps(`Get-CimInstance Win32_Process -Filter "Name='chrome.exe'" | Where-Object { $_.CommandLine -like '*bellyflop-bench-chrome*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }`);
}

async function setup(t) {
  if (t.browser) {
    closeBenchChrome();
    spawn(chrome, [`--user-data-dir=${profile}`, '--no-first-run', '--no-default-browser-check', '--start-maximized', '--new-window', t.browser], { detached: true, stdio: 'ignore' }).unref();
    await sleep(7000);
  }
  if (t.launch) {
    if (!fs.existsSync(t.launch)) return `missing ${t.launch}`;
    spawn(t.launch, [], { detached: true, stdio: 'ignore' }).unref();
    await sleep(14000);
  }
  return null;
}

function cleanup(t) {
  if (t.browser) closeBenchChrome();
  for (const a of t.after || []) {
    if (a.startsWith('kill:')) ps(`Get-Process '${a.slice(5)}' -ErrorAction SilentlyContinue | Stop-Process -Force`);
  }
}

function runAgent(prompt) {
  return new Promise(resolve => {
    const args = ['-p', '--model', model, '--output-format', 'stream-json', '--verbose', '--mcp-config', mcpFile, '--strict-mcp-config',
      '--tools', '', '--allowedTools', 'mcp__bellyflop', '--append-system-prompt', pilot];
    const c = spawn(claudeExe, args, { windowsHide: true });
    let out = '';
    c.stdout.on('data', d => { out += d; });
    c.stderr.on('data', () => {});
    const timer = setTimeout(() => c.kill(), 6 * 60 * 1000);
    c.on('close', () => { clearTimeout(timer); resolve(out); });
    c.stdin.end(prompt);
  });
}

function score(raw) {
  const r = { steps: 0, tools: {}, answer: '', secs: null, cost: null, ok: false };
  for (const line of raw.split('\n')) {
    let m; try { m = JSON.parse(line); } catch { continue; }
    if (m.type === 'assistant') for (const c of m.message.content || []) if (c.type === 'tool_use') {
      r.steps++;
      const n = c.name.replace('mcp__bellyflop__', '');
      r.tools[n] = (r.tools[n] || 0) + 1;
    }
    if (m.type === 'result') { r.answer = m.result || ''; r.secs = Math.round(m.duration_ms / 100) / 10; r.cost = +(m.total_cost_usd || 0).toFixed(4); }
  }
  return r;
}

const results = [];
for (const t of tasks) {
  process.stdout.write(`${t.name} … `);
  const skip = await setup(t);
  if (skip) { console.log(`skipped (${skip})`); results.push({ name: t.name, skipped: skip }); continue; }
  const raw = await runAgent(t.prompt);
  fs.mkdirSync(path.join(here, 'results', 'raw'), { recursive: true });
  fs.writeFileSync(path.join(here, 'results', 'raw', t.name + '.jsonl'), raw);
  cleanup(t);
  const r = score(raw);
  // a reply that says it did not manage is a failure, whatever else it contains
  r.ok = new RegExp(t.expect, 'i').test(r.answer) && !/\b(could ?n[o']t|unable to|cannot|can't|failed to|did not manage)\b/i.test(r.answer);
  results.push({ name: t.name, ...r });
  console.log(`${r.ok ? 'ok ' : 'FAIL'}  ${r.secs ?? '-'} s  ${r.steps} steps  $${r.cost ?? '-'}  ${r.answer.replace(/\s+/g, ' ').slice(0, 90)}`);
  await sleep(1500);
}

const dir = path.join(here, 'results');
fs.mkdirSync(dir, { recursive: true });
const prev = fs.readdirSync(dir).filter(f => f.endsWith('.json')).sort().pop();
const stamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
fs.writeFileSync(path.join(dir, `${stamp}${label ? '-' + label : ''}.json`), JSON.stringify({ model, exe, results }, null, 2));

const done = results.filter(r => !r.skipped);
const sum = k => done.reduce((a, r) => a + (r[k] || 0), 0);
console.log(`\n${done.filter(r => r.ok).length}/${done.length} passed · ${sum('secs').toFixed(1)} s · ${sum('steps')} steps · $${sum('cost').toFixed(4)}  (${model})`);
if (prev) {
  const old = JSON.parse(fs.readFileSync(path.join(dir, prev), 'utf8')).results;
  console.log(`compared with ${prev}:`);
  for (const r of done) {
    const o = old.find(x => x.name === r.name && !x.skipped);
    if (!o) continue;
    const d = (a, b, u) => `${a - b >= 0 ? '+' : ''}${(a - b).toFixed(u === '$' ? 4 : 1)}${u}`;
    console.log(`  ${r.name.padEnd(18)} ${o.ok ? 'ok' : 'FAIL'} -> ${r.ok ? 'ok' : 'FAIL'}   time ${d(r.secs, o.secs, 's')}   steps ${d(r.steps, o.steps, '')}   cost ${d(r.cost, o.cost, '$')}`);
  }
}
