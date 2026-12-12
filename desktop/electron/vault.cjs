// Dispatch vault: one Markdown folder as the single source of boss memory for every project.
// Adapted from avenoxai/avenoxbeyin (MIT); see desktop/THIRD_PARTY_LICENSES.md. No code taken, the
// behaviour is rewritten here: Markdown is the source (JSON or flat YAML frontmatter with kind,
// visibility, validity, supersedes, review_at), a derived index lives outside the vault, note edits
// are SHA-256 checked with anchors that must match once, Turkish text is folded and lightly stemmed,
// writes that look like secrets are refused.
// Index: node:sqlite FTS5 when it loads (Electron 45 ships it), otherwise the same BM25 in plain JS.
// Folder links (Windows junctions) inside the vault are followed, so a project folder can live in its own git repo.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { KnowledgeGraphManager, withFileLock } = require('./memory-graph.cjs');

const COMPANION_FILES = ['Core.md', 'Kurallar.md', 'Kurallar-Detay.md', 'Threads.md', 'Last-Session.md', 'Journal.md'];
const PROJECT_FILES = ['Core.md', 'Kurallar.md', 'Kararlar.md', 'Olgular.md', 'Threads.md', 'Last-Session.md'];
const RETIRED = new Set(['archived', 'retired', 'superseded', 'deprecated', 'obsolete', 'replaced', 'arsiv', 'arşiv', 'eski', 'emekli', 'gecersiz', 'geçersiz']);
const sha256 = buf => crypto.createHash('sha256').update(buf).digest('hex');
const posix = p => p.split(path.sep).join('/');

// ── Text: Turkish folding, a small suffix stemmer, BM25 terms ──────────────
const FOLD = { 'ı': 'i', 'İ': 'i', 'ş': 's', 'Ş': 's', 'ğ': 'g', 'Ğ': 'g', 'ü': 'u', 'Ü': 'u', 'ö': 'o', 'Ö': 'o', 'ç': 'c', 'Ç': 'c' };
const fold = s => String(s || '').replace(/[ıİşŞğĞüÜöÖçÇ]/g, c => FOLD[c]).normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
const SUFFIXES = ['lerinden', 'larindan', 'lerinde', 'larinda', 'lerini', 'larini', 'lerin', 'larin', 'leri', 'lari', 'ler', 'lar', 'inin', 'unun', 'nin', 'nun', 'inde', 'unda', 'ndan', 'nden', 'dan', 'den', 'tan', 'ten', 'yla', 'yle', 'ini', 'unu', 'da', 'de', 'ta', 'te', 'la', 'le', 'si', 'su', 'yi', 'yu', 'in', 'un', 'i', 'u', 'a', 'e'];
const stem = w => { if (w.length < 5 || /\d/.test(w)) return w; for (const s of SUFFIXES) if (w.endsWith(s) && w.length - s.length >= 3) return w.slice(0, -s.length); return w; };
const STOP = new Set(['ve', 'ile', 'bir', 'bu', 'su', 'da', 'de', 'mi', 'ne', 'icin', 'the', 'a', 'an', 'of', 'to', 'and', 'or', 'in', 'on', 'is', 'for', 'with']);
const terms = text => (fold(text).match(/[a-z0-9]+/g) || []).filter(w => !STOP.has(w)).map(stem);

