// Provider CLIs: detection, auth status, models, and install/login/logout commands.
// Commands verified from each CLI's --help (see docs/providers.md).
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFile } = require('node:child_process');

const WIN = process.platform === 'win32';
const CACHE = path.join(process.env.DISPATCH_HOME || os.homedir(), '.dispatch', 'providers.json');

const PROVIDERS = [
  { id: 'claude', name: 'Claude Code', bin: 'claude', pkg: '@anthropic-ai/claude-code', update: 'claude update', status: ['auth', 'status', '--json'], login: ['auth', 'login'], logout: ['auth', 'logout'],
    install: WIN ? 'irm https://claude.ai/install.ps1 | iex' : 'curl -fsSL https://claude.ai/install.sh | bash', uninstall: 'npm uninstall -g @anthropic-ai/claude-code',
    known: ['claude-fable-5-2', 'claude-mythos-5-2', 'claude-mythos-5-1', 'claude-opus-5-5', 'claude-sonnet-5-5', 'claude-haiku-5-5'] },
  { id: 'codex', name: 'Codex', bin: 'codex', status: ['login', 'status'], login: ['login'], logout: ['logout'],
    pkg: '@openai/codex', update: 'npm install -g @openai/codex@latest', install: 'npm install -g @openai/codex', uninstall: 'npm uninstall -g @openai/codex', known: ['gpt-6.1-terra', 'gpt-6.1-sol'] },
  { id: 'antigravity', name: 'Antigravity', bin: 'agy', update: 'agy update', status: ['models'], login: [], logout: null, models: ['models'],
    install: WIN ? 'irm https://antigravity.google/cli/install.ps1 | iex' : 'curl -fsSL https://antigravity.google/cli/install.sh | bash',
    uninstall: WIN ? 'Remove-Item -Recurse -Force "$env:LOCALAPPDATA\\agy"' : 'rm -rf ~/.local/share/agy ~/.local/bin/agy', known: ['default'] },
  { id: 'opencode', name: 'OpenCode', bin: 'opencode', status: ['auth', 'list'], login: ['auth', 'login'], logout: ['auth', 'logout'], models: ['models'],
    pkg: 'opencode-ai', update: 'npm install -g opencode-ai@latest', install: 'npm install -g opencode-ai', uninstall: 'npm uninstall -g opencode-ai', known: ['default'] },
  { id: 'qoder', name: 'Qoder', bin: 'qodercli', status: ['status', '--output', 'json'], login: ['login'], logout: null, models: ['--list-models'],
    pkg: '@qoder-ai/qodercli', update: 'npm install -g @qoder-ai/qodercli@latest', install: 'npm install -g @qoder-ai/qodercli', uninstall: 'npm uninstall -g @qoder-ai/qodercli', known: ['default'] },
  { id: 'gemini', name: 'Gemini CLI', bin: 'gemini', status: null, login: [], logout: null,
    pkg: '@google/gemini-cli', update: 'npm install -g @google/gemini-cli@latest', install: 'npm install -g @google/gemini-cli', uninstall: 'npm uninstall -g @google/gemini-cli', known: ['default'] },
  // GitHub Copilot CLI 1.0.122: no status, logout or model-list subcommand (models only through /model inside a session).
  // 'default' passes no --model, so the CLI picks (the user's plan may allow only Auto); another id (or 'auto') goes in a template's model field.
  { id: 'copilot', name: 'GitHub Copilot', bin: 'copilot', status: null, login: ['login'], logout: null,
    pkg: '@github/copilot', update: 'npm install -g @github/copilot@latest', install: 'npm install -g @github/copilot', uninstall: 'npm uninstall -g @github/copilot', known: ['default'] },
];
// Reasoning effort levels each CLI accepts at launch. OpenCode and Gemini CLI have no such flag.
const EFFORTS = {
  claude: ['low', 'medium', 'high', 'xhigh', 'max'],
  codex: ['minimal', 'low', 'medium', 'high', 'xhigh'],
  qoder: ['low', 'medium', 'high'],
  // copilot --reasoning-effort: none, minimal, low, medium, high, xhigh, max ("supported levels depend on the model").
  copilot: ['minimal', 'low', 'medium', 'high', 'xhigh', 'max'],
};
// Permission / approval modes each CLI accepts at launch. '' (default) leaves the CLI's own setting alone.
// Claude: --permission-mode. Codex: sandbox mode (-s) or approval policy (-a never / bypass). Antigravity: --mode.
// Copilot: --mode plan|autopilot, bypass = --allow-all (tools, paths and URLs).
const PERMISSIONS = {
  claude: ['acceptEdits', 'auto', 'plan', 'bypassPermissions'],
  codex: ['read-only', 'workspace-write', 'danger-full-access', 'never', 'bypass'],
  antigravity: ['accept-edits', 'auto', 'plan', 'bypass'],
  copilot: ['plan', 'autopilot', 'bypass'],
};

