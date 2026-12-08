// Git repos under the user's projects folder, for Move to another computer: the export records where each repo
// sits and where it comes from (never the files); the import clones them into the same layout on the new computer.
const fs = require('node:fs');
const path = require('node:path');
const { execFile } = require('node:child_process');

const SKIP = new Set(['node_modules', 'dist', 'build', 'vendor', 'venv', 'Library', 'target', '__pycache__']);
const MAX_DEPTH = 3;
const AUTH = /authentication failed|could not read (username|password)|permission denied \(publickey|terminal prompts disabled|403|401|repository not found|access denied|invalid username or password|host key verification failed/i;

function git(args, { cwd, timeout = 20000, env } = {}) {
  return new Promise(resolve => execFile('git', args, { cwd, timeout, windowsHide: true, maxBuffer: 4 * 1024 * 1024, env: { ...process.env, GIT_TERMINAL_PROMPT: '0', ...(env || {}) } },
    (error, stdout, stderr) => resolve({ ok: !error, out: String(stdout || '').trim(), err: String(stderr || error?.message || '').trim() })));
}
const installed = async () => (await git(['--version'], { timeout: 8000 })).ok;

/** https://user:token@host/x.git -> https://host/x.git. SSH (git@host:x) is kept: it holds no secret. */
function stripCreds(url) {
  const u = String(url || '').trim();
  if (!/^https?:\/\//i.test(u)) return u;
  try { const x = new URL(u); x.username = ''; x.password = ''; return x.toString(); } catch { return u.replace(/^(https?:\/\/)[^@/]+@/i, '$1'); }
}
/**
 * One key per repo whatever the spelling: https://host/owner/repo, git@host:owner/repo.git and ssh://git@host:22/owner/repo/
 * all give 'host/owner/repo' (lower case, no credentials, no .git, no trailing slash). Local paths: the resolved path.
 */
function repoKey(url) {
  let u = String(url || '').trim(); if (!u) return '';
  const tidy = s => s.replace(/\/+$/, '').replace(/\.git$/i, '').replace(/\/+$/, '').toLowerCase();
  let m = /^[a-z][a-z0-9+.-]*:\/\/(?:[^@/]*@)?([^/:]+)(?::\d+)?\/(.+)$/i.exec(u);
  if (m && !/^file:/i.test(u)) return tidy(`${m[1]}/${m[2]}`);
  m = /^(?:[^@/\s]+@)?([^/:\s\\]+):(?![\\/])(.+)$/.exec(u);
  if (m && m[1].length > 1) return tidy(`${m[1]}/${m[2].replace(/^\/+/, '')}`);
  // file:///C:/x on Windows, file:///Users/x elsewhere: the real path, so it matches the plain path form
  if (/^file:/i.test(u)) { try { u = require('url').fileURLToPath(u); } catch { u = u.replace(/^file:\/\//i, ''); } }
  return tidy(path.resolve(u).replace(/\\/g, '/'));
}
const sameUrl = (a, b) => !!a && !!b && repoKey(a) === repoKey(b);
const isRepo = dir => { try { return fs.existsSync(path.join(dir, '.git')); } catch { return false; } };

/** Folders with a .git, up to 3 levels under root (root itself is not a project). */
function find(root, depth = 1, rel = '', out = []) {
  if (depth > MAX_DEPTH) return out;
  let list = []; try { list = fs.readdirSync(root, { withFileTypes: true }); } catch { return out; }
  for (const e of list) {
    if (!e.isDirectory() || e.name.startsWith('.') || SKIP.has(e.name)) continue;
    const dir = path.join(root, e.name), r = rel ? `${rel}/${e.name}` : e.name;
    if (isRepo(dir)) out.push(r); else find(dir, depth + 1, r, out);
  }
  return out;
}

/** Each repo: { path: 'lyf/lyf-backend', url, branch, dirty, unpushed, local } (local: no origin, not cloned later). */
async function scan(root) {
  const out = [];
  for (const rel of find(root)) {
    const cwd = path.join(root, ...rel.split('/'));
    const [origin, branch, status, ahead] = await Promise.all([
      git(['remote', 'get-url', 'origin'], { cwd }), git(['rev-parse', '--abbrev-ref', 'HEAD'], { cwd }),
      git(['status', '--porcelain'], { cwd }), git(['rev-list', '--count', '@{u}..HEAD'], { cwd }),
    ]);
    const url = origin.ok ? stripCreds(origin.out) : '';
    out.push({ path: rel, url, branch: branch.ok && branch.out !== 'HEAD' ? branch.out : '', dirty: status.ok && !!status.out, unpushed: !ahead.ok || Number(ahead.out) > 0, local: !url });
  }
  return out;
}

/** Repos already under root, in any layout: Map(repoKey(origin) -> relative path). */
async function existing(root) {
  const out = new Map();
  for (const rel of find(root)) {
    const o = await git(['remote', 'get-url', 'origin'], { cwd: path.join(root, ...rel.split('/')) });
    const key = o.ok ? repoKey(o.out) : '';
    if (key && !out.has(key)) out.set(key, rel);
  }
  return out;
}

/** The folder most recent workspaces sit in (D:\Code for D:\Code\a, D:\Code\b\c ...). */
function commonRoot(workspaces) {
  const count = new Map();
  for (const w of workspaces || []) {
    const parent = path.dirname(path.resolve(String(w)));
    if (parent === path.parse(parent).root) continue;
    count.set(parent, (count.get(parent) || 0) + 1);
  }
  return [...count.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] || '';
}

/** Only what the export may hold: relative paths without '..', URLs without credentials. */
function clean(list) {
  return (Array.isArray(list) ? list : []).filter(r => r && typeof r.path === 'string').map(r => ({
    path: r.path.replace(/\\/g, '/').split('/').filter(Boolean).join('/'), url: stripCreds(r.url), branch: String(r.branch || ''), dirty: !!r.dirty, unpushed: !!r.unpushed, local: !r.url,
  })).filter(r => r.path && !r.path.split('/').some(s => s === '..' || s === '.') && !/^[A-Za-z]:/.test(r.path) && !/[\x00-\x1f]/.test(r.path) && !r.url.startsWith('-') && !r.branch.startsWith('-'));
}

/**
 * Clone one repo to <root>/<path>. Returns { status: 'done' | 'here' | 'exists' | 'failed', error, auth }.
 * here: already cloned from the same origin. exists: a different folder is there, left alone.
 */
async function clone(repo, root) {
  const target = path.join(root, ...repo.path.split('/'));
  if (fs.existsSync(target)) {
    if (isRepo(target)) { const o = await git(['remote', 'get-url', 'origin'], { cwd: target }); if (o.ok && sameUrl(o.out, repo.url)) return { status: 'here', target }; }
    let empty = false; try { empty = fs.statSync(target).isDirectory() && fs.readdirSync(target).length === 0; } catch {}
    if (!empty) return { status: 'exists', target };
  }
  fs.mkdirSync(path.dirname(target), { recursive: true });
  // No prompts: an SSH host seen for the first time is accepted, a key that needs typing fails with an error instead of hanging.
  const env = process.env.GIT_SSH_COMMAND ? {} : { GIT_SSH_COMMAND: 'ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new' };
  const r = await git(['clone', ...(repo.branch ? ['--branch', repo.branch] : []), '--', repo.url, target], { timeout: 30 * 60 * 1000, env });
  if (r.ok) return { status: 'done', target };
  try { if (fs.existsSync(target) && !fs.readdirSync(target).length) fs.rmdirSync(target); } catch {}
  const line = r.err.split('\n').map(s => s.replace(/^(fatal|error|remote):\s*/i, '').trim()).find(Boolean) || 'git clone failed';
  return { status: 'failed', target, error: line, auth: AUTH.test(r.err) };
}

module.exports = { existing, repoKey, scan, find, clone, clean, stripCreds, sameUrl, commonRoot, installed };
