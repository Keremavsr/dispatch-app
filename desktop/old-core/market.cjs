// Tool market: a short, hand-picked list of tools from GitHub (Warden, Wolf, Grab …).
// The list lives in this repo (market-tools.json); the app reads the copy on GitHub so a tool can be added without
// a release, and falls back to the copy it shipped with. Nothing outside that list can be installed from here.
// Installing clones the repo into ~/.dispatch/tools-src/<id>, runs its install command and registers it as a custom tool.
'use strict';
const fs = require('fs');
const path = require('path');

const REMOTE = 'https://raw.githubusercontent.com/fatihacan1/dispatch-app/main/desktop/electron/market-tools.json';
const BUNDLED = path.join(__dirname, 'market-tools.json');
const CACHE_MS = 10 * 60 * 1000;

const ID = /^[a-z0-9][a-z0-9-]{0,40}$/;
const REPO = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+$/;
const REF = /^[\w./-]{1,80}$/;
const NPM = /^npm (install|ci|run [\w:.-]+)$/;
const PAGE = /^http:\/\/127\.0\.0\.1:\d{2,5}$/;
const ICON = /^(\.\/market\/[\w-]+\.(svg|png)|https:\/\/raw\.githubusercontent\.com\/[\w./-]+\.(svg|png))$/;

/** Only well-formed entries pass: the commands are run, so they are limited to npm install / npm run <script>. */
function clean(list) {
  const out = [];
  for (const t of Array.isArray(list) ? list : []) {
    if (!t || !ID.test(t.id) || !REPO.test(t.repo) || !REF.test(t.ref || 'main') || !NPM.test(t.install || 'npm install') || !NPM.test(t.command || '')) continue;
    if (t.page && !PAGE.test(t.page)) continue;
    if (out.some(x => x.id === t.id)) continue;
    out.push({
      id: t.id, name: String(t.name || t.id).slice(0, 40), description: String(t.description || '').slice(0, 300),
      icon: ICON.test(t.icon || '') ? t.icon : '', repo: t.repo, ref: t.ref || 'main', install: t.install || 'npm install', command: t.command,
      page: t.page || '', keepAlive: !!t.keepAlive, note: String(t.note || '').slice(0, 4000),
      permissions: (Array.isArray(t.permissions) ? t.permissions : []).map(p => String(p).slice(0, 120)).slice(0, 8),
    });
  }
  return out;
}

function create({ globalDir, fetchImpl = (...a) => fetch(...a), platform = process.platform }) {
  let cache = null; // { at, tools }
  const bundled = () => { try { return clean(JSON.parse(fs.readFileSync(BUNDLED, 'utf8')).tools); } catch { return []; } };
  async function catalog() {
    if (cache && Date.now() - cache.at < CACHE_MS) return cache.tools;
    let tools = null;
    try {
      const r = await fetchImpl(REMOTE, { signal: AbortSignal.timeout(4000), cache: 'no-store' });
      if (r.ok) { const v = clean((await r.json())?.tools); if (v.length) tools = v; }
    } catch {}
    tools = tools || bundled();
    cache = { at: Date.now(), tools };
    return tools;
  }
  const root = () => path.join(globalDir(), 'tools-src');
  const folder = id => path.join(root(), id);
  /** A tool this market installed (in tools-src), as opposed to one the user registered from their own folder. */
  const managed = cwd => !!cwd && path.resolve(cwd).toLowerCase().startsWith(path.resolve(root()).toLowerCase() + path.sep);

  /** Clone (or pull) and install. Returns the shell script for the platform. */
  function script(t) {
    const dir = folder(t.id);
    if (platform === 'win32') {
      const q = s => `'${String(s).replace(/'/g, "''")}'`;
      const check = 'if ($LASTEXITCODE) { exit $LASTEXITCODE }';
      // npm.cmd: the npm.ps1 shim is blocked where scripts are not allowed to run.
      return [
        `$ErrorActionPreference = 'Stop'`,
        `New-Item -ItemType Directory -Force ${q(root())} | Out-Null`,
        `if (Test-Path ${q(path.join(dir, '.git'))}) { Write-Host 'Updating ${t.name}...'; git -C ${q(dir)} pull --ff-only; ${check} }`,
        `else { Write-Host 'Downloading ${t.name}...'; git clone --depth 1 --branch ${q(t.ref)} ${q(t.repo + '.git')} ${q(dir)}; ${check} }`,
        `Set-Location ${q(dir)}`,
        `Write-Host 'Installing...'; ${t.install.replace(/^npm /, 'npm.cmd ')}; ${check}`,
        `Write-Host '${t.name} is ready.'`,
      ].join('\n');
    }
    const q = s => `'${String(s).replace(/'/g, `'\\''`)}'`;
    return [
      'set -e',
      `mkdir -p ${q(root())}`,
      `if [ -d ${q(path.join(dir, '.git'))} ]; then echo 'Updating ${t.name}...'; git -C ${q(dir)} pull --ff-only; else echo 'Downloading ${t.name}...'; git clone --depth 1 --branch ${q(t.ref)} ${q(t.repo + '.git')} ${q(dir)}; fi`,
      `cd ${q(dir)}`,
      `echo 'Installing...'; ${t.install}`,
      `echo '${t.name} is ready.'`,
    ].join('\n');
  }
  /** The custom-tool entry to register after a successful install. */
  const entry = t => ({ id: t.id, name: t.name, command: t.command, cwd: folder(t.id), note: t.note.replaceAll('{dir}', folder(t.id)), page: t.page, keepAlive: t.keepAlive, autostart: true, agents: true });
  function removeFolder(id) { const dir = folder(id); if (ID.test(id) && fs.existsSync(dir)) fs.rmSync(dir, { recursive: true, force: true }); }
  return { catalog, script, entry, folder, managed, removeFolder };
}

module.exports = { create, clean, REMOTE };
