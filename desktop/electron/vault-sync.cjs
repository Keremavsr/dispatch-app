// Vault sync between computers through git (vault mode only, off by default).
// avenoxai/avenoxbeyin (MIT; see desktop/THIRD_PARTY_LICENSES.md) ships no sync code; its MULTI-MACHINE notes
// shaped this one: machine-local files stay out of git, append-style companion files merge with "union", a conflict
// is never resolved by silently picking a side. Written here from scratch.
//
// One run: commit what changed here -> fetch -> merge -> push. Rules:
//  - The remote is the user's own setting (vault-sync.json in the Dispatch folder); Dispatch adds it as the git
//    remote "dispatch" and never touches other remotes.
//  - Before anything is committed (local changes and merge results) and before the push, the content is checked
//    with the vault's secret filter (findSecret): the staged blobs, and every blob a push of one fixed commit would
//    send. Content that is not UTF-8 text stops the run too. A line or a blob the user has looked at and allowed
//    (allowSecrets, by hash) passes.
//  - A conflict keeps both versions: this computer's version stays at the path, the other one is written next to
//    it as "<name>.cakisma-<date>-<time>.<ext>" and committed, so both computers see both. Nothing is overwritten
//    without a copy; a file deleted on one side and changed on the other keeps the changed content.
//  - Folder links inside the vault (junctions, symlinks) are not synced: git would follow a Windows junction into
//    another folder (a project's own git repo). They are listed in .git/info/exclude and in the status, and HEAD,
//    the index, the incoming tree and the commit to send are checked: a path under a link, a link or a submodule
//    stops the run (a folder tracked before it became a link would otherwise be copied or deleted).
//  - Line endings are kept byte for byte (core.autocrlf false), so a Windows note stays CRLF on the Mac.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const crypto = require('node:crypto');
const { execFile } = require('node:child_process');
const V = require('./vault.cjs');
const { findSecret, atomicWrite } = V;
const { withFileLock } = require('./memory-graph.cjs');

const REMOTE = 'dispatch';
const DEFAULTS = { enabled: false, remote: '', branch: 'main', auto: false, intervalMinutes: 15, allowSecrets: [] };
const START = '# dispatch-vault-sync:start', END = '# dispatch-vault-sync:end';
const IGNORE = ['.dispatch/', '.obsidian/workspace*.json', '.obsidian/cache', '.trash/', '*.tmp', '.*.tmp', '.DS_Store', 'Thumbs.db', 'desktop.ini'];
// Append-style files: both computers' new lines are kept (avenox MULTI-MACHINE). Archives are compared byte for byte.
const ATTRIBUTES = ['**/Last-Session.md merge=union', '**/Journal.md merge=union', '**/Kararlar.md merge=union', 'daily/*.md merge=union', '**/Arsiv/** -text'];
const lineHash = (rel, text) => crypto.createHash('sha256').update(`${rel}\n${String(text).trim()}`).digest('hex').slice(0, 16);

const settingsFile = globalDir => path.join(globalDir, 'vault-sync.json');
const statusFile = globalDir => path.join(globalDir, 'vault-sync-status.json');
const readJson = f => { try { const v = JSON.parse(fs.readFileSync(f, 'utf8')); return v && typeof v === 'object' ? v : {}; } catch { return {}; } };
function settings(globalDir) { const s = { ...DEFAULTS, ...readJson(settingsFile(globalDir)) }; s.allowSecrets = Array.isArray(s.allowSecrets) ? s.allowSecrets.map(String) : []; return s; }

