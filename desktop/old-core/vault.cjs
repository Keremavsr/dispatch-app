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
const SECRET_GLOBAL = SECRET_PATTERNS.map(([, re]) => new RegExp(re.source, re.flags.includes('g') ? re.flags : re.flags + 'g'));
// How many secret-looking values a text holds, and the text with each one replaced by [gizlendi].
const secretCount = t => SECRET_GLOBAL.reduce((n, re) => n + (String(t ?? '').match(re) || []).length, 0);
const maskSecrets = t => SECRET_GLOBAL.reduce((s, re) => s.replace(re, '[gizlendi]'), String(t ?? ''));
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
// apply(puts, drops, still): still(path, sig) re-checks the file inside the write, so a scan that read an
// older version never overwrites what a newer scan stored. query(terms, n, allowed): allowed limits the
// paths before ranking (corpus statistics stay those of the whole vault, as in FTS5).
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
    apply(puts, drops, still) {
      if (!puts.length && !drops.length) return 0;
      let n = 0;
      db.exec('BEGIN IMMEDIATE');
      try {
        for (const p of drops) { if (still && !still(p, null)) continue; q.delNote.run(p); q.delSec.run(p); n++; }
        for (const { info, sig, raw, secs } of puts) { if (still && !still(info.path, raw)) continue; q.delSec.run(info.path); q.put.run(info.path, sig, JSON.stringify(info)); for (const s of secs) q.addSec.run(info.path, s.heading, s.line, JSON.stringify(s.lines), [...terms(s.heading), ...s.lines.flatMap(l => terms(l.text))].join(' ')); n++; }
        db.exec('COMMIT');
      } catch (e) { db.exec('ROLLBACK'); throw e; }
      return n;
    },
    query(ts, n, allowed) {
      if (!ts.length || (allowed && !allowed.length)) return [];
      const match = [...new Set(ts)].map(t => `"${t}"`).join(' OR ');
      const rows = allowed
        ? db.prepare('SELECT path, heading, line, body, bm25(sec) AS score FROM sec WHERE sec MATCH ? AND path IN (SELECT value FROM json_each(?)) ORDER BY score LIMIT ?').all(match, JSON.stringify(allowed), n)
        : db.prepare('SELECT path, heading, line, body, bm25(sec) AS score FROM sec WHERE sec MATCH ? ORDER BY score LIMIT ?').all(match, n);
      return rows.map(r => ({ path: r.path, heading: r.heading, line: Number(r.line), lines: JSON.parse(r.body), score: -r.score }));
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
    apply(puts, drops, still) {
      let n = 0;
      for (const p of drops) { if (still && !still(p, null)) continue; notes.delete(p); secs.delete(p); n++; }
      for (const { info, sig, raw, secs: s } of puts) { if (still && !still(info.path, raw)) continue; notes.set(info.path, { info, sig }); secs.set(info.path, s.map(x => ({ ...x, w: [...terms(x.heading), ...x.lines.flatMap(l => terms(l.text))] }))); n++; }
      return n;
    },
    query(ts, n, allowed) {
      const docs = [...secs.entries()].flatMap(([p, list]) => list.map(s => ({ ...s, path: p })));
      const uniq = [...new Set(ts)], avg = docs.reduce((a, d) => a + d.w.length, 0) / Math.max(1, docs.length);
      const df = Object.fromEntries(uniq.map(t => [t, docs.filter(d => d.w.includes(t)).length]));
      const ok = allowed ? new Set(allowed) : null;
      return docs.filter(d => !ok || ok.has(d.path)).map(d => {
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
// Like atomicWrite, but fails with EEXIST instead of replacing a file that is already there (a hard link
// of the finished temp file; a plain exclusive create where links are not possible).
function createExclusive(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const tmp = path.join(path.dirname(file), `.${path.basename(file)}.${crypto.randomBytes(6).toString('hex')}.tmp`);
  fs.writeFileSync(tmp, text);
  try { fs.linkSync(tmp, file); }
  catch (e) { if (e.code === 'EEXIST') throw e; fs.writeFileSync(file, text, { flag: 'wx' }); }
  finally { try { fs.unlinkSync(tmp); } catch {} }
}
const skipDir = name => name.startsWith('.') || /^(arsiv|arşiv|eski|node_modules)$/i.test(name);
const skipFile = name => !/\.md$/i.test(name) || name.startsWith('.') || /-oncesi-/i.test(name) || /\.bak/i.test(name);
const realOr = p => { try { return fs.realpathSync(p); } catch { return null; } };
const exists = p => { try { fs.lstatSync(p); return true; } catch { return false; } };
// Folder bounds follow the file system's own case rule: on a case-insensitive one (Windows, macOS by default)
// "Vault" and "vault" are one folder, on a case-sensitive one (Linux, a case-sensitive APFS volume, an NTFS folder
// with case sensitivity on) they are two. Probed once per folder: the path with every letter's case flipped is
// the same entry (same device and inode) only when the file system ignores case.
const caseCache = new Map();
function caseInsensitive(dir) {
  const asked = String(dir || '.');
  if (caseCache.has(asked)) return caseCache.get(asked);
  const real = realOr(dir) || path.resolve(asked);
  if (caseCache.has(real)) { caseCache.set(asked, caseCache.get(real)); return caseCache.get(real); }
  let ci = process.platform === 'win32' || process.platform === 'darwin';
  const flip = real.replace(/[a-z]/gi, c => (c === c.toLowerCase() ? c.toUpperCase() : c.toLowerCase()));
  if (flip !== real) {
    try {
      const a = fs.statSync(real, { bigint: true });
      try { const b = fs.statSync(flip, { bigint: true }); if (a.ino) ci = a.ino === b.ino && a.dev === b.dev; }
      catch (e) { if (e.code === 'ENOENT' || e.code === 'ENOTDIR') ci = false; }
    } catch {}
  }
  if (realOr(dir)) { caseCache.set(real, ci); caseCache.set(asked, ci); }
  return ci;
}
// p lies in dir (or is dir), compared whole component by whole component; ci: the file system ignores case.
const under = (p, dir, ci = caseInsensitive(dir)) => { const n = x => (ci ? String(x).toLowerCase() : String(x)); const a = n(p), b = n(dir).replace(/[\\/]+$/, ''); return a === b || a.startsWith(b + path.sep); };
const samePath = (a, b, ci = caseInsensitive(b)) => (ci ? String(a).toLowerCase() === String(b).toLowerCase() : String(a) === String(b));
// The real folders a vault may read: the vault and the targets of its trusted folder links that still point there.
function trustedRoots(root) {
  const out = [realOr(root) || root];
  for (const [rel, target] of Object.entries(readLinks(root))) {
    const at = realOr(path.join(root, ...String(rel).split('/'))), to = realOr(target);
    if (at && to && samePath(at, to)) out.push(to);
  }
  return out;
}
// Walks the vault. A directory link (junction, symlink) is followed once, and only when allow(realPath) says
// its real target may be read: by default only targets inside the vault itself.
function walk(root, allow) {
  const out = [], seen = new Set(), base = realOr(root) || root;
  const ci = caseInsensitive(base), key = p => (ci ? p.toLowerCase() : p);
  allow = allow || (real => under(real, base, ci));
  const visit = (dir, rel, depth) => {
    const real = realOr(dir); if (!real || !allow(real)) return;
    if (seen.has(key(real)) || depth > 12) return; seen.add(key(real));
    let entries = []; try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const e of entries) {
      const abs = path.join(dir, e.name), r = rel ? `${rel}/${e.name}` : e.name;
      let isDir = e.isDirectory(), isFile = e.isFile();
      if (e.isSymbolicLink()) { const rp = realOr(abs); if (!rp || !allow(rp)) continue; try { const st = fs.statSync(abs); isDir = st.isDirectory(); isFile = st.isFile(); } catch { continue; } }
      if (isDir) { if (!skipDir(e.name)) visit(abs, r, depth + 1); }
      else if (isFile && !skipFile(e.name)) out.push(r);
    }
  };
  visit(root, '', 0);
  return out;
}
// Folder links the vault trusts to lead outside it: written by the migration for a beyin/ folder that git
// tracks (projeler/<name> -> <repo>/beyin). Any other link that leads outside the vault is not followed.
const LINKS_FILE = '.dispatch-vault.json';
const readLinks = root => { try { const v = JSON.parse(fs.readFileSync(path.join(root, LINKS_FILE), 'utf8')).links; return v && typeof v === 'object' ? v : {}; } catch { return {}; } };
// Hidden from search and the prompt: private, untrusted, rejected inferences, retired.
const hiddenMeta = m => String(m.visibility || '').toLowerCase() === 'private' || /^untrusted$/i.test(String(m.trust || m.kind || '')) || String(m.validity || '').toLowerCase() === 'rejected' || RETIRED.has(String(m.status || '').toLowerCase());

// One open vault per folder and settings in a process (the app builds a memory store per request); close() forgets it.
const opened = new Map();
function open(opts = {}) {
  const key = JSON.stringify([path.resolve(opts.root || ''), opts.stateDir, opts.companionDir || 'Ana', opts.secretFilter !== false, opts.store || '', !!opts.watch]);
  if (!opened.has(key)) { const v = openVault(opts); const close = v.close; v.close = () => { opened.delete(key); close(); }; opened.set(key, v); }
  return opened.get(key);
}
const RECONCILE_MS = 30000, FRESH_MS = 2000;
function openVault({ root, stateDir, companionDir = 'Ana', secretFilter = true, store: storeKind, watch = false } = {}) {
  if (!root) throw new Error('No vault folder set.');
  root = path.resolve(root);
  // Keyed by the vault's real path, so two mappings of the same folder share the index and the lock.
  const realRoot = () => realOr(root) || root;
  const key = sha256(caseInsensitive(root) ? realRoot().toLowerCase() : realRoot()).slice(0, 12);
  const state = path.join(stateDir, 'vault', key);
  let store;
  if (storeKind !== 'memory') { try { store = sqliteStore(path.join(state, 'index.sqlite')); } catch { store = null; } }
  if (!store) store = memoryStore();
  // Every write to the vault (notes, entity notes, tools) takes this one lock, kept in the vault itself so
  // every Dispatch process and state folder that writes the same vault waits for the same file.
  const lockFile = path.join(realRoot(), '.dispatch', 'write.lock');
  const checkSecrets = (...texts) => { if (!secretFilter) return; const hit = findSecret(...texts); if (hit) throw new Error(`Refused: the text looks like it contains a ${hit}. Never write passwords, tokens or keys into memory.`); };

  // Real folders a vault path may lead to: the vault, and the targets of trusted links that still point there.
  const allowedRoots = () => trustedRoots(root);
  const allowed = real => allowedRoots().some(r => under(real, r));
  // Paths: notes are addressed by vault-relative POSIX paths. The text is checked first (no absolute paths,
  // no ..), then the real target: the deepest existing folder on the way is resolved through any links and
  // must lie in the vault or a trusted link target. Nothing is created when a check fails.
  function abs(rel) {
    const raw = String(rel ?? '');
    const clean = raw.replace(/\\/g, '/').replace(/^\.\/+/, '');
    if (!clean.trim() || clean.includes('\0') || /^\/|^[a-z]:/i.test(clean) || clean.split('/').some(s => s === '..')) throw new Error(`Path "${raw}" is not a vault path. Give a path inside the vault, like projeler/<name>/Notlar.md.`);
    return guard(path.resolve(root, clean), raw);
  }
  // The one boundary check every file operation of the vault goes through, right before it touches the disk:
  // the path must sit under the vault folder, and its real target (the deepest part that exists, resolved
  // through every junction and link, plus the rest of the path) must lie in the vault's real folder or in a
  // trusted link target. Returns the path unchanged, or throws without touching anything.
  function guard(p, shown = p) {
    p = path.resolve(p);
    if (!under(p, root)) throw new Error(`Path "${shown}" is outside the vault.`);
    let probe = p; const tail = [];
    while (!exists(probe) && !samePath(probe, root) && path.dirname(probe) !== probe) { tail.unshift(path.basename(probe)); probe = path.dirname(probe); }
    const real = realOr(probe) || (samePath(probe, root) ? root : null);
    if (!real || !allowed(path.join(real, ...tail))) throw new Error(`Path "${shown}" leads outside the vault through a folder link the vault does not trust.`);
    return p;
  }
  const notePath = rel => { if (!/\.md$/i.test(String(rel ?? ''))) throw new Error('Notes are Markdown files: the path must end in .md.'); return abs(rel); };
  const relOf = p => posix(path.relative(root, p));
  const projectOf = (rel, meta) => { const m = rel.match(/^projeler\/([^/]+)\//i); return m ? m[1] : String(meta.project || ''); };

  function infoFor(rel, text) {
    const { meta } = parseNote(text);
    const title = (text.match(/^#\s+(.+)$/m) || [])[1] || path.posix.basename(rel, '.md');
    return { path: rel, title: String(meta.name || title).trim(), project: projectOf(rel, meta), kind: String(meta.kind || meta.type || ''), meta, updated: String(meta.updated_at || meta.updated || meta.modified || meta.created || '') };
  }

  // Index upkeep. Signature: size, mtime and ctime at full precision; a file changed in the last two seconds
  // is stored as "fresh" and read again next time (its mtime may not have settled). With watch on, a sync
  // after the first full scan only reads the paths the file watcher reported, plus a full scan every 30 s.
  const stats = { walks: 0, reads: 0 };
  let watchers = [], dirty = new Set(), dirtyDirs = new Set(), dirtyAll = true, lastFull = 0;
  const rawSig = st => `${st.size}:${st.mtimeMs}:${st.ctimeMs}`;
  const sigNow = rel => { try { return rawSig(fs.statSync(path.join(root, rel))); } catch { return null; } };
  const still = (rel, raw) => raw === null ? (sigNow(rel) === null || !isReachable(rel)) : isReachable(rel) && sigNow(rel) === raw;
  function readEntry(rel) {
    if (!isReachable(rel)) return null;
    let st; try { st = fs.statSync(path.join(root, rel)); } catch { return null; }
    let text; try { text = fs.readFileSync(path.join(root, rel), 'utf8'); } catch { return null; }
    stats.reads++;
    const raw = rawSig(st), info = infoFor(rel, text);
    return { info, raw, sig: Date.now() - st.mtimeMs < FRESH_MS ? `fresh:${raw}` : raw, secs: sections(text, info.title) };
  }
  // A scan: what changed since the stored signatures. commit() writes it, skipping anything that changed again.
  function scan(only, dirs = []) {
    const old = store.sigs(), puts = [], drops = [];
    if (only) {
      // a folder event: walk just that folder and compare with what the index holds under it
      const roots = allowedRoots();
      for (const d of dirs) {
        const prefix = d.replace(/\/+$/, '') + '/', full = path.join(root, ...d.split('/'));
        const found = fs.existsSync(full) && isReachable(`${d}/x.md`) && !d.split('/').some(skipDir) ? walk(full, real => roots.some(r => under(real, r))).map(r => prefix + r) : [];
        for (const rel of found) only.add(rel);
        for (const p of old.keys()) if (p.startsWith(prefix) && !found.includes(p)) only.add(p);
      }
      for (const rel of only) {
        const known = old.has(rel), raw = sigNow(rel);
        // a path that is gone, skipped, or now leads outside the trusted folders leaves the index
        if (raw === null || skipFile(path.posix.basename(rel)) || rel.split('/').slice(0, -1).some(skipDir) || !isReachable(rel)) { if (known) drops.push(rel); continue; }
        if (old.get(rel) === raw) continue;
        const e = readEntry(rel); if (e) puts.push(e);
      }
      return { puts, drops };
    }
    stats.walks++;
    const now = new Set();
    const roots = allowedRoots();
    for (const rel of walk(root, real => roots.some(r => under(real, r)))) {
      now.add(rel);
      const raw = sigNow(rel); if (raw === null || old.get(rel) === raw) continue;
      const e = readEntry(rel); if (e) puts.push(e);
    }
    for (const p of old.keys()) if (!now.has(p)) drops.push(p);
    return { puts, drops };
  }
  const isReachable = rel => { try { abs(rel); return true; } catch { return false; } };
  const commit = s => store.apply(s.puts, s.drops, still);
  function startWatch() {
    if (!watch || watchers.length || !fs.existsSync(root)) return;
    const add = (dir, prefix) => {
      try {
        const w = fs.watch(dir, { recursive: true }, (_ev, name) => { if (!name) { dirtyAll = true; return; } const rel = posix(path.join(prefix, String(name))); if (/\.md$/i.test(rel)) dirty.add(rel); else if (!/(^|\/)\./.test(rel)) dirtyDirs.add(rel); });
        w.on('error', () => { dirtyAll = true; }); w.unref?.(); watchers.push(w);
      } catch { dirtyAll = true; }
    };
    add(root, '');
    for (const rel of Object.keys(readLinks(root))) { const t = realOr(path.join(root, ...rel.split('/'))); if (t && allowed(t)) add(t, rel); }
  }
  function sync() {
    if (!fs.existsSync(root)) return { changed: 0, missing: true };
    startWatch();
    if (watchers.length && !dirtyAll && Date.now() - lastFull < RECONCILE_MS) {
      const fresh = [...store.sigs()].filter(([, s]) => String(s).startsWith('fresh:')).map(([p]) => p);
      const only = new Set([...dirty, ...fresh]), dirs = [...dirtyDirs]; dirty = new Set(); dirtyDirs = new Set();
      return { changed: only.size || dirs.length ? commit(scan(only, dirs)) : 0 };
    }
    dirty = new Set(); dirtyDirs = new Set(); dirtyAll = false; lastFull = Date.now();
    return { changed: commit(scan()) };
  }
  const touched = file => dirty.add(relOf(file));
  // Notes left out of search and the prompt: private, rejected inferences, retired or superseded ones.
  function hiddenSet(list = store.notes()) {
    const out = new Set(), byId = new Map(), byName = new Map();
    for (const n of list) { if (n.meta.id) byId.set(String(n.meta.id), n.path); const b = path.posix.basename(n.path).toLowerCase(); byName.set(b, byName.has(b) ? null : n.path); }
    for (const n of list) {
      if (hiddenMeta(n.meta)) out.add(n.path);
      for (const s of [].concat(n.meta.supersedes || [])) { const v = String(s).replace(/^\[\[|\]\]$/g, ''); const target = byId.get(v) || (list.some(x => x.path === v) ? v : byName.get(path.posix.basename(v).toLowerCase())); if (target && target !== n.path) out.add(target); }
    }
    return out;
  }

  // Ranked sections with the heading and up to three matching lines (with line numbers). Visibility, project,
  // kind and filter(note) narrow the notes before ranking, so a large project never crowds out the one asked for.
  function search(query, { project, kind, limit = 8, filter } = {}) {
    sync();
    const ts = terms(query);
    if (!ts.length) return [];
    const list = store.notes(), info = new Map(list.map(n => [n.path, n])), hidden = hiddenSet(list);
    const ok = n => !hidden.has(n.path) && (!project || fold(n.project) === fold(project)) && (!kind || fold(n.kind) === fold(kind)) && (!filter || filter(n));
    const paths = list.filter(ok).map(n => n.path);
    const n = Math.max(1, Math.min(25, Number(limit) || 8));
    const rows = store.query(ts, Math.max(200, n * 20), paths.length === list.length ? undefined : paths).filter(r => info.has(r.path));
    for (const r of rows) if (terms(r.heading).some(t => ts.includes(t)) || terms(info.get(r.path).title).some(t => ts.includes(t))) r.score *= 1.5;
    rows.sort((a, b) => b.score - a.score);
    return rows.slice(0, n).map(r => {
      const note = info.get(r.path);
      const hits = r.lines.map(l => ({ l, k: terms(l.text).filter(t => ts.includes(t)).length })).filter(x => x.k).sort((a, b) => b.k - a.k).slice(0, 3).sort((a, b) => a.l.n - b.l.n);
      return { path: r.path, title: note.title, heading: r.heading, ...(note.project ? { project: note.project } : {}), ...(note.kind ? { kind: note.kind } : {}), lines: hits.map(x => `L${x.l.n}: ${x.l.text.slice(0, 300)}`) };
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
  // A secret check on the text that would land on disk; text the note already had does not count again.
  const secretsAdded = (next, before) => { if (!secretFilter) return; if (secretCount(next) > secretCount(before || '')) checkSecrets(next); };
  // New note; never overwrites. meta becomes JSON frontmatter.
  function createNow(rel, text) {
    const file = notePath(rel); // checked again under the lock: the target may have changed since
    if (fs.existsSync(file)) throw new Error(`"${relOf(file)}" already exists. Read it with memory_open and change it with memory_note_edit.`);
    createExclusive(file, text); touched(file);
    return { status: 'created', path: relOf(file), sha256: sha256(Buffer.from(text)) };
  }
  async function create(rel, { content, meta, body } = {}) {
    const text = content != null ? String(content) : `${meta && Object.keys(meta).length ? frontmatter(meta) : ''}${body || ''}`;
    notePath(rel); checkSecrets(text);
    return locked(() => createNow(rel, text));
  }
  // SHA-checked edit: expected_sha256 from memory_open; each edit's old text must occur exactly once.
  // content replaces the whole note (or creates it when expected_sha256 is null and it does not exist).
  function editNow({ path: rel, expected_sha256, edits, content } = {}) {
    const file = notePath(rel);
    let old = null; try { old = fs.readFileSync(file); } catch (e) { if (e.code !== 'ENOENT') throw e; }
    if (old === null) {
      if (expected_sha256) throw new Error(`Conflict: "${relOf(file)}" does not exist any more.`);
      if (content == null) throw new Error('The note does not exist: give content to create it.');
      checkSecrets(String(content));
      createExclusive(file, String(content)); touched(file);
      return { status: 'created', path: relOf(file), sha256: sha256(Buffer.from(String(content))) };
    }
    if (expected_sha256 !== sha256(old)) throw new Error(`Conflict: "${relOf(file)}" changed since you read it. Read it again with memory_open and retry.`);
    const before = old.toString('utf8');
    let text = before;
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
    if (text === before) return { status: 'unchanged', path: relOf(file), sha256: sha256(old) };
    secretsAdded(text, before);
    // read once more right before the write: another program (Obsidian, an editor) may have saved since the check
    let again = null; try { again = fs.readFileSync(file); } catch {}
    if (!again || !again.equals(old)) throw new Error(`Conflict: "${relOf(file)}" changed on disk while it was being saved. Read it again with memory_open and retry.`);
    backup(file, old); atomicWrite(file, text); touched(file);
    return { status: 'written', path: relOf(file), sha256: sha256(Buffer.from(text)) };
  }
  async function edit(args = {}) {
    notePath(args.path); checkSecrets(args.content, ...(args.edits || []).map(e => e && e.new));
    return locked(() => editNow(args));
  }
  // Several reads and writes as one step under the vault lock (compaction writes an archive and the live file).
  const transaction = fn => locked(() => fn({ read, edit: editNow, create: createNow }));
  // Moves a note into the vault archive instead of deleting it.
  function retire(rel) {
    const file = abs(rel), day = new Date().toISOString().slice(0, 10);
    let dest = guard(path.join(root, 'Arsiv', 'silinen', `${day}-${path.basename(file)}`));
    if (exists(dest)) dest = guard(dest.replace(/\.md$/i, `-${crypto.randomBytes(3).toString('hex')}.md`));
    fs.mkdirSync(path.dirname(dest), { recursive: true });
    guard(dest); fs.renameSync(file, dest);
    touched(file);
  }
  const projects = () => { try { return fs.readdirSync(path.join(root, 'projeler'), { withFileTypes: true }).filter(e => e.isDirectory() || e.isSymbolicLink()).map(e => e.name).sort(); } catch { return []; } };
  const projectDir = name => `projeler/${String(name).replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').trim()}`;

  const vault = { root, realRoot, guard, state, lockFile, companionDir, store: store.kind, stats, abs, notePath, relOf, sync, search, notes, read, create, edit, transaction, retire, projects, projectDir, checkSecrets, secretsAdded, mask: t => secretFilter ? maskSecrets(t) : t, locked, touched, hiddenMeta, scan, commit, close: () => { for (const w of watchers) try { w.close(); } catch {} watchers = []; store.close(); } };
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
// Entity notes are written under the vault lock, like every other vault write. A new entity gets a file name no
// other note in the folder has (case-insensitive, as on Windows), created without replacing anything; an entity
// note changed on disk since it was read (by hand, in Obsidian) is a conflict, not overwritten.
class VaultGraph extends KnowledgeGraphManager {
  constructor(vault, dirRel) { super(path.join(vault.state, `graph-${sha256(dirRel).slice(0, 10)}`)); this.vault = vault; this.dirRel = dirRel; this.loaded = new Map(); }
  get dir() { return this.vault.abs(`${this.dirRel}/hafiza`); }
  withLock(operation) {
    const run = () => this.vault.locked(operation);
    const result = this.queue.then(run, run);
    this.queue = result.then(() => undefined, () => undefined);
    return result;
  }
  async load() {
    const graph = { entities: [], relations: [] }; this.loaded = new Map();
    let files = []; try { files = fs.readdirSync(this.dir).filter(f => /\.md$/i.test(f) && !f.startsWith('.')).sort(); } catch {}
    for (const f of files) {
      let file; try { file = this.vault.abs(`${this.dirRel}/hafiza/${f}`); } catch { continue; } // a link out of the vault is not read
      const buf = fs.readFileSync(file), text = buf.toString('utf8');
      const { entity, extra, relations } = parseEntity(text, f.replace(/\.md$/i, ''));
      if (graph.entities.some(x => x.name === entity.name)) continue;
      graph.entities.push(entity); this.extra.set(entity, extra); graph.relations.push(...relations);
      this.loaded.set(entity.name, { file, sha: sha256(buf), state: JSON.stringify([entity, extra, relations]) });
    }
    return { graph, unreadable: [] };
  }
  async save(graph) {
    const byFrom = new Map(); for (const r of graph.relations) byFrom.set(r.from, [...(byFrom.get(r.from) || []), r]);
    const updates = [], fresh = [];
    for (const e of graph.entities) {
      const rels = byFrom.get(e.name) || [], m = this.meta(e), was = this.loaded.get(e.name);
      if (was && was.state === JSON.stringify([e, m, rels])) continue;
      const text = renderEntity(e, m, rels);
      if (was) { let before = ''; try { before = fs.readFileSync(this.vault.guard(was.file), 'utf8'); } catch {} this.vault.secretsAdded(text, before); updates.push([was, text]); }
      else { this.vault.checkSecrets(text); fresh.push([e.name, text]); }
    }
    for (const [was] of updates) { let now = null; try { now = sha256(fs.readFileSync(was.file)); } catch {} if (now !== was.sha) throw new Error(`Conflict: "${this.vault.relOf(was.file)}" changed on disk since it was read. Try again.`); }
    for (const [was, text] of updates) { atomicWrite(this.vault.guard(was.file), text); this.vault.touched(was.file); }
    let taken = new Set(); try { taken = new Set(fs.readdirSync(this.dir).map(f => f.toLowerCase())); } catch {}
    for (const [name, text] of fresh) {
      const base = fileName(name).replace(/\.md$/, '');
      for (let i = 1; ; i++) {
        const f = i === 1 ? `${base}.md` : `${base}-${i}.md`;
        if (taken.has(f.toLowerCase())) continue;
        try { createExclusive(this.vault.guard(path.join(this.dir, f)), text); } catch (e) { if (e.code === 'EEXIST') { taken.add(f.toLowerCase()); continue; } throw e; }
        taken.add(f.toLowerCase()); this.vault.touched(path.join(this.dir, f)); break;
      }
    }
    const keep = new Set(graph.entities.map(e => e.name));
    for (const [name, { file }] of this.loaded) if (!keep.has(name)) this.vault.retire(this.vault.relOf(file));
  }
}

module.exports = { open, openVault, readLinks, under, samePath, caseInsensitive, trustedRoots, LINKS_FILE, hiddenMeta, secretCount, maskSecrets, createExclusive, fold, stem, terms, parseNote, parseYaml, sections, findSecret, frontmatter, atomicWrite, walk, parseEntity, renderEntity, sha256, COMPANION_FILES, PROJECT_FILES };
