// Vault quick capture and session traces (vault mode only).
// Adapted from avenoxai/avenoxbeyin (MIT; see desktop/THIRD_PARTY_LICENSES.md): the ideas of "yakala" (drop a
// thought into the brain now, sort it later) and "chat-trace" (a short, findable record of a session that ran
// outside the app). No code taken. Differences: a capture is one unchecked Markdown task line in the day's file
// (daily/YYYY-MM-DD.md, section "## Gelen kutusu"), so Obsidian shows and ticks it; a trace is built from the
// session transcript without any model call (prompt count, first prompt, edited files), masked for secrets.
//
// Writers outside the app (the Go CLI `dispatch beyin ekle`, the Claude Code / Codex hooks) never touch the vault:
// they drop a JSON request into <globalDir>/vault-inbox/, and drain() applies it here through the vault's own lock,
// secret filter and atomic writes. A request that cannot be applied for good goes to vault-inbox/rejected/.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { frontmatter } = require('./vault.cjs');

const INBOX_HEADING = 'Gelen kutusu';
const MAX_TEXT = 4000;
const pad = n => String(n).padStart(2, '0');
const stamp = d => ({ day: `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`, time: `${pad(d.getHours())}:${pad(d.getMinutes())}` });
const hash = s => crypto.createHash('sha256').update(String(s)).digest('hex');
const when = at => { const d = at ? new Date(at) : new Date(); return isNaN(d) ? new Date() : d; };
const oneLine = s => String(s || '').replace(/\s+/g, ' ').trim();
const cleanProject = p => oneLine(p).replace(/[·<>]/g, '-').slice(0, 80);
const eolOf = text => (text.includes('\r\n') ? '\r\n' : '\n');