// A remote is an https/ssh/git URL, scp-style user@host:path, or a local path (a bare repo on a disk or share).
// Credentials in the URL are refused: git keeps them in plain text in .git/config.
function checkRemote(url) {
  const u = String(url || '').trim();
  if (!u) return '';
  if (u.startsWith('-') || /[\0\r\n]/.test(u)) throw new Error('That is not a git remote address.');
  if (/^[a-z][a-z0-9+.-]*:\/\/[^/@\s]*:[^/@\s]*@/i.test(u) || findSecret(u)) throw new Error('The address holds a password or token. Use an address without it; git asks the system credential store.');
  return u;
}
function saveSettings(globalDir, patch = {}) {
  const next = { ...settings(globalDir) };
  if ('enabled' in patch) next.enabled = !!patch.enabled;
  if ('auto' in patch) next.auto = !!patch.auto;
  if ('remote' in patch) next.remote = checkRemote(patch.remote);
  if ('branch' in patch) { const b = String(patch.branch || 'main').trim(); if (!/^[\w][\w./-]{0,99}$/.test(b) || b.includes('..') || b.endsWith('.lock')) throw new Error('Not a valid branch name.'); next.branch = b; }
  if ('intervalMinutes' in patch) next.intervalMinutes = Math.max(5, Math.min(24 * 60, Math.round(Number(patch.intervalMinutes) || 15)));
  if (Array.isArray(patch.allowSecrets)) next.allowSecrets = [...new Set(patch.allowSecrets.map(String).filter(h => /^[0-9a-f]{16}$/.test(h)))];
  fs.mkdirSync(globalDir, { recursive: true });
  atomicWrite(settingsFile(globalDir), JSON.stringify(next, null, 2));
  return next;
}

// ── git ───────────────────────────────────────────────────────────────────
function git(root, args, { input, allowFail = false, timeout = 120000, encoding = 'utf8', maxBuffer = 256 * 1024 * 1024 } = {}) {
  return new Promise((resolve, reject) => {
    const child = execFile('git', ['-c', 'core.quotepath=false', '-c', 'color.ui=false', ...args], { cwd: root, encoding, maxBuffer, timeout, windowsHide: true, env: { ...process.env, GIT_TERMINAL_PROMPT: '0', LC_ALL: 'C', LANG: 'C' } }, (err, stdout, stderr) => {
      const code = err ? (typeof err.code === 'number' ? err.code : 1) : 0;
      if (err && (!allowFail || typeof err.code !== 'number')) { const e = new Error(`git ${args.find(a => !a.startsWith('-')) || ''}: ${String(stderr || err.message).trim().split('\n').slice(-3).join(' ')}`); e.code = code; e.stderr = String(stderr || ''); return reject(e); }
      resolve({ code, stdout, stderr: String(stderr || '') });
    });
    if (input != null) child.stdin.end(input);
  });
}
async function gitAvailable() { try { await git(os.tmpdir(), ['--version'], { timeout: 15000 }); return true; } catch { return false; } }
const z = s => String(s || '').split('\0').filter(Boolean);
const exists = p => { try { fs.lstatSync(p); return true; } catch { return false; } };

// Replaces Dispatch's block between the markers in a text file and keeps every other line the user wrote.
function managedBlock(file, lines) {
  let cur = ''; try { cur = fs.readFileSync(file, 'utf8'); } catch {}
  const eol = cur.includes('\r\n') ? '\r\n' : '\n', block = [START, ...lines, END].join(eol);
  const re = new RegExp(`${START.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}[\\s\\S]*?${END.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`);
  const next = re.test(cur) ? cur.replace(re, block) : `${cur.replace(/\s*$/, '')}${cur.trim() ? eol + eol : ''}${block}${eol}`;
  if (next !== cur) { fs.mkdirSync(path.dirname(file), { recursive: true }); atomicWrite(file, next); return true; }
  return false;
}
// Folder and file links inside the vault (Windows junctions count as links). Not followed, so the walk ends
// without a depth limit; only .git is skipped.
function linksIn(root) {
  const out = [];
  const visit = (dir, rel) => {
    let entries = []; try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const e of entries) {
      if (!rel && e.name === '.git') continue;
      const r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isSymbolicLink()) out.push(r);
      else if (e.isDirectory()) visit(path.join(dir, e.name), r);
    }
  };
  visit(root, '');
  return out.sort();
}
const escapeIgnore = rel => `/${rel.replace(/([\\*?[\]!# ])/g, '\\$1')}`;
// Is the git path rel the link itself or inside it? Compared with the case rule of the folder that holds the link
// (vault.cjs caseInsensitive probes the file system), not by platform: a case-sensitive APFS volume or NTFS folder
// keeps "Projeler/x" and "projeler/x" apart.
function linkRules(r) {
  return linksIn(r).map(link => { const ci = V.caseInsensitive(path.join(r, ...link.split('/').slice(0, -1))); return { link, ci, key: ci ? link.toLowerCase() : link }; });
}
const inLink = (rules, rel) => rules.find(({ ci, key }) => { const p = ci ? rel.toLowerCase() : rel; return p === key || p.startsWith(key + '/'); });