// ── Secrets: writes that look like a password, token or key are refused ──
const SECRET_PATTERNS = [
  ['private key', /-----BEGIN [A-Z ]*PRIVATE KEY-----/],
  ['API key', /\b(sk|rk|pk)-(live-|proj-|ant-)?[A-Za-z0-9_-]{20,}/],
  ['GitHub token', /\b(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{30,}|\bgithub_pat_[A-Za-z0-9_]{30,}/],
  ['Slack token', /\bxox[abprs]-[A-Za-z0-9-]{10,}/],
  ['AWS key', /\bAKIA[0-9A-Z]{16}\b/],
  ['Google API key', /\bAIza[0-9A-Za-z_-]{35}\b/],
  ['JWT', /\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/],
  ['bearer token', /\bBearer\s+[A-Za-z0-9._~+/-]{20,}/],
  ['password or token value', /\b(password|passwd|pwd|parola|şifre|sifre|api[_-]?key|secret|token|access[_-]?key)\b\s*[:=]\s*["']?[^\s"'`]{6,}/i],
];
function findSecret(...texts) {
  for (const t of texts) { if (t == null) continue; const s = typeof t === 'string' ? t : JSON.stringify(t); for (const [label, re] of SECRET_PATTERNS) if (re.test(s)) return label; }
  return null;
}

// ── Markdown: frontmatter (JSON or flat YAML) and heading sections ─────────
const unquote = v => { const s = String(v).trim(); if (/^".*"$/.test(s)) { try { return JSON.parse(s); } catch { return s.slice(1, -1); } } if (/^'.*'$/.test(s)) return s.slice(1, -1).replace(/''/g, "'"); if (/^(true|false)$/.test(s)) return s === 'true'; if (/^-?\d+(\.\d+)?$/.test(s)) return Number(s); return s; };
function parseYaml(raw) {
  const out = {}; let listKey = null;
  for (const line of raw.split(/\r?\n/)) {
    if (!line.trim() || /^\s*#/.test(line)) continue;
    const item = line.match(/^\s*-\s+(.*)$/);
    if (item && listKey) { (out[listKey] = out[listKey] || []).push(unquote(item[1])); continue; }
    const kv = line.match(/^([^\s:#][^:]*):(?:\s+(.*))?$/);
    if (!kv) continue;
    const key = kv[1].trim(), v = String(kv[2] || '').replace(/\s+#.*$/, '').trim();
    listKey = null;
    if (v === '') { out[key] = null; listKey = key; continue; }
    out[key] = /^\[.*\]$/.test(v) ? v.slice(1, -1).split(',').map(x => x.trim()).filter(Boolean).map(unquote) : unquote(v);
  }
  return out;
}
function parseNote(text) {
  const t = String(text).replace(/^﻿/, '');
  const m = t.match(/^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/);
  if (!m) return { meta: {}, body: t, bodyLine: 1 };
  let meta = {};
  if (m[1].trim().startsWith('{')) { try { const v = JSON.parse(m[1]); meta = v && typeof v === 'object' && !Array.isArray(v) ? v : {}; } catch {} } else meta = parseYaml(m[1]);
  return { meta, body: t.slice(m[0].length), bodyLine: m[0].split('\n').length - (m[0].endsWith('\n') ? 1 : 0) + 1 };
}
const frontmatter = meta => `---\n${JSON.stringify(meta, null, 2)}\n---\n`;
// Sections split at headings (not inside code fences); text before the first heading belongs to the title.
function sections(text, title) {
  const { body, bodyLine } = parseNote(text);
  const out = []; let cur = { heading: title, line: bodyLine, lines: [] }, fence = false;
  body.split(/\r?\n/).forEach((l, i) => {
    const n = bodyLine + i;
    if (/^\s*(```|~~~)/.test(l)) fence = !fence;
    const h = !fence && l.match(/^#{1,6}\s+(.+?)\s*#*\s*$/);
    if (h) { if (cur.lines.length) out.push(cur); cur = { heading: h[1], line: n, lines: [] }; }
    else if (l.trim()) cur.lines.push({ n, text: l.trim() });
  });
  if (cur.lines.length) out.push(cur);
  return out;
}

// ── Index stores: same interface, SQLite FTS5 or plain JS BM25 ────────────
function sqliteStore(file) {
  const { DatabaseSync } = require('node:sqlite');
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const db = new DatabaseSync(file);
  db.exec('PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;');
  db.exec('CREATE TABLE IF NOT EXISTS notes(path TEXT PRIMARY KEY, sig TEXT, info TEXT)');
  db.exec('CREATE VIRTUAL TABLE IF NOT EXISTS sec USING fts5(path UNINDEXED, heading UNINDEXED, line UNINDEXED, body UNINDEXED, terms)');
  const q = { put: db.prepare('INSERT OR REPLACE INTO notes(path, sig, info) VALUES (?, ?, ?)'), delNote: db.prepare('DELETE FROM notes WHERE path = ?'), delSec: db.prepare('DELETE FROM sec WHERE path = ?'), addSec: db.prepare('INSERT INTO sec(path, heading, line, body, terms) VALUES (?, ?, ?, ?, ?)') };
  return {
    kind: 'sqlite',
    sigs: () => new Map(db.prepare('SELECT path, sig FROM notes').all().map(r => [r.path, r.sig])),
    notes: () => db.prepare('SELECT info FROM notes').all().map(r => JSON.parse(r.info)),
    apply(puts, drops) {
      if (!puts.length && !drops.length) return;
      db.exec('BEGIN IMMEDIATE');
      try {
        for (const p of drops) { q.delNote.run(p); q.delSec.run(p); }
        for (const { info, sig, secs } of puts) { q.delSec.run(info.path); q.put.run(info.path, sig, JSON.stringify(info)); for (const s of secs) q.addSec.run(info.path, s.heading, s.line, JSON.stringify(s.lines), [...terms(s.heading), ...s.lines.flatMap(l => terms(l.text))].join(' ')); }
        db.exec('COMMIT');
      } catch (e) { db.exec('ROLLBACK'); throw e; }
    },
    query(ts, n) {
      if (!ts.length) return [];
      const match = [...new Set(ts)].map(t => `"${t}"`).join(' OR ');
      return db.prepare('SELECT path, heading, line, body, bm25(sec) AS score FROM sec WHERE sec MATCH ? ORDER BY score LIMIT ?').all(match, n)
        .map(r => ({ path: r.path, heading: r.heading, line: Number(r.line), lines: JSON.parse(r.body), score: -r.score }));
    },
    close: () => db.close(),
  };
}
function memoryStore() {
  const notes = new Map(), secs = new Map();
  return {
    kind: 'memory',
    sigs: () => new Map([...notes].map(([p, n]) => [p, n.sig])),
    notes: () => [...notes.values()].map(n => n.info),
    apply(puts, drops) {
      for (const p of drops) { notes.delete(p); secs.delete(p); }
      for (const { info, sig, secs: s } of puts) { notes.set(info.path, { info, sig }); secs.set(info.path, s.map(x => ({ ...x, w: [...terms(x.heading), ...x.lines.flatMap(l => terms(l.text))] }))); }
    },
    query(ts, n) {
      const docs = [...secs.entries()].flatMap(([p, list]) => list.map(s => ({ ...s, path: p })));
      const uniq = [...new Set(ts)], avg = docs.reduce((a, d) => a + d.w.length, 0) / Math.max(1, docs.length);
      const df = Object.fromEntries(uniq.map(t => [t, docs.filter(d => d.w.includes(t)).length]));
      return docs.map(d => {
        let score = 0;
        for (const t of uniq) { const tf = d.w.filter(w => w === t).length; if (!tf) continue; score += Math.log(1 + (docs.length - df[t] + 0.5) / (df[t] + 0.5)) * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * d.w.length / (avg || 1))); }
        return { path: d.path, heading: d.heading, line: d.line, lines: d.lines, score };
      }).filter(x => x.score > 0).sort((a, b) => b.score - a.score).slice(0, n);
    },
    close() {},
  };
}

// ── Files ─────────────────────────────────────────────────────────────────
function atomicWrite(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const tmp = path.join(path.dirname(file), `.${path.basename(file)}.${crypto.randomBytes(6).toString('hex')}.tmp`);
  try { fs.writeFileSync(tmp, text); fs.renameSync(tmp, file); } catch (e) { try { fs.unlinkSync(tmp); } catch {} throw e; }
}
const skipDir = name => name.startsWith('.') || /^(arsiv|arşiv|eski|node_modules)$/i.test(name);
const skipFile = name => !/\.md$/i.test(name) || name.startsWith('.') || /-oncesi-/i.test(name) || /\.bak/i.test(name);
// Walks the vault; directory links (junctions, symlinks) are followed once each.
function walk(root) {
  const out = [], seen = new Set();
  const visit = (dir, rel, depth) => {
    let real; try { real = fs.realpathSync(dir); } catch { return; }
    if (seen.has(real) || depth > 12) return; seen.add(real);
    let entries = []; try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const e of entries) {
      const abs = path.join(dir, e.name), r = rel ? `${rel}/${e.name}` : e.name;
      let isDir = e.isDirectory(), isFile = e.isFile();
      if (e.isSymbolicLink()) { try { const st = fs.statSync(abs); isDir = st.isDirectory(); isFile = st.isFile(); } catch { continue; } }
      if (isDir) { if (!skipDir(e.name)) visit(abs, r, depth + 1); }
      else if (isFile && !skipFile(e.name)) out.push(r);
    }
  };
  visit(root, '', 0);
  return out;
}

// One open vault per folder and settings in a process (the app builds a memory store per request); close() forgets it.
const opened = new Map();
function open(opts = {}) {
  const key = JSON.stringify([path.resolve(opts.root || ''), opts.stateDir, opts.companionDir || 'Ana', opts.secretFilter !== false, opts.store || '']);
  if (!opened.has(key)) { const v = openVault(opts); const close = v.close; v.close = () => { opened.delete(key); close(); }; opened.set(key, v); }
  return opened.get(key);
}
function openVault({ root, stateDir, companionDir = 'Ana', secretFilter = true, store: storeKind } = {}) {
  if (!root) throw new Error('No vault folder set.');
  root = path.resolve(root);
  const key = sha256(root.toLowerCase()).slice(0, 12);
  const state = path.join(stateDir, 'vault', key);
  let store;
  if (storeKind !== 'memory') { try { store = sqliteStore(path.join(state, 'index.sqlite')); } catch { store = null; } }
  if (!store) store = memoryStore();
  const lockFile = path.join(state, 'write.lock');

  // Paths: notes are addressed by vault-relative POSIX paths; nothing outside the vault is reachable.
  function abs(rel) {
    const clean = String(rel || '').replace(/\\/g, '/').replace(/^\/+/, '');
    const p = path.resolve(root, clean);
    if (!clean || (p !== root && !p.toLowerCase().startsWith(root.toLowerCase() + path.sep))) throw new Error(`Path "${rel}" is outside the vault.`);
    return p;
  }
  const relOf = p => posix(path.relative(root, p));
  const projectOf = (rel, meta) => { const m = rel.match(/^projeler\/([^/]+)\//i); return m ? m[1] : String(meta.project || ''); };
  const checkSecrets = (...texts) => { if (!secretFilter) return; const hit = findSecret(...texts); if (hit) throw new Error(`Refused: the text looks like it contains a ${hit}. Never write passwords, tokens or keys into memory.`); };

  function infoFor(rel, text) {
    const { meta } = parseNote(text);
    const title = (text.match(/^#\s+(.+)$/m) || [])[1] || path.posix.basename(rel, '.md');
    return { path: rel, title: String(meta.name || title).trim(), project: projectOf(rel, meta), kind: String(meta.kind || meta.type || ''), meta, updated: String(meta.updated_at || meta.updated || meta.modified || meta.created || '') };
  }
  // Stat signature per file; changed files are read again, missing ones dropped.
  function sync() {
    if (!fs.existsSync(root)) return { changed: 0, missing: true };
    const old = store.sigs(), now = new Set(), puts = [];
    for (const rel of walk(root)) {
      now.add(rel);
      let st; try { st = fs.statSync(path.join(root, rel)); } catch { continue; }
      const sig = `${st.size}:${Math.round(st.mtimeMs)}`;
      if (old.get(rel) === sig) continue;
      let text; try { text = fs.readFileSync(path.join(root, rel), 'utf8'); } catch { continue; }
      const info = infoFor(rel, text);
      puts.push({ info, sig, secs: sections(text, info.title) });
    }
    const drops = [...old.keys()].filter(p => !now.has(p));
    store.apply(puts, drops);
    return { changed: puts.length + drops.length };
  }
  // Notes left out of search and the prompt: private, rejected inferences, retired or superseded ones.
  function hiddenSet(list = store.notes()) {
    const out = new Set(), byId = new Map(), byName = new Map();
    for (const n of list) { if (n.meta.id) byId.set(String(n.meta.id), n.path); const b = path.posix.basename(n.path).toLowerCase(); byName.set(b, byName.has(b) ? null : n.path); }
    for (const n of list) {
      const m = n.meta;
      if (String(m.visibility || '').toLowerCase() === 'private' || /^untrusted$/i.test(String(m.trust || m.kind || ''))) out.add(n.path);
      if (String(m.validity || '').toLowerCase() === 'rejected' || RETIRED.has(String(m.status || '').toLowerCase())) out.add(n.path);
      for (const s of [].concat(m.supersedes || [])) { const v = String(s).replace(/^\[\[|\]\]$/g, ''); const target = byId.get(v) || (list.some(x => x.path === v) ? v : byName.get(path.posix.basename(v).toLowerCase())); if (target && target !== n.path) out.add(target); }
    }
    return out;
  }

  // Ranked sections with the heading and up to three matching lines (with line numbers).
  function search(query, { project, kind, limit = 8 } = {}) {
    sync();
    const ts = terms(query);
    if (!ts.length) return [];
    const list = store.notes(), info = new Map(list.map(n => [n.path, n])), hidden = hiddenSet(list);
    const want = p => !project || fold(p.project) === fold(project);
    const rows = store.query(ts, 400).filter(r => info.has(r.path) && !hidden.has(r.path) && want(info.get(r.path)) && (!kind || fold(info.get(r.path).kind) === fold(kind)));
    for (const r of rows) if (terms(r.heading).some(t => ts.includes(t)) || terms(info.get(r.path).title).some(t => ts.includes(t))) r.score *= 1.5;
    rows.sort((a, b) => b.score - a.score);
    return rows.slice(0, Math.max(1, Math.min(25, Number(limit) || 8))).map(r => {
      const n = info.get(r.path);
      const hits = r.lines.map(l => ({ l, k: terms(l.text).filter(t => ts.includes(t)).length })).filter(x => x.k).sort((a, b) => b.k - a.k).slice(0, 3).sort((a, b) => a.l.n - b.l.n);
      return { path: r.path, title: n.title, heading: r.heading, ...(n.project ? { project: n.project } : {}), ...(n.kind ? { kind: n.kind } : {}), lines: hits.map(x => `L${x.l.n}: ${x.l.text.slice(0, 300)}`) };
    });
  }
  function notes() { sync(); const list = store.notes(), hidden = hiddenSet(list); return list.filter(n => !hidden.has(n.path)); }

  function read(rel) {
    const file = abs(rel);
    let buf; try { buf = fs.readFileSync(file); } catch (e) { if (e.code === 'ENOENT') return { path: relOf(file), exists: false, content: null, sha256: null }; throw e; }
    return { path: relOf(file), exists: true, content: buf.toString('utf8'), sha256: sha256(buf) };
  }
  function backup(file, buf) {
    const dir = path.join(state, 'backups'); fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, `${new Date().toISOString().replace(/[:.]/g, '-')}-${relOf(file).replace(/[\\/:]/g, '__')}`), buf);
    const all = fs.readdirSync(dir).sort(); for (const f of all.slice(0, Math.max(0, all.length - 200))) try { fs.unlinkSync(path.join(dir, f)); } catch {}
  }
  const locked = fn => withFileLock(lockFile, async () => fn());
  // New note; never overwrites. meta becomes JSON frontmatter.
  async function create(rel, { content, meta, body } = {}) {
    const text = content != null ? String(content) : `${meta && Object.keys(meta).length ? frontmatter(meta) : ''}${body || ''}`;
    if (!/\.md$/i.test(String(rel))) throw new Error('Notes are Markdown files: the path must end in .md.');
    checkSecrets(text);
    const file = abs(rel);
    return locked(() => {
      if (fs.existsSync(file)) throw new Error(`"${relOf(file)}" already exists. Read it with memory_open and change it with memory_note_edit.`);
      atomicWrite(file, text);
      return { status: 'created', path: relOf(file), sha256: sha256(Buffer.from(text)) };
    });
  }
  // SHA-checked edit: expected_sha256 from memory_open; each edit's old text must occur exactly once.
  // content replaces the whole note (or creates it when expected_sha256 is null and it does not exist).
  async function edit({ path: rel, expected_sha256, edits, content } = {}) {
    checkSecrets(content, ...(edits || []).map(e => e && e.new));
    const file = abs(rel);
    return locked(() => {
      let old = null; try { old = fs.readFileSync(file); } catch (e) { if (e.code !== 'ENOENT') throw e; }
      if (old === null) {
        if (expected_sha256) throw new Error(`Conflict: "${relOf(file)}" does not exist any more.`);
        if (content == null) throw new Error('The note does not exist: give content to create it.');
        atomicWrite(file, String(content));
        return { status: 'created', path: relOf(file), sha256: sha256(Buffer.from(String(content))) };
      }
      if (expected_sha256 !== sha256(old)) throw new Error(`Conflict: "${relOf(file)}" changed since you read it. Read it again with memory_open and retry.`);
      let text = old.toString('utf8');
      if (content != null) text = String(content);
      else {
        if (!Array.isArray(edits) || !edits.length) throw new Error('Give edits ([{old, new}]) or content.');
        const crlf = text.includes('\r\n');
        for (const e of edits) {
          let o = String(e?.old ?? ''), n = String(e?.new ?? '');
          if (crlf) { o = o.replace(/\r?\n/g, '\r\n'); n = n.replace(/\r?\n/g, '\r\n'); }
          const count = o ? text.split(o).length - 1 : 0;
          if (count !== 1) throw new Error(count ? `Conflict: the anchor "${o.slice(0, 60)}" occurs ${count} times; give a longer one.` : `Conflict: the anchor "${o.slice(0, 60)}" was not found.`);
          text = text.replace(o, () => n);
        }
      }
      if (text === old.toString('utf8')) return { status: 'unchanged', path: relOf(file), sha256: sha256(old) };
      backup(file, old); atomicWrite(file, text);
      return { status: 'written', path: relOf(file), sha256: sha256(Buffer.from(text)) };
    });
  }
  // Moves a note into the vault archive instead of deleting it.
  function retire(rel) {
    const file = abs(rel), day = new Date().toISOString().slice(0, 10);
    const dest = path.join(root, 'Arsiv', 'silinen', `${day}-${path.basename(file)}`);
    fs.mkdirSync(path.dirname(dest), { recursive: true });
    fs.renameSync(file, fs.existsSync(dest) ? dest.replace(/\.md$/i, `-${crypto.randomBytes(3).toString('hex')}.md`) : dest);
  }
  const projects = () => { try { return fs.readdirSync(path.join(root, 'projeler'), { withFileTypes: true }).filter(e => e.isDirectory() || e.isSymbolicLink()).map(e => e.name).sort(); } catch { return []; } };
  const projectDir = name => `projeler/${String(name).replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').trim()}`;

  const vault = { root, state, companionDir, store: store.kind, abs, relOf, sync, search, notes, read, create, edit, retire, projects, projectDir, checkSecrets, locked, touch: () => { }, close: () => store.close() };
  const graphs = new Map();
  vault.graph = dirRel => { if (!graphs.has(dirRel)) graphs.set(dirRel, new VaultGraph(vault, dirRel)); return graphs.get(dirRel); };
  return vault;
}

// ── Entities as notes: <dir>/hafiza/<name>.md, so the boss's graph tools keep working in vault mode ──
// One note per entity: JSON frontmatter (name, kind = entity type, summary, pinned, updated_at), facts as
// a bullet list, relations as "- <type> [[<to>]]" under "## İlişkiler". Other text in the note is kept.
const REL_HEADING = /^##\s+(İlişkiler|Iliskiler|Relations)\s*$/i;
const fileName = name => `${String(name).replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '').slice(0, 120) || 'entity'}.md`;
function parseEntity(text, base) {
  const { meta, body } = parseNote(text);
  const lines = body.split(/\r?\n/);
  const name = String(meta.name || (body.match(/^#\s+(.+)$/m) || [])[1] || base).trim();
  const observations = [], prose = [], relations = [], tail = [];
  let part = 'main';
  for (const l of lines) {
    if (/^#\s+/.test(l) && part === 'main' && !observations.length && !prose.length) continue;
    if (REL_HEADING.test(l)) { part = 'rel'; continue; }
    if (/^##\s+/.test(l)) part = 'tail';
    if (part === 'main') { const b = l.match(/^[-*]\s+(.*\S)\s*$/); if (b) observations.push(b[1]); else if (l.trim()) prose.push(l); }
    else if (part === 'rel') { const r = l.match(/^[-*]\s+(.+?)\s+\[\[([^\]|]+)(?:\|[^\]]*)?\]\]\s*$/); if (r) relations.push({ from: name, relationType: r[1], to: r[2].trim() }); else if (l.trim()) tail.push(l); }
    else tail.push(l);
  }
  const { name: _n, kind, entityType, summary, pinned, updated_at, updatedAt, ...rest } = meta;
  return { entity: { name, entityType: String(kind || entityType || 'note'), observations }, extra: { summary: String(summary || ''), pinned: !!pinned, updatedAt: String(updated_at || updatedAt || ''), _meta: rest, _prose: prose, _tail: tail.join('\n').trim() }, relations };
}
function renderEntity(e, m, relations) {
  const meta = { ...(m._meta || {}), name: e.name, kind: e.entityType, summary: m.summary || '', pinned: !!m.pinned, updated_at: m.updatedAt || new Date().toISOString() };
  if (!meta.visibility) meta.visibility = 'internal';
  return `${frontmatter(meta)}# ${e.name}\n\n${(m._prose || []).length ? m._prose.join('\n') + '\n\n' : ''}${e.observations.map(o => `- ${o}`).join('\n')}${e.observations.length ? '\n' : ''}${relations.length ? `\n## İlişkiler\n\n${relations.map(r => `- ${r.relationType} [[${r.to}]]`).join('\n')}\n` : ''}${m._tail ? `\n${m._tail}\n` : ''}`;
}
class VaultGraph extends KnowledgeGraphManager {
  constructor(vault, dirRel) { super(path.join(vault.state, `graph-${sha256(dirRel).slice(0, 10)}`)); this.vault = vault; this.dirRel = dirRel; this.loaded = new Map(); }
  get dir() { return this.vault.abs(`${this.dirRel}/hafiza`); }
  async load() {
    const graph = { entities: [], relations: [] }; this.loaded = new Map();
    let files = []; try { files = fs.readdirSync(this.dir).filter(f => /\.md$/i.test(f) && !f.startsWith('.')); } catch {}
    for (const f of files) {
      const file = path.join(this.dir, f), text = fs.readFileSync(file, 'utf8');
      const { entity, extra, relations } = parseEntity(text, f.replace(/\.md$/i, ''));
      if (graph.entities.some(x => x.name === entity.name)) continue;
      graph.entities.push(entity); this.extra.set(entity, extra); graph.relations.push(...relations);
      this.loaded.set(entity.name, { file, state: JSON.stringify([entity, extra, relations]) });
    }
    return { graph, unreadable: [] };
  }
  async save(graph) {
    const byFrom = new Map(); for (const r of graph.relations) byFrom.set(r.from, [...(byFrom.get(r.from) || []), r]);
    const writes = [];
    for (const e of graph.entities) {
      const rels = byFrom.get(e.name) || [], m = this.meta(e), was = this.loaded.get(e.name);
      if (was && was.state === JSON.stringify([e, m, rels])) continue;
      const text = renderEntity(e, m, rels);
      this.vault.checkSecrets(text);
      writes.push([was ? was.file : path.join(this.dir, fileName(e.name)), text]);
    }
    for (const [file, text] of writes) atomicWrite(file, text);
    const keep = new Set(graph.entities.map(e => e.name));
    for (const [name, { file }] of this.loaded) if (!keep.has(name)) this.vault.retire(this.vault.relOf(file));
    this.vault.touch();
  }
}

module.exports = { open, fold, stem, terms, parseNote, parseYaml, sections, findSecret, frontmatter, atomicWrite, walk, parseEntity, renderEntity, sha256, COMPANION_FILES, PROJECT_FILES };