// Inserts lines at the end of the "## <heading>" section of a Markdown text (before the next "## " heading),
// or appends that section when the text has none. Works on LF text.
function addToSection(text, heading, lines) {
  const all = text.split('\n');
  const at = all.findIndex(l => l.trim() === `## ${heading}`);
  if (at < 0) return `${text.replace(/\s*$/, '')}\n\n## ${heading}\n\n${lines.join('\n')}\n`;
  let end = all.findIndex((l, i) => i > at && /^## /.test(l)); if (end < 0) end = all.length;
  let last = end - 1; while (last > at && !all[last].trim()) last--;
  return [...all.slice(0, last + 1), ...(last === at ? [''] : []), ...lines, ...(end < all.length ? [''] : []), ...all.slice(end)].join('\n').replace(/\n*$/, '\n');
}
// Applies fn(lfText) to the day file under the vault lock; creates the file with a daily frontmatter if needed.
function editDay(vault, day, fn) {
  const rel = `daily/${day}.md`;
  return vault.transaction(({ read, edit }) => {
    const cur = read(rel);
    if (!cur.exists) { const next = fn(`${frontmatter({ kind: 'daily', date: day })}# ${day}\n`); return next == null ? { status: 'unchanged', path: rel } : edit({ path: rel, expected_sha256: null, content: next }); }
    const eol = eolOf(cur.content), next = fn(cur.content.replace(/\r\n/g, '\n'));
    if (next == null) return { status: 'unchanged', path: rel, sha256: cur.sha256 };
    return edit({ path: rel, expected_sha256: cur.sha256, content: eol === '\r\n' ? next.replace(/\n/g, '\r\n') : next });
  });
}

// ── Quick capture ─────────────────────────────────────────────────────────
// One line: "- [ ] HH:MM · <project> · <text> <!-- yakala:<id> -->"; more lines of text are indented under it.
// The same request (same id) twice writes once.
async function capture(vault, { text, project, source = 'app', at, id } = {}) {
  const body = String(text ?? '').replace(/\r\n/g, '\n').trim();
  if (!body) throw new Error('The note is empty.');
  if (body.length > MAX_TEXT) throw new Error(`The note is ${body.length} characters; a quick note holds at most ${MAX_TEXT}. Write a longer one as a note in the vault.`);
  vault.checkSecrets(body);
  const d = when(at), { day, time } = stamp(d), proj = cleanProject(project);
  const key = String(id || hash([source, d.toISOString(), proj, body].join('\n')).slice(0, 12)).replace(/[^\w-]/g, '').slice(0, 40);
  const [first, ...rest] = body.split('\n');
  const lines = [`- [ ] ${time}${proj ? ` · ${proj}` : ''} · ${first.trim()} <!-- yakala:${key} -->`, ...rest.map(l => `      ${l}`.trimEnd())];
  const out = await editDay(vault, day, text => (text.includes(`<!-- yakala:${key} -->`) ? null : addToSection(text, INBOX_HEADING, lines)));
  return { ...out, id: key, day };
}

// Unticked capture lines of the last `days` days (newest first).
function pending(vault, { days = 30, project, limit = 100 } = {}) {
  let files = []; try { files = fs.readdirSync(vault.abs('daily')).filter(f => /^\d{4}-\d{2}-\d{2}\.md$/.test(f)).sort().reverse(); } catch {}
  const from = stamp(new Date(Date.now() - (Math.max(1, Number(days) || 30) - 1) * 86400000)).day, out = [];
  for (const f of files) {
    if (f.slice(0, 10) < from) break;
    const lines = String(vault.read(`daily/${f}`).content || '').split(/\r?\n/);
    lines.forEach((l, i) => {
      const m = l.match(/^- \[ \] (\d{2}:\d{2})(?: · (.*?))? · (.*) <!-- yakala:([\w-]+) -->\s*$/);
      if (!m) return;
      if (project && String(m[2] || '').toLowerCase() !== String(project).toLowerCase()) return;
      const more = []; for (let j = i + 1; j < lines.length && /^ {6}/.test(lines[j]); j++) more.push(lines[j].slice(6));
      out.push({ path: `daily/${f}`, line: i + 1, day: f.slice(0, 10), time: m[1], project: m[2] || '', text: [m[3], ...more].join('\n'), id: m[4] });
    });
  }
  return out.slice(0, Math.max(1, Math.min(500, Number(limit) || 100)));
}

// Ticks a capture line ("sorted"); the text stays where it is. done: false unticks it.
async function settle(vault, { path: rel, id, done = true } = {}) {
  if (!/^daily\/\d{4}-\d{2}-\d{2}\.md$/.test(String(rel || ''))) throw new Error('Give the path of a daily note, like daily/2026-12-12.md.');
  const key = String(id || '').replace(/[^\w-]/g, '');
  if (!key) throw new Error('Give the id of the note.');
  return editDay(vault, String(rel).slice(6, 16), text => {
    const re = new RegExp(`^- \\[${done ? ' ' : 'x'}\\] (.*<!-- yakala:${key} -->\\s*)$`, 'm');
    if (!re.test(text)) { if (new RegExp(`^- \\[${done ? 'x' : ' '}\\] .*<!-- yakala:${key} -->`, 'm').test(text)) return null; throw new Error('That note is not in the file any more.'); }
    return text.replace(re, (_m, tail) => `- [${done ? 'x' : ' '}] ${tail}`);
  });
}

// ── Session traces (hooks) ────────────────────────────────────────────────
const CLIENT_NAMES = { claude: 'Claude Code', codex: 'Codex' };
const MAX_TRANSCRIPT = 64 * 1024 * 1024;
const textOf = c => (typeof c === 'string' ? c : Array.isArray(c) ? c.filter(p => p && p.type === 'text').map(p => p.text).join('\n') : '');
// A prompt the person typed: not a tool result, not a wrapped command or reminder, not a meta line.
const humanPrompt = t => { const s = String(t || '').trim(); return s && !/^<(command-|local-command|system-reminder|user-prompt-submit-hook|bash-)/.test(s) && !/^Caveat: /.test(s); };
const EDIT_TOOLS = new Set(['Edit', 'Write', 'MultiEdit', 'NotebookEdit']);
const PATCH_FILE = /^\*\*\* (?:Add|Update|Delete) File: (.+)$/gm;

// What a transcript says about its session, read without any model: prompt count, the first prompt, the files the
// agent edited, first and last time. skip: true when the session was not started by a person (SDK / exec runs).
function summarize(client, file) {
  const out = { prompts: 0, first: '', files: [], start: '', end: '', skip: false };
  let raw; try { const st = fs.statSync(file); if (!st.isFile() || st.size > MAX_TRANSCRIPT) return out; raw = fs.readFileSync(file, 'utf8'); } catch { return out; }
  const files = new Set();
  for (const line of raw.split('\n')) {
    if (!line.trim()) continue;
    let e; try { e = JSON.parse(line); } catch { continue; }
    if (!e || typeof e !== 'object') continue;
    const ts = String(e.timestamp || ''); if (ts) { if (!out.start) out.start = ts; out.end = ts; }
    if (client === 'codex') {
      const p = e.payload || {};
      if (e.type === 'session_meta' && (/exec/i.test(String(p.originator || '')) || /^exec$/i.test(String(p.source || '')))) out.skip = true;
      if (e.type === 'event_msg' && p.type === 'user_message' && humanPrompt(p.message)) { out.prompts++; if (!out.first) out.first = String(p.message); }
      if (e.type === 'response_item' && /call$/.test(String(p.type || ''))) { const s = `${p.arguments || ''}\n${p.input || ''}`; for (const m of s.replace(/\\n/g, '\n').matchAll(PATCH_FILE)) files.add(m[1].trim()); }
      continue;
    }
    if (e.isSidechain || e.isMeta) continue;
    const msg = e.message || {};
    if (e.type === 'user' && msg.role === 'user') {
      const parts = Array.isArray(msg.content) ? msg.content : [];
      if (parts.some(p => p && p.type === 'tool_result')) continue;
      const t = textOf(msg.content); if (humanPrompt(t)) { out.prompts++; if (!out.first) out.first = t; }
    } else if (e.type === 'assistant' && Array.isArray(msg.content)) {
      for (const p of msg.content) if (p && p.type === 'tool_use' && EDIT_TOOLS.has(p.name)) { const f = p.input && (p.input.file_path || p.input.notebook_path); if (f) files.add(String(f)); }
    }
  }
  out.files = [...files];
  return out;
}
const clock = iso => { const d = new Date(iso); return isNaN(d) ? '' : stamp(d).time; };
const relTo = (cwd, f) => { const r = cwd && path.isAbsolute(f) ? path.relative(cwd, f) : f; return (!r || r.startsWith('..') || path.isAbsolute(r) ? f : r).replace(/\\/g, '/'); };

// Writes (or rewrites in place) the trace of one session in the day file where the session started. Each
// session has its own marker, so a later hook event replaces its block and other blocks stay as they are.
async function trace(vault, { client = 'claude', session, transcript, cwd, project, at } = {}) {
  const c = CLIENT_NAMES[client] ? client : 'claude';
  if (!String(session || '').trim()) throw new Error('No session id.');
  const s = transcript ? summarize(c, transcript) : { prompts: 0, first: '', files: [], start: '', end: '', skip: false };
  if (s.skip) return { status: 'skipped', reason: 'not an interactive session' };
  if (!s.prompts) return { status: 'skipped', reason: 'no prompt typed yet' };
  const startAt = when(s.start || at), { day } = stamp(startAt), endAt = s.end ? when(s.end) : when(at);
  const marker = `<!-- oturum:${c}:${hash(session).slice(0, 12)} -->`;
  const proj = cleanProject(project), folder = cwd ? path.basename(String(cwd)) : '';
  const first = vault.mask(oneLine(s.first)).slice(0, 160);
  const shown = s.files.slice(0, 10).map(f => relTo(cwd, f)).map(f => vault.mask(f).replace(/`/g, "'"));
  const block = [
    `## ${stamp(startAt).time} · ${proj || folder || 'oturum'} · ${CLIENT_NAMES[c]} oturumu`,
    marker,
    ...(folder ? [`- Klasör: ${vault.mask(oneLine(cwd))}`] : []),
    `- Süre: ${stamp(startAt).time}–${stamp(endAt).time}, ${s.prompts} istem`,
    `- İlk istem: "${first}${oneLine(s.first).length > 160 ? '…' : ''}"`,
    ...(shown.length ? [`- Düzenlenen: ${shown.map(f => `\`${f}\``).join(', ')}${s.files.length > 10 ? ` (+${s.files.length - 10})` : ''}`] : []),
  ];
  const out = await editDay(vault, day, text => {
    const lines = text.split('\n'), at = lines.findIndex(l => l.trim() === marker);
    if (at < 1 || !/^## /.test(lines[at - 1])) return `${text.replace(/\s*$/, '')}\n\n${block.join('\n')}\n`;
    let end = lines.findIndex((l, i) => i > at && /^## /.test(l)); if (end < 0) end = lines.length;
    const next = [...lines.slice(0, at - 1), ...block, ...(end < lines.length ? [''] : []), ...lines.slice(end)].join('\n').replace(/\n*$/, '\n');
    return next === text ? null : next;
  });
  return { ...out, day };
}

// ── Inbox queue (requests from the CLI and the hooks) ─────────────────────
const inboxDir = globalDir => path.join(globalDir, 'vault-inbox');
const TRANSIENT = /Timed out|EBUSY|EPERM|EACCES|ENOENT.*lock/i;
function writeJson(file, value) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const tmp = `${file}.${crypto.randomBytes(4).toString('hex')}.tmp`;
  fs.writeFileSync(tmp, JSON.stringify(value, null, 2)); fs.renameSync(tmp, file);
}
// Applies every waiting request to the vault. openVault() returns the open vault, or null when vault mode is off
// (requests then wait). Each request version is claimed first: "<name>.json" is renamed to "<name>.<claim>.claimed",
// so a hook that writes a newer version of the same request meanwhile creates a new file that this run never
// touches. Only the claimed version is finished: removed when applied, moved to rejected/ (under its own claim
// name, never over another) when it fails for good (secret, empty text), put back when it fails for a passing reason
// (the lock is busy) unless a newer version arrived. A claim left by a run that stopped halfway is taken again
// as soon as its owner process is gone (see claimInfo). Writes <id>.result.json for a request that asked to wait for its answer (the CLI shows it).
// A claim's name records the request's age (for order), when the current owner took it and which process that is:
// "<name>.<order>-<taken>-<random>.<pid>.claimed". Ownership is decided from that record, never from file times (a
// rename keeps the old mtime): a claim is taken over only when its owner process no longer runs, or (against a
// reused process id) when the owner took it more than an hour ago, far longer than one request can take. Taking
// over writes a fresh "taken" time, so the new owner is never displaced in turn. pid 0 marks a claim given back
// after a passing failure. Claims in the formats of earlier versions are read too and taken over.
const CLAIM_RE = /^(.*)\.([0-9a-z]+)-([0-9a-z]+)-([0-9a-f]{8})\.(\d+)\.claimed$/;
const CLAIM_RE_V2 = /^(.*)\.([0-9a-z]+)-([0-9a-f]{8})\.(\d+)\.claimed$/; // <order>-<random>.<pid>, taken = order
const CLAIM_RE_V1 = /^(.*)\.([0-9a-z]+)([0-9a-f]{8})\.claimed$/; // <time><random>, no owner: from a closed older app
const OWNER_MAX_MS = 60 * 60000;
const claimName = (base, order, pid, taken = Date.now()) => `${base}.${order.toString(36)}-${taken.toString(36)}-${crypto.randomBytes(4).toString('hex')}.${pid}.claimed`;
function claimInfo(f) {
  let m = f.match(CLAIM_RE); if (m) return { base: m[1], start: parseInt(m[2], 36), taken: parseInt(m[3], 36), pid: Number(m[5]) };
  m = f.match(CLAIM_RE_V2); if (m) return { base: m[1], start: parseInt(m[2], 36), taken: parseInt(m[2], 36), pid: Number(m[4]) };
  m = f.match(CLAIM_RE_V1); if (m) return { base: m[1], start: parseInt(m[2], 36) || 0, taken: 0, pid: 0 };
  return null;
}
function ownerAlive(pid) {
  if (!pid) return false;
  if (pid === process.pid) return true;
  try { process.kill(pid, 0); return true; } catch (e) { return e.code === 'EPERM'; }
}
const claimFree = (info, now = Date.now()) => !ownerAlive(info.pid) || now - info.taken > OWNER_MAX_MS;
async function applyRequest(vault, req, id) {
  if (req.kind === 'capture') return capture(vault, { text: req.text, project: req.project, source: req.source || 'cli', at: req.at, id });
  if (req.kind === 'trace') return trace(vault, { client: req.client, session: req.session, transcript: req.transcript, cwd: req.cwd, project: req.project, at: req.at });
  throw new Error(`Unknown request kind "${req.kind}".`);
}
async function drain({ globalDir, openVault, apply = applyRequest }) {
  const dir = inboxDir(globalDir);
  let all = []; try { all = fs.readdirSync(dir); } catch { return { done: 0, rejected: 0, waiting: 0 }; }
  for (const f of all) if (/\.result\.json$/.test(f) || /\.tmp$/.test(f)) { try { if (Date.now() - fs.statSync(path.join(dir, f)).mtimeMs > 10 * 60000) fs.unlinkSync(path.join(dir, f)); } catch {} }
  const fresh = all.filter(f => /\.json$/.test(f) && !/\.result\.json$/.test(f) && !f.startsWith('.')).sort();
  const stale = all.map(f => ({ f, info: claimInfo(f) })).filter(x => x.info && claimFree(x.info)).sort((a, b) => a.info.start - b.info.start).map(x => x.f);
  if (!fresh.length && !stale.length) return { done: 0, rejected: 0, waiting: 0 };
  const vault = openVault();
  if (!vault) return { done: 0, rejected: 0, waiting: fresh.length + stale.length };
  // claim: older leftover claims first (they hold older versions), then the new requests in name order
  // A rename is atomic: of two processes taking the same file, one gets it and the other gets ENOENT.
  const claimed = [];
  for (const f of [...stale, ...fresh]) {
    const info = claimInfo(f), base = info ? info.base : f.replace(/\.json$/, ''), start = info ? info.start : Date.now();
    const mine = path.join(dir, claimName(base, start, process.pid));
    try { fs.renameSync(path.join(dir, f), mine); claimed.push({ name: `${base}.json`, file: mine, start }); } catch {}
  }
  let done = 0, rejected = 0, waiting = 0;
  for (const { name, file, start } of claimed) {
    let req; try { req = JSON.parse(fs.readFileSync(file, 'utf8').replace(/^\uFEFF/, '')); } catch (e) { if (e.code === 'ENOENT') continue; req = null; }
    const id = String(req?.id || name.replace(/\.json$/, '')).replace(/[^\w-]/g, '').slice(0, 64);
    const answer = r => { if (req?.wait) try { writeJson(path.join(dir, `${id}.result.json`), r); } catch {} };
    try {
      if (!req || typeof req !== 'object') throw new Error('The request is not valid JSON.');
      const r = await apply(vault, req, id);
      try { fs.unlinkSync(file); } catch {}
      answer({ ok: true, ...r }); done++;
    } catch (e) {
      const msg = vault.mask(String(e.message || e));
      if (TRANSIENT.test(msg)) {
        // given back under a new unique name (owner 0, same start), so it never lands on a path a newer version
        // of the request may be written to; older versions are taken first next time
        try { fs.renameSync(file, path.join(dir, claimName(name.replace(/\.json$/, ''), start, 0))); } catch {}
        waiting++; continue;
      }
      try { writeJson(path.join(dir, 'rejected', path.basename(file).replace(/\.claimed$/, '.json')), { ...(req && typeof req === 'object' ? { ...req, text: req.text != null ? vault.mask(String(req.text)) : undefined } : {}), error: msg, rejectedAt: new Date().toISOString() }); fs.unlinkSync(file); } catch {}
      answer({ ok: false, error: msg }); rejected++;
    }
  }
  return { done, rejected, waiting };
}
// Requests still waiting and the ones that were refused (newest first), for the Brain panel.
function inbox(globalDir) {
  const dir = inboxDir(globalDir), list = sub => { try { return fs.readdirSync(path.join(dir, sub)).filter(f => /\.json$/.test(f) && !/\.result\.json$/.test(f)); } catch { return []; } };
  const rejected = list('rejected').map(f => { try { const r = JSON.parse(fs.readFileSync(path.join(dir, 'rejected', f), 'utf8')); return { file: f, kind: r.kind, text: r.text ? String(r.text).slice(0, 200) : '', project: r.project || '', error: r.error, at: r.rejectedAt }; } catch { return null; } }).filter(Boolean).sort((a, b) => String(b.at).localeCompare(String(a.at)));
  let claims = 0; try { claims = fs.readdirSync(dir).filter(f => /\.claimed$/.test(f)).length; } catch {}
  return { waiting: list('').length + claims, rejected };
}
// Drops a refused request (after the user saw it).
function dismiss(globalDir, file) {
  const name = path.basename(String(file || ''));
  if (!/^[\w.-]+\.json$/.test(name)) throw new Error('Not a request file.');
  try { fs.unlinkSync(path.join(inboxDir(globalDir), 'rejected', name)); } catch (e) { if (e.code !== 'ENOENT') throw e; }
  return true;
}
// Queues a request the way the CLI does (tests, and the app when the vault is busy).
function enqueue(globalDir, req) {
  const id = String(req.id || `${Date.now().toString(36)}-${crypto.randomBytes(4).toString('hex')}`).replace(/[^\w-]/g, '');
  writeJson(path.join(inboxDir(globalDir), `${id}.json`), { ...req, id });
  return id;
}

module.exports = { capture, pending, settle, trace, summarize, drain, applyRequest, claimInfo, claimName, inbox, dismiss, enqueue, inboxDir, addToSection, INBOX_HEADING };