// ── Content checks ────────────────────────────────────────────────────────
// Everything that would be committed or sent is checked as content (git blobs), not as diff lines: the first
// commit, merge results (automatic and conflict copies), merge commits and hand-made commits alike. A line that
// is already in the published version of the same file (or in a merge parent) does not count again. Content that
// cannot be read as UTF-8 text (binary, too large, missing) stops the run, unless the user allowed that exact
// content (its blob hash) after looking at it.
const MAX_SCAN = 32 * 1024 * 1024;
const UNREADABLE = 'content that cannot be checked (not UTF-8 text)';
const utf8 = new TextDecoder('utf-8', { fatal: true });
const asText = buf => { if (!buf || buf.includes(0)) return null; try { return utf8.decode(buf); } catch { return null; } };
// Reads objects by name ("<sha>" or "<rev>:<path>") in one git cat-file --batch call; unknown or oversize -> null.
const BATCH_BYTES = 64 * 1024 * 1024;
async function readObjects(r, names, { batchBytes = BATCH_BYTES, onBatch } = {}) {
  const out = new Map(); names = [...new Set(names)].filter(n => !/[\r\n]/.test(n)); if (!names.length) return out;
  const meta = (await git(r, ['cat-file', '--batch-check=%(objectname) %(objecttype) %(objectsize)'], { input: names.join('\n') + '\n' })).stdout.split('\n');
  const want = [];
  names.forEach((n, i) => { const m = String(meta[i] || '').match(/^([0-9a-f]+) (\w+) (\d+)$/); out.set(n, null); if (m && m[2] === 'blob' && Number(m[3]) <= MAX_SCAN) want.push([n, m[1], Number(m[3])]); });
  // read in batches of at most batchBytes (one blob alone may be up to MAX_SCAN), so many large notes never
  // overflow one git call's output
  for (let i = 0; i < want.length;) {
    const batch = []; let total = 0;
    while (i < want.length && (!batch.length || total + want[i][2] <= batchBytes)) { batch.push(want[i]); total += want[i][2]; i++; }
    const buf = (await git(r, ['cat-file', '--batch'], { input: batch.map(w => w[1]).join('\n') + '\n', encoding: 'buffer', maxBuffer: total + batch.length * 128 + 4096 })).stdout;
    onBatch?.(batch.length);
    let pos = 0;
    for (const [n, , size] of batch) { const nl = buf.indexOf(10, pos); pos = nl + 1; out.set(n, buf.subarray(pos, pos + size)); pos += size + 1; }
  }
  return out;
}
// items: [{ path, sha }]; bases: revisions whose version of the same path counts as already known.
async function scanBlobs(r, items, bases, allow) {
  const ok = new Set(allow || []), hits = [];
  const seen = new Set(); items = items.filter(i => { const k = `${i.sha}\0${i.path}`; if (seen.has(k)) return false; seen.add(k); return true; });
  const blobs = await readObjects(r, items.map(i => i.sha));
  const known = await readObjects(r, items.flatMap(i => bases.map(b => `${b}:${i.path}`)));
  for (const { path: rel, sha } of items) {
    const text = asText(blobs.get(sha));
    if (text == null) { if (!ok.has(sha.slice(0, 16))) hits.push({ path: rel, line: null, kind: UNREADABLE, hash: sha.slice(0, 16) }); continue; }
    const have = new Set(bases.flatMap(b => (asText(known.get(`${b}:${rel}`)) || '').split(/\r?\n/)));
    text.split(/\r?\n/).forEach((l, i) => { if (have.has(l)) return; const label = findSecret(l); if (label && !ok.has(lineHash(rel, l))) hits.push({ path: rel, line: i + 1, kind: label, hash: lineHash(rel, l) }); });
  }
  return hits;
}
// Blobs the index would add or change (against HEAD; all of it on an unborn branch).
async function indexBlobs(r) {
  const parts = z((await git(r, ['diff', '--cached', '--raw', '-z', '--no-renames', '--no-abbrev'])).stdout), out = [];
  for (let i = 0; i + 1 < parts.length; i += 2) { const m = parts[i].match(/^:\d+ (\d+) [0-9a-f]+ ([0-9a-f]+) ([AMT])/); if (m && m[1] !== '160000') out.push({ path: parts[i + 1], sha: m[2] }); }
  return out;
}
// Blobs a push of <sha> would send: every object reachable from it that the remote branch does not have.
async function outgoingBlobs(r, sha, theirs) {
  const named = (await git(r, ['rev-list', '--objects', sha, ...(theirs ? ['--not', theirs] : [])])).stdout.split('\n').filter(Boolean).map(l => { const i = l.indexOf(' '); return i < 0 ? { sha: l, path: '' } : { sha: l.slice(0, i), path: l.slice(i + 1) }; });
  if (!named.length) return [];
  const types = (await git(r, ['cat-file', '--batch-check=%(objecttype)'], { input: named.map(o => o.sha).join('\n') + '\n' })).stdout.split('\n');
  return named.filter((o, i) => types[i] === 'blob').map(o => ({ sha: o.sha, path: o.path || `(object ${o.sha.slice(0, 12)})` }));
}
// Paths a tree (or the index) holds that git must not carry: links, other repositories (gitlinks), and anything
// under a folder that is a link on this computer (a project in its own repo, reached through a junction).
// With base, a path under a folder link counts only when rev added or changed it since base (an unchanged one
// merges as a plain delete when this computer stopped tracking it, and nothing is written through the link).
async function boundary(r, rev, base) {
  const rules = linkRules(r), bad = [];
  const tree = async t => z((await git(r, ['ls-tree', '-r', '-z', '--full-tree', t])).stdout).map(x => { const m = x.match(/^(\d+) \w+ ([0-9a-f]+)\t(.*)$/s); return m && [m[1], m[3], m[2]]; });
  const was = base ? new Map((await tree(base)).filter(Boolean).map(([, p, sha]) => [p, sha])) : null;
  const records = rev ? await tree(rev)
    : z((await git(r, ['ls-files', '-s', '-z'])).stdout).map(x => { const m = x.match(/^(\d+) [0-9a-f]+ \d\t(.*)$/s); return m && [m[1], m[2]]; });
  for (const rec of records) {
    if (!rec) continue; const [mode, rel, sha] = rec;
    const link = inLink(rules, rel);
    if (link && was && was.get(rel) === sha && mode !== '160000' && mode !== '120000') continue;
    if (mode === '160000') bad.push({ path: rel, reason: 'another git repository (submodule)' });
    else if (mode === '120000') bad.push({ path: rel, reason: 'a link' });
    else if (link) bad.push({ path: rel, reason: `inside the folder link ${link.link}` });
    if (bad.length >= 50) break;
  }
  return bad;
}
// The same check on every commit a push of sha would send (not only its last tree): a path under a link, a link or
// a submodule anywhere in that history stops the sync. Trees shared by several commits are read once.
async function historyBoundary(r, sha, theirs) {
  const trees = [...new Set((await git(r, ['log', '--format=%T', sha, ...(theirs ? ['--not', theirs] : [])])).stdout.split('\n').filter(Boolean))];
  for (const t of trees) { const bad = await boundary(r, t); if (bad.length) return bad; }
  return [];
}
const boundaryMessage = (bad, where) => `Nothing was sent: ${where} holds ${bad.length} path(s) git must not carry (a folder link, a link, or another repository), first ${bad[0].path}. Stop tracking them in the vault folder, e.g. git rm -r --cached "${bad[0].path.split('/').slice(0, 2).join('/')}", then sync again.`;
const conflictName = (rel, when, n) => { const ext = path.posix.extname(rel), base = ext ? rel.slice(0, -ext.length) : rel; return `${base}.cakisma-${when}${n > 1 ? `-${n}` : ''}${ext}`; };
const pad = n => String(n).padStart(2, '0');
const stampNow = (d = new Date()) => `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`;