const strip =s => String(s || '').replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, '');
function run(spec, args, timeout = 10000, extraEnv = null) {
  return new Promise(resolve => {
    execFile(spec.file, [...spec.args, ...args], { timeout, windowsHide: true, env: { ...process.env, ...(extraEnv || {}), NO_COLOR: '1', CI: '1' } },
      (error, stdout, stderr) => resolve({ ok: !error, code: error ? (error.code ?? 1) : 0, out: strip(stdout) + strip(stderr) }));
  });
}

function readCache() { try { return JSON.parse(fs.readFileSync(CACHE, 'utf8')); } catch { return {}; } }
function writeCache(c) { try { fs.mkdirSync(path.dirname(CACHE), { recursive: true }); fs.writeFileSync(CACHE, JSON.stringify(c, null, 2)); } catch {} }

function codexCachedModels(codexDir) {
  try {
    const dir = codexDir || process.env.CODEX_HOME || path.join(os.homedir(), '.codex');
    const j = JSON.parse(fs.readFileSync(path.join(dir, 'models_cache.json'), 'utf8'));
    const list = (Array.isArray(j) ? j : j.models || j.data || []).map(m => typeof m === 'string' ? m : m.slug || m.id || m.name).filter(Boolean);
    return [...new Set(list)];
  } catch { return []; }
}

const CLAUDE_FAMILIES = ['fable', 'mythos', 'opus', 'sonnet', 'haiku'];
let _claudeBundleCache = null;

/** Keep current-generation Claude model IDs (5.x and newer), dropping dated, -v1, and older IDs. */
function filterClaudeModels(ids) {
  const seen = new Set();
  const parsed = [];
  for (const raw of ids || []) {
    const id = String(raw).trim().toLowerCase();
    const m = /^claude-(fable|mythos|opus|sonnet|haiku)-(\d+)-(\d+)$/.exec(id);
    if (!m) continue;
    const major = Number(m[2]);
    const minor = Number(m[3]);
    if (major < 5 || seen.has(id)) continue;
    seen.add(id);
    parsed.push({ id, family: m[1], major, minor });
  }
  parsed.sort((a, b) => (b.major - a.major) || (b.minor - a.minor) || (CLAUDE_FAMILIES.indexOf(a.family) - CLAUDE_FAMILIES.indexOf(b.family)));
  return parsed.map(x => x.id);
}