function create({ globalDir, vaultRoot, lockFile, host = os.hostname(), now = () => new Date() }) {
  const root = () => { const r = typeof vaultRoot === 'function' ? vaultRoot() : vaultRoot; return r ? path.resolve(r) : ''; };
  const lock = () => (typeof lockFile === 'function' ? lockFile() : lockFile) || path.join(root(), '.dispatch', 'write.lock');
  let running = null;

  const readStatus = () => readJson(statusFile(globalDir));
  function writeStatus(s) { try { fs.mkdirSync(globalDir, { recursive: true }); atomicWrite(statusFile(globalDir), JSON.stringify(s, null, 2)); } catch {} return s; }
  async function status() {
    const s = settings(globalDir), r = root(), last = readStatus();
    // a conflict copy stays listed until the user removes or renames it
    const conflicts = (last.conflicts || []).filter(c => r && exists(path.join(r, ...String(c.copy).split('/'))));
    return { enabled: s.enabled, remote: s.remote, branch: s.branch, auto: s.auto, intervalMinutes: s.intervalMinutes, vault: r, repo: !!r && exists(path.join(r, '.git')), running: !!running, last: { ...last, conflicts } };
  }
  const identity = async r => { const has = async k => (await git(r, ['config', k], { allowFail: true })).stdout.trim(); return (await has('user.email')) && (await has('user.name')) ? [] : ['-c', `user.name=Dispatch (${host})`, '-c', 'user.email=dispatch@localhost']; };
  const head = async r => { const x = await git(r, ['rev-parse', '-q', '--verify', 'HEAD'], { allowFail: true }); return x.code ? null : x.stdout.trim(); };
  const remoteHead = async (r, branch) => { const x = await git(r, ['rev-parse', '-q', '--verify', `refs/remotes/${REMOTE}/${branch}`], { allowFail: true }); return x.code ? null : x.stdout.trim(); };

  // Makes the vault a git work tree with Dispatch's ignore and attribute blocks, the remote, and the links excluded.
  async function prepare(r, s) {
    if (!exists(path.join(r, '.git'))) {
      await git(r, ['init', '-q']);
      await git(r, ['symbolic-ref', 'HEAD', `refs/heads/${s.branch}`]);
    }
    for (const [k, v] of [['core.autocrlf', 'false'], ['core.safecrlf', 'false'], ['core.precomposeunicode', 'true']]) await git(r, ['config', k, v]);
    managedBlock(path.join(r, '.gitignore'), IGNORE);
    managedBlock(path.join(r, '.gitattributes'), ATTRIBUTES);
    const links = linksIn(r);
    managedBlock(path.join(r, '.git', 'info', 'exclude'), links.map(escapeIgnore));
    const url = (await git(r, ['remote', 'get-url', REMOTE], { allowFail: true }));
    if (url.code) await git(r, ['remote', 'add', REMOTE, s.remote]);
    else if (url.stdout.trim() !== s.remote) await git(r, ['remote', 'set-url', REMOTE, s.remote]);
    return links;
  }
  // Undo a staging step: the index goes back to HEAD (or empty on an unborn branch); the files are not touched.
  const unstage = async r => { if (await head(r)) await git(r, ['reset', '-q']); else await git(r, ['rm', '-r', '-q', '--cached', '--ignore-unmatch', '.']); };
  // Stage everything, then check the commit before it exists: nothing in it may cross a folder link (HEAD included:
  // a folder tracked before it became a link would otherwise be deleted or copied), and its content must pass the
  // secret check. On a stop nothing is committed and the index is left as it was.
  async function commitLocal(r, s, id) {
    const cur = await head(r);
    const before = cur ? await boundary(r, cur) : [];
    if (before.length) return { boundary: before, where: 'the last commit' };
    await git(r, ['add', '-A']);
    const bad = await boundary(r, null);
    if (bad.length) { await unstage(r); return { boundary: bad, where: 'the changes on this computer' }; }
    const items = await indexBlobs(r);
    const hits = await scanBlobs(r, items, cur ? ['HEAD'] : [], s.allowSecrets);
    if (hits.length) { await unstage(r); return { hits }; }
    const staged = z((await git(r, ['diff', '--cached', '--name-only', '-z'])).stdout);
    if (!staged.length) return { committed: 0 };
    await git(r, [...id, 'commit', '-q', '--no-verify', '-m', `Vault: changes on ${host}`]);
    return { committed: staged.length };
  }
  // Merge the fetched branch without committing, keep both versions of every conflict (see the header), check the
  // result like a local commit (both parents count as known), then commit it. A stop aborts the merge.
  async function merge(r, s, id) {
    const theirs = `refs/remotes/${REMOTE}/${s.branch}`, before = await head(r);
    const base = before ? (await git(r, ['merge-base', before, theirs], { allowFail: true })).stdout.trim() : '';
    const incoming = await boundary(r, theirs, base || undefined);
    if (incoming.length) return { boundary: incoming, where: 'the other computer\'s version' };
    if (!before) { await git(r, ['checkout', '-q', '-B', s.branch, theirs]); return { pulled: z((await git(r, ['ls-files', '-z'])).stdout).length, conflicts: [] }; }
    const m = await git(r, [...id, 'merge', '-q', '--no-commit', '--no-edit', '--allow-unrelated-histories', theirs], { allowFail: true });
    const conflicts = [];
    if (m.code) {
      const stages = new Map();
      for (const rec of z((await git(r, ['ls-files', '-u', '-z'])).stdout)) { const mm = rec.match(/^(\d+) ([0-9a-f]+) (\d)\t(.*)$/s); if (mm) { const e = stages.get(mm[4]) || {}; e[mm[3]] = { mode: mm[1], sha: mm[2] }; stages.set(mm[4], e); } }
      if (!stages.size) { await git(r, ['merge', '--abort'], { allowFail: true }); throw new Error(`The merge stopped without a file conflict: ${m.stderr.trim().split('\n').slice(-2).join(' ')}`); }
      const when = stampNow(now());
      const blob = async sha => (await git(r, ['cat-file', 'blob', sha], { encoding: 'buffer' })).stdout;
      for (const [rel, st] of stages) {
        const file = path.join(r, ...rel.split('/'));
        const ours = st['2'] ? await blob(st['2'].sha) : null, other = st['3'] ? await blob(st['3'].sha) : null;
        fs.mkdirSync(path.dirname(file), { recursive: true });
        if (ours && other) {
          let n = 1, copy; do { copy = conflictName(rel, when, n++); } while (exists(path.join(r, ...copy.split('/'))));
          fs.writeFileSync(file, ours); fs.writeFileSync(path.join(r, ...copy.split('/')), other);
          await git(r, ['add', '--', rel, copy]);
          conflicts.push({ path: rel, copy, at: now().toISOString() });
        } else {
          // deleted on one side, changed on the other: the changed content stays
          fs.writeFileSync(file, ours || other); await git(r, ['add', '--', rel]);
          conflicts.push({ path: rel, copy: rel, kept: ours ? 'this computer (deleted on the other)' : 'the other computer (deleted here)', at: now().toISOString() });
        }
      }
    }
    if (exists(path.join(r, '.git', 'MERGE_HEAD'))) {
      const bad = await boundary(r, null);
      const hits = bad.length ? [] : await scanBlobs(r, await indexBlobs(r), ['HEAD', theirs], s.allowSecrets);
      if (bad.length || hits.length) { await git(r, ['merge', '--abort'], { allowFail: true }); return bad.length ? { boundary: bad, where: 'the merge result' } : { hits }; }
      await git(r, [...id, 'commit', '-q', '--no-verify', '-m', `Vault: merge from ${REMOTE}/${s.branch} on ${host}${conflicts.length ? `, ${conflicts.length} conflict(s) kept as copies` : ''}`]);
    }
    const after = await head(r);
    const pulled = before && after && before !== after ? z((await git(r, ['diff', '--name-only', '-z', before, after])).stdout).length : 0;
    return { pulled, conflicts };
  }

  async function runOnce() {
    const s = settings(globalDir), r = root();
    if (!s.enabled) return { ok: false, state: 'off', message: 'Vault sync is off.' };
    if (!r || !fs.existsSync(r)) return { ok: false, state: 'error', message: 'Vault mode is off or the vault folder is missing.' };
    if (!s.remote) return { ok: false, state: 'error', message: 'Set the remote address first.' };
    if (!(await gitAvailable())) return { ok: false, state: 'error', message: 'git was not found. Install git and try again.' };
    for (const f of ['MERGE_HEAD', 'rebase-merge', 'rebase-apply', 'CHERRY_PICK_HEAD']) if (exists(path.join(r, '.git', f))) return { ok: false, state: 'error', message: 'The vault repository is in the middle of a merge or rebase. Finish or abort it first (git status in the vault folder).' };
    const out = { ok: true, state: 'ok', committed: 0, pulled: 0, pushed: false, conflicts: [], secretHits: [], excluded: [] };
    const id = await identity(r);
    const locked = fn => withFileLock(lock(), fn, { timeoutMs: 60000 });
    const stop = (x, msg) => x.boundary ? { ...out, ok: false, state: 'boundary', boundary: x.boundary, message: boundaryMessage(x.boundary, x.where) } : { ...out, ok: false, state: 'secret', secretHits: x.hits, message: msg };
    for (let attempt = 1; attempt <= 3; attempt++) {
      const local = await locked(async () => { out.excluded = await prepare(r, s); return commitLocal(r, s, id); });
      if (local.hits || local.boundary) return stop(local, `Nothing was sent: ${(local.hits || []).length} item(s) look like a password, token or key, or cannot be checked. Remove them, or allow one you checked.`);
      out.committed += local.committed || 0;
      const fetched = await git(r, ['fetch', '-q', '--no-tags', REMOTE, `+refs/heads/${s.branch}:refs/remotes/${REMOTE}/${s.branch}`], { allowFail: true });
      if (fetched.code && !/couldn't find remote ref|could not find remote ref/i.test(fetched.stderr)) throw new Error(`git fetch: ${fetched.stderr.trim().split('\n').slice(-2).join(' ')}`);
      const theirs = fetched.code ? null : await remoteHead(r, s.branch);
      if (theirs) {
        const merged = await locked(async () => { const pre = await commitLocal(r, s, id); if (pre.hits || pre.boundary) return pre; return merge(r, s, id); });
        if (merged.hits || merged.boundary) return stop(merged, 'Nothing was sent: the merge result holds something that looks like a secret or cannot be checked.');
        out.pulled += merged.pulled; out.conflicts.push(...merged.conflicts);
      }
      // One fixed commit is checked and exactly that commit is sent, whatever HEAD does in the meantime.
      const sha = await head(r);
      if (!sha) { out.message = 'The vault is empty and so is the remote.'; break; }
      if (theirs && (await git(r, ['merge-base', '--is-ancestor', sha, theirs], { allowFail: true })).code === 0) break; // nothing to send
      const bad = await historyBoundary(r, sha, theirs);
      if (bad.length) return stop({ boundary: bad, where: 'the commits to send' });
      const hits = await scanBlobs(r, await outgoingBlobs(r, sha, theirs), theirs ? [theirs] : [], s.allowSecrets);
      if (hits.length) return stop({ hits }, `Nothing was sent: commits waiting to go hold ${hits.length} item(s) that look like a secret or cannot be checked. Remove them from those commits, or allow one you checked.`);
      const pushed = await git(r, ['push', '-q', REMOTE, `${sha}:refs/heads/${s.branch}`], { allowFail: true });
      if (!pushed.code) { out.pushed = true; out.sent = sha; break; }
      if (!/rejected|non-fast-forward|fetch first|stale info/i.test(pushed.stderr) || attempt === 3) throw new Error(`git push: ${pushed.stderr.trim().split('\n').slice(-2).join(' ')}`);
      // someone pushed in between: fetch, merge and try again
    }
    const ahead = await git(r, ['rev-list', '--count', `${REMOTE}/${s.branch}..HEAD`], { allowFail: true });
    out.ahead = ahead.code ? null : Number(ahead.stdout.trim());
    return out;
  }
  // One run at a time per process; the result is kept in vault-sync-status.json.
  function run() {
    if (running) return running;
    const started = now().toISOString();
    running = (async () => {
      const prev = readStatus();
      let res; try { res = await runOnce(); } catch (e) { res = { ok: false, state: 'error', message: String(e.message || e) }; }
      const keep = (prev.conflicts || []).filter(c => root() && exists(path.join(root(), ...String(c.copy).split('/'))));
      return writeStatus({ ...res, conflicts: [...keep, ...(res.conflicts || [])], at: started, finished: now().toISOString() });
    })().finally(() => { running = null; });
    return running;
  }
  // The user looked at a reported line and says it is not a secret: lines with that hash pass from now on.
  function allow(hashes) { const s = settings(globalDir); return saveSettings(globalDir, { allowSecrets: [...s.allowSecrets, ...[].concat(hashes).map(String)] }); }
  return { status, run, allow, settings: () => settings(globalDir), saveSettings: p => saveSettings(globalDir, p) };
}

module.exports = { create, settings, saveSettings, checkRemote, scanBlobs, readObjects, boundary, historyBoundary, inLink, asText, lineHash, linksIn, conflictName, managedBlock, REMOTE, DEFAULTS };