/** Read known current-generation Claude model IDs from the installed CLI bundle, cached once per app start. */
// Claude Code's own model list: what its /model menu shows, fetched from Anthropic and cached per account in
// <config dir>/cache/model-catalog/<org>-<user>-cc.json. The newest one of all accounts wins; main models first.
function claudeCatalogModels(dirs) {
  const roots = dirs || [path.join(os.homedir(), '.claude'), ...(() => { const base = path.join(os.homedir(), '.dispatch', 'accounts', 'claude'); try { return fs.readdirSync(base).map(d => path.join(base, d)); } catch { return []; } })()];
  let best = null;
  for (const root of roots) {
    const dir = path.join(root, 'cache', 'model-catalog');
    let files = []; try { files = fs.readdirSync(dir).filter(f => /-cc\.json$/.test(f) && !f.endsWith('.badges.json')); } catch { continue; }
    for (const f of files) {
      try { const j = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8')); const models = j?.catalog?.config?.models; if (Array.isArray(models) && models.length && (!best || (j.fetchedAt || 0) > best.at)) best = { at: j.fetchedAt || 0, models }; } catch {}
    }
  }
  if (!best) return [];
  const ids = m => typeof m?.id === 'string' && /^claude-/.test(m.id) ? [m.id] : [];
  return [...best.models.filter(m => m.section === 'main').flatMap(ids), ...best.models.filter(m => m.section !== 'main').flatMap(ids)];
}

function claudeBundleModels(binPath) {
  if (!binPath && _claudeBundleCache !== null) return _claudeBundleCache;
  const candidates = binPath ? [binPath] : [
    path.join(os.homedir(), '.local', 'bin', WIN ? 'claude.exe' : 'claude'),
    ...(!WIN ? [path.join(os.homedir(), '.local', 'bin', 'claude.exe')] : []),
  ];
  let found = [];
  for (const p of candidates) {
    try {
      if (!fs.existsSync(p)) continue;
      const real = fs.realpathSync(p);
      const text = fs.readFileSync(real, 'latin1');
      found = filterClaudeModels(text.match(/claude-(?:fable|mythos|opus|sonnet|haiku)-[a-z0-9-]+/gi) || []);
      if (found.length) break;
    } catch {}
  }
  if (!binPath) _claudeBundleCache = found;
  return found;
}

function parseModels(id, result) {
  if (!result.ok) return [];
  const out = strip(result.out).trim();
  try {
    const json = JSON.parse(out);
    const entries = Array.isArray(json) ? json : json.models || json.data;
    if (Array.isArray(entries)) return [...new Set(entries.map(m => typeof m === 'string' ? m : m.id || m.slug || m.name).filter(Boolean))];
  } catch {}
  const lines = out.split(/\r?\n/).map(line => line.trim());
  return [...new Set(lines.map(line => {
    if (id === 'antigravity') return /^([\w./:-]+)(?:\t| {2,})\S/.exec(line)?.[1];
    if (id === 'opencode') return /^([\w.-]+\/[\w./:-]+)$/.exec(line)?.[1];
    if (id === 'qoder') return /^(?:[*\u2022\u25cf]\s*)?([\w./:-]+)(?:\s{2,}.*|\s*\(.*\))?$/.exec(line)?.[1];
  }).filter(m => m && m.length < 80 && !/^(name|model|models|default:|warning)$/i.test(m)))];
}

// Neither CLI prints the account email in its status, so it is read from their own local files.
// Codex: the email claim of the id_token in ~/.codex/auth.json (ChatGPT sign-in).
function codexEmail(codexDir) {
  try {
    const dir = codexDir || process.env.CODEX_HOME || path.join(os.homedir(), '.codex');
    const auth = JSON.parse(fs.readFileSync(path.join(dir, 'auth.json'), 'utf8'));
    const token = auth.tokens?.id_token; if (!token) return '';
    const claims = JSON.parse(Buffer.from(token.split('.')[1], 'base64url').toString('utf8'));
    return claims.email || claims['https://api.openai.com/profile']?.email || '';
  } catch { return ''; }
}
// Antigravity: its CLI log records "authenticated successfully as <email>" on each start.
function antigravityEmail(agyDir) {
  try {
    const dir = agyDir || process.env.ANTIGRAVITY_APP_DATA_DIR || path.join(os.homedir(), '.gemini', 'antigravity-cli');
    const text = fs.readFileSync(path.join(dir, 'cli.log'), 'utf8');
    const all = [...text.matchAll(/authenticated successfully as (\S+@\S+)/g)];
    return all.length ? all[all.length - 1][1] : '';
  } catch { return ''; }
}
function parseAuth(p, r, opts = {}) {
  // Copilot CLI has no status command. A token in COPILOT_GITHUB_TOKEN, GH_TOKEN or GITHUB_TOKEN (that order) wins over a
  // stored login (copilot help environment); classic ghp_ tokens are not accepted (copilot login --help).
  if (p.id === 'copilot') {
    const env = { ...process.env, ...(opts.env || {}) };
    const key = ['COPILOT_GITHUB_TOKEN', 'GH_TOKEN', 'GITHUB_TOKEN'].find(k => env[k]);
    if (key && String(env[key]).startsWith('ghp_')) return { auth: 'error', detail: `${key} holds a classic token (ghp_), which Copilot CLI does not accept.` };
    return key ? { auth: 'signed-in', detail: `Token from ${key}` } : { auth: 'unknown', detail: 'Sign-in state can only be checked inside the CLI. Sign in with copilot login.' };
  }
  if (!p.status) return { auth: 'unknown', detail: 'Sign-in state can only be checked inside the CLI.' };
  const out = r.out.trim();
  if (p.id === 'claude') {
    try { const j = JSON.parse(out.slice(out.indexOf('{'))); const ok = j.loggedIn ?? j.logged_in ?? j.authenticated; return { auth: ok ? 'signed-in' : 'signed-out', detail: j.email || j.account?.email || j.authMethod || '' }; } catch {}
  }
  if (p.id === 'codex') return /logged in/i.test(out) && !/not logged in/i.test(out) ? { auth: 'signed-in', detail: codexEmail(opts.accountDir) || out.split('\n')[0] } : { auth: 'signed-out', detail: '' };
  if (p.id === 'antigravity') {
    if (typeof r.log === 'string') {
      const m = [...r.log.matchAll(/authenticated successfully as (\S+@\S+)/g)];
      if (m.length) return { auth: 'signed-in', detail: m[m.length - 1][1] };
      if (/You are not logged into Antigravity|not logged in/i.test(r.log)) return { auth: 'signed-out', detail: '' };
    }
    if (parseModels(p.id, r).length) return { auth: 'signed-in', detail: antigravityEmail(opts.accountDir) };
    if (/not (?:logged|signed) in|login required|sign in|authentication required/i.test(out)) return { auth: 'signed-out', detail: '' };
    return { auth: 'unknown', detail: 'Could not verify sign-in with agy models.' };
  }
  if (p.id === 'opencode' && /database is not empty and has no session table/i.test(out)) return { auth: 'error', detail: 'OpenCode database needs repair.', canRepair: true };
  if (p.id === 'opencode' && !r.ok) return { auth: 'error', detail: 'OpenCode status failed. Check the CLI for details.' };
  if (p.id === 'opencode') { const n = ((/(\d+)\s+credentials?/i.exec(out) || [])[1] | 0) || (out.match(/^\s*[\u25cf\u2022\-*]\s+\S/gm) || []).length; return n > 0 ? { auth: 'signed-in', detail: `${n} credential${n === 1 ? '' : 's'}` } : { auth: 'signed-out', detail: '' }; }
  if (p.id === 'qoder') { try { const j = JSON.parse(out.slice(out.indexOf('{'))); const ok = j.loggedIn ?? j.logged_in ?? j.authenticated ?? !!(j.user || j.account); return { auth: ok ? 'signed-in' : 'signed-out', detail: j.user?.email || j.email || '' }; } catch {} return /not logged|login required|sign in/i.test(out) || !r.ok ? { auth: 'signed-out', detail: '' } : { auth: 'signed-in', detail: '' }; }
  return { auth: r.ok ? 'signed-in' : 'signed-out', detail: '' };
}

async function check(resolveCommand, id, opts = {}) {
  const p = PROVIDERS.find(x => x.id === id);
  let spec;
  try { spec = resolveCommand(p.bin); } catch { return { id, name: p.name, installed: false, auth: 'n/a', version: '', path: '', models: p.known }; }
  const v = await run(spec, ['--version'], 8000, opts.env);
  const version = (/\d+\.\d+(\.\d+)?/.exec(v.out) || [''])[0];
  let status = null;
  if (id === 'antigravity' && p.status) {
    const tmpLog = path.join(os.tmpdir(), `dispatch-agy-check-${process.pid}-${Date.now()}.log`);
    status = await run(spec, ['--log-file', tmpLog, ...p.status], 12000, opts.env);
    try { status.log = fs.readFileSync(tmpLog, 'utf8'); } catch {}
    try { fs.rmSync(tmpLog, { force: true }); } catch {}
  } else if (p.status) {
    status = await run(spec, [...(opts.args || []), ...p.status], 12000, opts.env);
  }
  const a = parseAuth(p, status || { ok: true, out: '' }, opts);
  const cache = readCache();
  const cachedCodex = id === 'codex' ? codexCachedModels(opts.accountDir) : [];
  const baseModels = cache[id]?.models?.length ? cache[id].models : (cachedCodex.length ? cachedCodex : p.known);
  const catalog = id === 'claude' ? claudeCatalogModels() : [];
  let models = catalog.length ? catalog : withKnown(p, id === 'claude' ? [...claudeBundleModels(), ...baseModels] : baseModels);
  if (a.auth === 'signed-in' && p.models) models = await refreshModels(resolveCommand, id, id === 'antigravity' ? status : undefined, opts);
  return { id, name: p.name, installed: true, version, path: spec.args.at(-1) || spec.file, ...a, models, canLogout: !!p.logout || (id === 'antigravity' && WIN) };
}

async function refreshModels(resolveCommand, id, recorded, opts = {}) {
  const p = PROVIDERS.find(x => x.id === id);
  let models = [];
  if (id === 'codex') models = codexCachedModels(opts.accountDir);
  if (id === 'claude') { const cat = claudeCatalogModels(); models = cat.length ? cat : withKnown(p, claudeBundleModels()); }
  if (!models.length && p.models) {
    try { const r = recorded || await run(resolveCommand(p.bin), [...(opts.args || []), ...p.models], 20000, opts.env); models = parseModels(id, r); } catch {}
  }
  if (!models.length) models = p.known;
  const c = readCache(); c[id] = { ...(c[id] || {}), models, updated: new Date().toISOString() }; writeCache(c);
  return models;
}

function cmpVer(a, b) { const x = String(a).split('.').map(Number), y = String(b).split('.').map(Number); for (let i = 0; i < 3; i++) { if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) - (y[i] || 0); } return 0; }
// Latest published version from the npm registry (no shell). Returns '' when unknown.
function latestVersion(pkg) {
  if (!pkg) return Promise.resolve('');
  return fetch('https://registry.npmjs.org/' + pkg.replace('/', '%2f') + '/latest', { signal: AbortSignal.timeout(8000) })
    .then(r => (r.ok ? r.json() : {})).then(j => j.version || '').catch(() => '');
}
async function updateInfo(id, installed) {
  const p = PROVIDERS.find(x => x.id === id);
  if (!installed) return { update: 'n/a' };
  if (!p.pkg) return { update: p.update ? 'manual' : 'n/a' };
  const latest = await latestVersion(p.pkg);
  if (!latest) return { update: 'unknown' };
  return { latest, update: cmpVer(latest, installed) > 0 ? 'available' : 'current' };
}

// npm 11+ requires allow-scripts for packages whose postinstall script downloads or links a native binary (e.g. opencode-ai, qodercli).
// Passing via env var avoids breaking older npm (<11) that rejects unknown CLI flags while keeping install scripts scoped to this package.
function allowScriptsEnv(pkg) {
  if (!pkg) return undefined;
  const existing = String(process.env.npm_config_allow_scripts || '').split(',').map(s => s.trim()).filter(Boolean);
  if (!existing.includes(pkg)) existing.push(pkg);
  return { npm_config_allow_scripts: existing.join(',') };
}

// Returns a spawn spec {file,args,env?} for an interactive action run in an in-app terminal.
function actionSpec(resolveCommand, id, kind, opts = {}) {
  const p = PROVIDERS.find(x => x.id === id);
  const shell = (cmd, env) => ({
    ...(WIN ? { file: 'powershell.exe', args: ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', cmd] } : { file: process.platform === 'darwin' ? (process.env.SHELL || '/bin/zsh') : '/bin/sh', args: ['-lc', cmd] }),
    ...(env ? { env } : {}),
  });
  if (kind === 'repair' && id === 'opencode') {
    // Move the entire data directory aside, including credentials and the database.
    return shell(WIN
      ? '$base = if ($env:XDG_DATA_HOME) { $env:XDG_DATA_HOME } else { Join-Path $env:USERPROFILE ".local\\share" }; $target = Join-Path $base "opencode"; if (Test-Path -LiteralPath $target) { $backup = "$target.backup-$(Get-Date -Format yyyyMMdd-HHmmss)-$([guid]::NewGuid().ToString("N"))"; Move-Item -LiteralPath $target -Destination $backup -ErrorAction Stop; Write-Host "Backed up OpenCode data to $backup" } else { Write-Host "OpenCode data directory not found" }'
      : 'base="${XDG_DATA_HOME:-$HOME/.local/share}"; target="$base/opencode"; if [ -e "$target" ]; then backup="$target.backup-$(date +%Y%m%d-%H%M%S)-$$"; mv -- "$target" "$backup" && echo "Backed up OpenCode data to $backup"; else echo "OpenCode data directory not found"; fi');
  }
  // agy has no logout subcommand (only /logout inside a session); its token lives in Windows Credential Manager.
  if (WIN && kind === 'logout' && id === 'antigravity') return shell('cmdkey /delete:gemini:antigravity; if ($LASTEXITCODE -eq 0) { Write-Host "Signed out of Antigravity." } else { Write-Host "No saved Antigravity sign-in found." }');
  // Switch account for CLIs with one login per computer: sign out, then straight into the sign-in.
  if (kind === 'switch') {
    const bin = resolveCommand(p.bin); const q = s => WIN ? `'${String(s).replace(/'/g, "''")}'` : `'${String(s).replace(/'/g, "'\\''")}'`;
    const call = args => WIN ? `& ${q(bin.file)} ${[...bin.args, ...args].map(q).join(' ')}` : [bin.file, ...bin.args, ...args].map(q).join(' ');
    const out = id === 'antigravity' ? (WIN ? 'cmdkey /delete:gemini:antigravity | Out-Null' : '') : p.logout ? call(p.logout) : '';
    const login = id === 'antigravity' ? call(['login']) : call(p.login || []);
    return shell([out, login].filter(Boolean).join(WIN ? '; ' : ' ; '));
  }
  if (kind === 'install') return shell(p.install, p.pkg && /^npm\s+install\b/.test(p.install) ? allowScriptsEnv(p.pkg) : undefined);
  if (kind === 'uninstall') return shell(p.uninstall);
  if (kind === 'update') {
    const cmd = p.update || p.install;
    return shell(cmd, p.pkg && /^npm\s+install\b/.test(cmd) ? allowScriptsEnv(p.pkg) : undefined);
  }
  const base = resolveCommand(p.bin);
  const args = kind === 'login' ? p.login : kind === 'logout' ? (p.logout || []) : [];
  const accountArgs = opts.args || (opts.account ? require('./accounts.cjs').argsFor(id, opts.account) : []);
  return { file: base.file, args: [...base.args, ...accountArgs, ...args] };
}

// Models a CLI reported earlier are kept, and the known ones always added: a model released after the last refresh
// (Claude Fable) was missing from the dropdown until the user pressed Refresh models.
function withKnown(p, models) { return [...new Set([...p.known.filter(m => m !== 'default' || !models.length), ...models])]; }
function allModels() {
  const c = readCache();
  const out = {};
  for (const p of PROVIDERS) {
    const cached = c[p.id]?.models?.length ? c[p.id].models : (p.id === 'codex' && codexCachedModels().length ? codexCachedModels() : p.known);
    const catalog = p.id === 'claude' ? claudeCatalogModels() : [];
    out[p.id] = catalog.length ? catalog : withKnown(p, p.id === 'claude' ? [...claudeBundleModels(), ...cached] : cached);
  }
  return out;
}

module.exports = { PROVIDERS, EFFORTS, PERMISSIONS, check, refreshModels, actionSpec, allModels, updateInfo, parseAuth, parseModels, filterClaudeModels, claudeBundleModels, claudeCatalogModels };
