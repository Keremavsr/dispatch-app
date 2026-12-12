// Second brain panel (Brain > Second brain): what the vault holds, a map of its notes, what a session starts
// with, and the user's own keep / retire decisions. Every write goes through the vault's lock and SHA checks:
// a note changed on disk since the panel read it is a conflict, never overwritten. Nothing is deleted for good:
// "archive" moves a note to Arsiv/<its path> (restore moves it back), "trash" uses the system trash.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { parseNote, hiddenMeta, fold, sha256, under, samePath, caseInsensitive, trustedRoots, atomicWrite } = require('./vault.cjs');

const ARCHIVE = 'Arsiv';
const ARCHIVE_DIR = /^(arsiv|arşiv|eski)$/i;
const FOLDERS = ['Ana', 'projeler', 'knowledge', 'daily', 'gorevler', 'kisiler', 'gozlemler', ARCHIVE];
const MAX_FILES = 20000;
const META_KEYS = ['kind', 'summary', 'pinned', 'visibility', 'validity', 'review_at'];
const posix = p => p.split(path.sep).join('/');
const realOr = p => { try { return fs.realpathSync(p); } catch { return null; } };
const dateOf = v => (String(v || '').match(/\d{4}-\d{2}-\d{2}/) || [])[0] || '';
const isArchived = rel => rel.split('/').slice(0, -1).some(s => ARCHIVE_DIR.test(s));

// ── Frontmatter edits that keep the note's own format ─────────────────────
// JSON frontmatter is rewritten as JSON; flat YAML keeps every line it does not change; a note without
// frontmatter gets a small YAML block. A value of null removes the key.
const yamlValue = v => {
  if (typeof v === 'boolean' || typeof v === 'number') return String(v);
  if (Array.isArray(v)) return `[${v.map(x => yamlValue(x)).join(', ')}]`;
  const s = String(v);
  return /^[\w./ -]*$/.test(s) && s.trim() === s && s !== '' && !/^(true|false|null|~|-?\d+(\.\d+)?)$/i.test(s) && !/^[-?]/.test(s) ? s : JSON.stringify(s);
};
function setMeta(text, patch) {
  const t = String(text).replace(/^﻿/, '');
  const eol = t.includes('\r\n') ? '\r\n' : '\n';
  const m = t.match(/^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/);
  const keys = Object.keys(patch);
  if (!m) {
    const lines = keys.filter(k => patch[k] != null && patch[k] !== '').map(k => `${k}: ${yamlValue(patch[k])}`);
    return lines.length ? `---${eol}${lines.join(eol)}${eol}---${eol}${t}` : t;
  }
  const rest = t.slice(m[0].length);
  if (m[1].trim().startsWith('{')) {
    let meta = {}; try { meta = JSON.parse(m[1]); } catch { throw new Error('This note\'s frontmatter is not valid JSON; fix it in the editor first.'); }
    for (const k of keys) { if (patch[k] == null || patch[k] === '') delete meta[k]; else meta[k] = patch[k]; }
    return `---${eol}${JSON.stringify(meta, null, 2).replace(/\n/g, eol)}${eol}---${eol}${rest}`;
  }
  const lines = m[1].split(/\r?\n/);
  for (const k of keys) {
    const at = lines.findIndex(l => new RegExp(`^${k.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\s*:`).test(l));
    // a key holding a block list ("key:" then "- item" lines) is replaced together with its items
    let end = at + 1; if (at >= 0) while (end < lines.length && /^\s*-\s/.test(lines[end])) end++;
    const value = patch[k] == null || patch[k] === '' ? null : `${k}: ${yamlValue(patch[k])}`;
    if (at >= 0) lines.splice(at, end - at, ...(value ? [value] : []));
    else if (value) lines.push(value);
  }
  return `---${eol}${lines.join(eol)}${eol}---${eol}${rest}`;
}

// ── Links between notes ────────────────────────────────────────────────────
// [[wikilinks]] (also "- relation [[entity]]" lines), vault paths written in the text, and supersedes.
function linksIn(body) {
  const wiki = [...String(body).matchAll(/\[\[([^\]|#\n]+)(?:#[^\]|\n]*)?(?:\|[^\]\n]*)?\]\]/g)].map(m => m[1].trim());
  const L = '[\\w.\\-ğüşıöçĞÜŞİÖÇ]';
  const ticked = [...String(body).matchAll(/`([^`\n]*\/[^`\n]*\.md)`/gi)].map(m => m[1].trim());
  const linked = [...String(body).matchAll(/\]\(<?([^)>\n]*\/[^)>\n]*\.md)>?\)/gi)].map(m => { try { return decodeURIComponent(m[1].trim()); } catch { return m[1].trim(); } });
  const bare = [...String(body).replace(/`[^`\n]*`/g, ' ').matchAll(new RegExp(`(?:^|[\\s(\\["'])((?:${L}+\\/)+${L}+\\.md)\\b`, 'gim'))].map(m => m[1]);
  const paths = [...new Set([...ticked, ...linked, ...bare])];
  return { wiki, paths };
}
const scopesIn = body => [...new Set([...String(body).matchAll(/\[(?:kapsam|scope)\s*:\s*([^\]]+)\]/gi)].flatMap(m => m[1].split(',').map(s => s.trim()).filter(Boolean)))];

function create({ memory, trash, workspace = '', home = '', stateFile } = {}) {
  // memory(): the memory store of this workspace (memory.cjs create); its .vault is null when vault mode is off.
  const cache = new Map(); // rel -> { sig, entry }
  const vaultOf = () => { const m = memory(); if (!m.vault) throw new Error('Vault mode is off. Turn it on in Settings > Memory > Vault.'); return m; };
  const dismissedFile = () => stateFile || path.join(vaultOf().vault.state, 'second-brain.json');
  const readState = () => { try { return JSON.parse(fs.readFileSync(dismissedFile(), 'utf8')); } catch { return {}; } };
  const writeState = s => { fs.mkdirSync(path.dirname(dismissedFile()), { recursive: true }); fs.writeFileSync(dismissedFile(), JSON.stringify(s, null, 2)); };

  // Every Markdown note, archived ones too (the vault's own walk leaves Arsiv/ out). Real folders are checked
  // against the vault and its trusted links with the file system's own case rule (vault.cjs under).
  function walkAll(root) {
    const roots = trustedRoots(root).map(r => [r, caseInsensitive(r)]), out = [], seen = new Set();
    const ok = real => roots.some(([r, ci]) => under(real, r, ci));
    const key = real => (caseInsensitive(root) ? real.toLowerCase() : real);
    const visit = (dir, rel, depth) => {
      const real = realOr(dir); if (!real || !ok(real) || seen.has(key(real)) || depth > 12 || out.length >= MAX_FILES) return;
      seen.add(key(real));
      let entries = []; try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
      for (const e of entries) {
        if (e.name.startsWith('.') || e.name === 'node_modules') continue;
        const abs = path.join(dir, e.name), r = rel ? `${rel}/${e.name}` : e.name;
        let isDir = e.isDirectory(), isFile = e.isFile();
        if (e.isSymbolicLink()) { const rp = realOr(abs); if (!rp || !ok(rp)) continue; try { const st = fs.statSync(abs); isDir = st.isDirectory(); isFile = st.isFile(); } catch { continue; } }
        if (isDir) visit(abs, r, depth + 1);
        else if (isFile && /\.md$/i.test(e.name) && !/\.bak/i.test(e.name)) out.push(r);
      }
    };
    visit(root, '', 0);
    return out;
  }
  function entryFor(vault, rel) {
    const file = path.join(vault.root, ...rel.split('/'));
    let st; try { st = fs.statSync(file); } catch { return null; }
    const sig = `${st.size}:${st.mtimeMs}:${st.ctimeMs}`, hit = cache.get(rel);
    if (hit && hit.sig === sig) return hit.entry;
    let buf; try { buf = fs.readFileSync(file); } catch { return null; }
    const text = buf.toString('utf8');
    const { meta, body } = parseNote(text);
    const title = String(meta.name || meta.title || (body.match(/^#\s+(.+)$/m) || [])[1] || path.posix.basename(rel, '.md')).trim();
    const firstLine = (body.split(/\r?\n/).find(l => l.trim() && !/^#/.test(l) && !/^[-*]\s*$/.test(l)) || '').replace(/^[-*>]\s+/, '').trim();
    const segs = rel.split('/'), archived = isArchived(rel);
    const project = (rel.match(/^(?:Arsiv\/)?projeler\/([^/]+)\//i) || [])[1] || String(meta.project || '');
    const entry = {
      path: rel, sha256: sha256(buf), title, kind: String(meta.kind || meta.type || ''), summary: String(meta.summary || '').trim() || firstLine.slice(0, 200), project,
      folder: segs.length > 1 ? segs[0] : '', pinned: meta.pinned === true || meta.pinned === 'true', visibility: String(meta.visibility || ''), validity: String(meta.validity || ''),
      review_at: dateOf(meta.review_at), updated: dateOf(meta.updated_at || meta.updated || meta.modified || meta.created || meta.date) || new Date(st.mtimeMs).toISOString().slice(0, 10),
      mtime: st.mtimeMs, size: st.size, archived, hidden: hiddenMeta(meta), id: meta.id != null ? String(meta.id) : '', name: meta.name ? String(meta.name) : '',
      supersedes: [].concat(meta.supersedes || []).map(String), scopes: scopesIn(body), ...linksIn(body),
    };
    cache.set(rel, { sig, entry });
    return entry;
  }
  // Edges: links resolved to notes by path, path without .md, file name, id or entity name.
  function edgesFor(list) {
    const byPath = new Map(), byBase = new Map(), byKey = new Map();
    const add = (map, k, p) => { const key = fold(k); if (!key) return; if (!map.has(key)) map.set(key, p); else if (map.get(key) !== p) map.set(key, null); };
    for (const n of list) { byPath.set(n.path.toLowerCase(), n.path); add(byBase, path.posix.basename(n.path, '.md'), n.path); if (n.id) add(byKey, n.id, n.path); if (n.name) add(byKey, n.name, n.path); add(byKey, n.title, n.path); }
    const resolve = (raw, from) => {
      const t = String(raw).replace(/^\[\[|\]\]$/g, '').replace(/\\/g, '/').replace(/^\.?\//, '');
      const direct = byPath.get(t.toLowerCase()) || byPath.get(`${t}.md`.toLowerCase());
      if (direct) return direct;
      if (t.includes('/')) { const rel = path.posix.join(path.posix.dirname(from), t); const hit = byPath.get(rel.toLowerCase()) || byPath.get(`${rel}.md`.toLowerCase()); if (hit) return hit; const tail = [...byPath.values()].filter(p => p.toLowerCase().endsWith('/' + t.toLowerCase()) || p.toLowerCase().endsWith('/' + t.toLowerCase() + '.md')); if (tail.length === 1) return tail[0]; }
      return byBase.get(fold(path.posix.basename(t, '.md'))) || byKey.get(fold(t)) || null;
    };
    const out = [], seen = new Set();
    const push = (from, to, type) => { if (!to || to === from) return; const k = `${from}>${to}>${type}`; if (seen.has(k)) return; seen.add(k); out.push({ from, to, type }); };
    for (const n of list) {
      for (const w of n.wiki) push(n.path, resolve(w, n.path), 'link');
      for (const p of n.paths) push(n.path, resolve(p, n.path), 'mention');
      for (const s of n.supersedes) push(n.path, resolve(s, n.path), 'supersedes');
    }
    return out;
  }

  // The whole panel's data: every note (archived and private ones too, flagged), the folder tree and the links.
  function list() {
    let m; try { m = memory(); } catch (e) { return { enabled: false, error: String(e.message || e) }; }
    if (!m.vault) return { enabled: false, vaultPath: String(m.settings().vaultPath || '') };
    const vault = m.vault;
    if (!fs.existsSync(vault.root)) return { enabled: true, missing: true, root: vault.root, notes: [], edges: [], projects: [], tree: [] };
    const rels = walkAll(vault.root), live = new Set(rels);
    for (const k of cache.keys()) if (!live.has(k)) cache.delete(k);
    const notes = rels.map(r => entryFor(vault, r)).filter(Boolean);
    const edges = edgesFor(notes);
    const strip = ({ wiki, paths, supersedes, id, name, ...n }) => n;
    const tree = new Map();
    for (const n of notes) { const segs = n.path.split('/'); for (let i = 1; i < segs.length; i++) { const k = segs.slice(0, i).join('/'); tree.set(k, (tree.get(k) || 0) + 1); } }
    const state = readState();
    return {
      enabled: true, root: vault.root, companionDir: vault.companionDir, store: vault.store, project: m.vaultProject(), projects: vault.projects(), folders: FOLDERS,
      notes: notes.map(strip), edges, tree: [...tree].map(([dir, count]) => ({ dir, count })).sort((a, b) => a.dir.localeCompare(b.dir)), dismissed: state.dismissed || [],
    };
  }
  function search(query) {
    const m = vaultOf();
    return m.vault.search(String(query || ''), { limit: 25 }).map(r => ({ path: r.path, heading: r.heading, lines: r.lines }));
  }
  function read(rel) {
    const m = vaultOf(), r = m.vault.read(rel);
    if (!r.exists) throw new Error(`"${rel}" is not in the vault any more.`);
    const { meta, body } = parseNote(r.content);
    return { path: r.path, sha256: r.sha256, content: r.content, meta, body, scopes: scopesIn(body), archived: isArchived(r.path), hidden: hiddenMeta(meta) };
  }
  // Saves a note against the sha256 it was read with: a frontmatter patch (only the form's keys), new body text, or both.
  async function save({ path: rel, sha256: expected, patch, body } = {}) {
    const m = vaultOf(); // the user's own edits do not depend on "Boss can write"
    if (!expected) throw new Error('Read the note before saving it.');
    const clean = {}; for (const [k, v] of Object.entries(patch || {})) { if (!META_KEYS.includes(k)) throw new Error(`"${k}" cannot be set here.`); clean[k] = v; }
    return m.vault.transaction(({ read: rd, edit }) => {
      const cur = rd(rel);
      if (!cur.exists) throw new Error(`Conflict: "${rel}" is not in the vault any more.`);
      if (cur.sha256 !== expected) throw new Error(`Conflict: "${rel}" changed on disk since you opened it. Reload it; your text was not saved.`);
      let next = cur.content;
      if (body != null) { const { body: old } = parseNote(next); next = next.slice(0, next.length - old.length) + String(body).replace(/\r?\n/g, next.includes('\r\n') ? '\r\n' : '\n'); }
      if (Object.keys(clean).length) next = setMeta(next, clean);
      return edit({ path: rel, expected_sha256: expected, content: next });
    });
  }

  // Moves a note inside the vault and never replaces anything, even against another program writing at the
  // same time: the new name is made as a hard link (or an exclusive copy where links are not possible), which
  // fails if the name exists; then the source is checked once more against the sha256 it was read with, and
  // only then is the old name removed. If the source changed in between, the new name is taken back.
  function moveNow(vault, from, to, expected) {
    const src = vault.abs(from), dest = vault.guard(vault.abs(to));
    const taken = () => new Error(`"${to}" already exists in the vault; nothing was moved.`);
    if (fs.existsSync(dest)) throw taken();
    fs.mkdirSync(path.dirname(dest), { recursive: true });
    vault.guard(dest);
    let copied = false;
    try { fs.linkSync(src, dest); }
    catch (e) {
      if (e.code === 'EEXIST') throw taken();
      if (!['EXDEV', 'EPERM', 'ENOTSUP', 'EOPNOTSUPP', 'ENOSYS', 'EMLINK'].includes(e.code)) throw e;
      try { fs.copyFileSync(src, dest, fs.constants.COPYFILE_EXCL); copied = true; } catch (c) { if (c.code === 'EEXIST') throw taken(); throw c; }
    }
    if (expected) {
      let now = null, there = null; try { now = sha256(fs.readFileSync(src)); there = copied ? sha256(fs.readFileSync(dest)) : now; } catch {}
      if (now !== expected || there !== expected) { try { fs.unlinkSync(dest); } catch {} throw new Error(`Conflict: "${from}" changed on disk while it was being moved; nothing was moved.`); }
    }
    fs.unlinkSync(src);
    vault.touched(src); vault.touched(dest);
    return to;
  }

  // Archive record: Arsiv/.dispatch-arsiv.json maps each archived note to the path it came from, so a restore
  // goes back there even when the archive name had to differ (a note of the same name was archived before).
  const RECORD = `${ARCHIVE}/.dispatch-arsiv.json`;
  const readRecord = vault => { try { const v = JSON.parse(fs.readFileSync(vault.abs(RECORD), 'utf8')); return v && typeof v.entries === 'object' && v.entries ? v : { version: 1, entries: {} }; } catch { return { version: 1, entries: {} }; } };
  const writeRecord = (vault, rec) => { const f = vault.guard(vault.abs(RECORD)); fs.mkdirSync(path.dirname(f), { recursive: true }); atomicWrite(f, JSON.stringify(rec, null, 2) + '\n'); };
  const archiveTarget = (vault, rel) => {
    let to = `${ARCHIVE}/${rel}`;
    if (fs.existsSync(vault.abs(to))) to = to.replace(/\.md$/i, `-${crypto.randomBytes(3).toString('hex')}.md`);
    return to;
  };
  // Where an archived note goes back to: the path the archive record kept; without one, its path without the
  // archive folder (Arsiv/silinen/<day>-x.md from older retirements goes to geri-alinan/x.md).
  const restoreTarget = (vault, rel) => {
    const kept = readRecord(vault).entries[rel];
    if (kept && !isArchived(kept)) return kept;
    const segs = rel.split('/'), i = segs.findIndex((s, k) => k < segs.length - 1 && ARCHIVE_DIR.test(s));
    if (i < 0) throw new Error(`"${rel}" is not in an archive folder.`);
    const rest = segs.slice(i + 1);
    if (rest.length === 2 && /^silinen$/i.test(rest[0])) return `geri-alinan/${rest[1].replace(/^\d{4}-\d{2}-\d{2}-/, '')}`;
    return [...segs.slice(0, i), ...rest].join('/');
  };
  function archiveNow(vault, rel, expected) {
    const to = moveNow(vault, rel, archiveTarget(vault, rel), expected);
    // Without the record a restore could not find its way back, so a failed record write undoes the move.
    try { const rec = readRecord(vault); rec.entries[to] = rel; writeRecord(vault, rec); }
    catch (e) {
      try { moveNow(vault, to, rel, expected); } catch (back) { throw new Error(`The archive record could not be written (${e.message}), and the note could not be moved back from "${to}" (${back.message}).`); }
      throw new Error(`The archive record could not be written, so "${rel}" stays where it was: ${e.message}`);
    }
    return to;
  }
  function restoreNow(vault, rel, expected) {
    const to = moveNow(vault, rel, restoreTarget(vault, rel), expected);
    // The note is back; a record entry left behind only names a free archive path and is replaced when it is reused.
    try { const rec = readRecord(vault); if (rel in rec.entries) { delete rec.entries[rel]; writeRecord(vault, rec); } } catch {}
    return to;
  }
  // One action on one note, checked against the sha256 the panel showed when it has one.
  function actNow(vault, tx, action, rel, expected) {
    const cur = tx.read(rel);
    if (!cur.exists) throw new Error(`"${rel}" is not in the vault any more.`);
    if (expected && cur.sha256 !== expected) throw new Error(`Conflict: "${rel}" changed on disk since the panel read it. Reload and try again.`);
    const patchOf = { pin: { pinned: true }, unpin: { pinned: null }, private: { visibility: 'private' }, internal: { visibility: 'internal' }, lesson: { kind: 'lesson' } }[action];
    if (patchOf) {
      if (action === 'lesson' && isArchived(rel)) throw new Error(`"${rel}" is archived; restore it before sharing it as a lesson.`);
      const r = tx.edit({ path: rel, expected_sha256: cur.sha256, content: setMeta(cur.content, patchOf) });
      return { path: rel, status: r.status };
    }
    if (action === 'archive') { if (isArchived(rel)) return { path: rel, status: 'unchanged' }; return { path: archiveNow(vault, rel, cur.sha256), from: rel, status: 'archived' }; }
    if (action === 'restore') return { path: restoreNow(vault, rel, cur.sha256), from: rel, status: 'restored' };
    throw new Error(`Unknown action "${action}".`);
  }
  // Several notes, one lock: each note succeeds or fails on its own, and the result says which.
  async function bulk({ action, paths = [], sha = {} } = {}) {
    const m = vaultOf();
    const list = [...new Set([].concat(paths).map(String))];
    if (!list.length) return { done: [], failed: [] };
    return m.vault.transaction(tx => {
      const done = [], failed = [];
      for (const rel of list) { try { done.push(actNow(m.vault, tx, action, rel, sha && sha[rel])); } catch (e) { failed.push({ path: rel, error: String(e.message || e) }); } }
      return { done, failed };
    });
  }
  // The system trash, after the user confirmed it in the panel; never a permanent delete. Each note goes only if
  // it is still the version the panel showed (sha256 from the list or the open note), checked under the vault lock.
  async function trashNotes({ paths = [], sha = {} } = {}) {
    const m = vaultOf(), list = [...new Set([].concat(paths).map(String))];
    return m.vault.locked(async () => {
      const done = [], failed = [];
      for (const rel of list) {
        try {
          const file = m.vault.guard(m.vault.notePath(rel));
          if (!fs.existsSync(file)) throw new Error('It is not in the vault any more.');
          const want = sha && sha[rel];
          if (!want) throw new Error('Open or list the note first: nothing goes to the trash without the version you saw.');
          if (sha256(fs.readFileSync(file)) !== want) throw new Error(`Conflict: "${rel}" changed on disk since the panel read it; it was not moved to the trash.`);
          await trash(file); m.vault.touched(file); done.push(rel);
        } catch (e) { failed.push({ path: rel, error: String(e.message || e) }); }
      }
      return { done, failed };
    });
  }
  // Merge: the second note goes to the archive first, then its text is added to the first note under its own
  // heading. If adding fails, the second note comes back; if it was merged before (a retry), it is not added twice.
  async function merge({ keep, drop, keepSha, dropSha } = {}) {
    const m = vaultOf(), vault = m.vault;
    if (!keep || !drop) throw new Error('Choose two different notes to merge.');
    return vault.transaction(tx => {
      const ka = realOr(vault.notePath(keep)), kb = realOr(vault.notePath(drop));
      if (!ka || !kb) throw new Error('One of the notes is not in the vault any more.');
      let same = samePath(ka, kb, caseInsensitive(path.dirname(ka)));
      try { const x = fs.statSync(ka, { bigint: true }), y = fs.statSync(kb, { bigint: true }); if (x.ino && x.ino === y.ino && x.dev === y.dev) same = true; } catch {}
      if (same) throw new Error('These are the same note; choose two different notes to merge.');
      const a = tx.read(keep), b = tx.read(drop);
      if (!a.exists || !b.exists) throw new Error('One of the notes is not in the vault any more.');
      if ((keepSha && a.sha256 !== keepSha) || (dropSha && b.sha256 !== dropSha)) throw new Error('Conflict: a note changed on disk since the panel read it. Reload and try again.');
      const { meta, body } = parseNote(b.content);
      const title = String(meta.name || meta.title || (body.match(/^#\s+(.+)$/m) || [])[1] || path.posix.basename(drop, '.md')).trim();
      // The merge's identity is the dropped note's content (its sha256), not its path: a retry of the same merge
      // finds its marker and adds nothing, a different note later written at the same path is merged as new.
      const eol = a.content.includes('\r\n') ? '\r\n' : '\n', mark = `(merged from ${b.path})`, id = `<!-- dispatch-merge ${b.sha256.slice(0, 16)} -->`;
      const text = body.replace(/^\s*#\s+.+\r?\n/, '').trim();
      const next = a.content.includes(id) ? null : `${a.content.replace(/\s*$/, '')}${eol}${eol}## ${title} ${mark}${eol}${id}${eol}${eol}${text.replace(/\r?\n/g, eol)}${eol}`;
      const archived = archiveNow(vault, b.path, b.sha256); // fails before anything changed
      if (next != null) {
        try { tx.edit({ path: a.path, expected_sha256: a.sha256, content: next }); }
        catch (e) { try { moveNow(vault, archived, b.path, b.sha256); const rec = readRecord(vault); delete rec.entries[archived]; writeRecord(vault, rec); } catch {} throw e; }
      }
      return { status: 'merged', keep: a.path, archived };
    });
  }

  // What a session of a project starts with: the exact vault part of the boss prompt, and for every file that
  // could be in it, whether it is in full, clipped, left out, already loaded by CLAUDE.md, private or missing.
  function context({ project } = {}) {
    const m = vaultOf(), vault = m.vault, s = m.settings(), VC = require('./vault-context.cjs');
    const proj = String(project || '').trim();
    const claudeFiles = [path.join(home, '.claude', 'CLAUDE.md')];
    const ws = typeof workspace === 'function' ? workspace() : workspace;
    if (ws && fold(proj) === fold(m.vaultProject())) claudeFiles.push(path.join(ws, 'CLAUDE.md'), path.join(ws, 'CLAUDE.local.md'));
    const alreadyLoaded = home ? VC.claudeImports(claudeFiles, home) : new Set();
    const o = VC.build(vault, { project: proj || undefined, budgetTokens: s.vaultBudgetTokens, sharedBudgetTokens: s.sharedBudgetTokens, alreadyLoaded });
    const ana = vault.companionDir, dir = proj ? vault.projectDir(proj) : null;
    const candidates = [['Core.md', 'core'], ['Kurallar.md', 'rules'], ['Last-Session.md', 'newest card'], ['Threads.md', 'active threads'], ['Journal.md', 'newest entry']].map(([f, part]) => [`${ana}/${f}`, part])
      .concat(dir ? [['Core.md', 'core'], ['Kurallar.md', 'rules'], ['Last-Session.md', 'newest card'], ['Threads.md', 'active threads']].map(([f, part]) => [`${dir}/${f}`, part]) : []);
    // each file's part of the text: from its "### <path>" line to the next file's line (notes hold headings of their own)
    const chunks = new Map(), lessonsAt = o.text.indexOf('\n## Lessons from other projects\n');
    const starts = candidates.map(([rel]) => [rel, o.text.indexOf(`\n### ${rel}\n`)]).filter(([, i]) => i >= 0).sort((x, y) => x[1] - y[1]);
    starts.forEach(([rel, i], k) => { const from = i + `\n### ${rel}\n`.length, to = k + 1 < starts.length ? starts[k + 1][1] : (lessonsAt > i ? lessonsAt : o.text.length); chunks.set(rel, o.text.slice(from, to).trim()); });
    const files = candidates.map(([rel, part]) => {
      let raw = null; try { raw = fs.readFileSync(vault.abs(rel), 'utf8'); } catch {}
      if (raw == null) return { path: rel, part, status: 'missing', chars: 0 };
      const size = parseNote(raw).body.length;
      if (hiddenMeta(parseNote(raw).meta)) return { path: rel, part, status: 'private', chars: 0, size };
      if (o.loaded.includes(rel)) return { path: rel, part, status: 'claude', chars: 0, size };
      const text = chunks.get(rel);
      if (text == null) return { path: rel, part, status: 'empty', chars: 0, size };
      if (/^\[left out for the budget/.test(text)) return { path: rel, part, status: 'left-out', chars: 0, size };
      const clipped = (text.match(/\[clipped: (\d+) characters left out/) || [])[1];
      return { path: rel, part, status: clipped ? 'clipped' : 'full', chars: text.length, size, cut: clipped ? Number(clipped) : 0 };
    });
    const lessonPart = (o.text.split('\n## Lessons from other projects\n')[1] || '');
    const shownTitles = new Set([...lessonPart.matchAll(/^- (.+?) \[/gm)].map(x => x[1]));
    const lessons = vault.notes().filter(n => /^(lesson|pattern|ders|kalip|kalıp)$/i.test(n.kind) || /^knowledge\/(dersler|kaliplar)\//i.test(n.path))
      .map(n => ({ path: n.path, title: n.title, project: n.project || '', pinned: !!n.meta.pinned, shown: shownTitles.has(n.title), own: !!proj && fold(n.project) === fold(proj) }));
    return { project: proj, text: o.text, tokens: o.tokens, budgetTokens: s.vaultBudgetTokens, sharedBudgetTokens: s.sharedBudgetTokens, files, lessons, shared: o.shared, autoInject: s.autoInject !== false };
  }

  // Audit: near-duplicate notes, notes past their review date, stale tasks and threads, files over their limits.
  // Pairs and items the user chose to keep stay hidden from later audits.
  function audit() {
    const m = vaultOf(), VT = require('./vault-tools.cjs');
    const dismissed = new Set(readState().dismissed || []);
    const a = VT.audit(m.vault, { limit: 60 }), t = VT.triage(m.vault, {});
    const key = (...parts) => parts.join('|');
    return {
      duplicates: a.nearDuplicates.map(p => ({ ...p, key: key('dup', ...[p.a, p.b].sort()) })).filter(p => !dismissed.has(p.key)),
      review: t.review.map(r => ({ ...r, key: key('review', r.path, r.review_at) })).filter(r => !dismissed.has(r.key)),
      staleTasks: t.staleTasks.map(r => ({ ...r, key: key('task', r.path, r.last || '') })).filter(r => !dismissed.has(r.key)),
      staleThreads: t.staleThreads.map(r => ({ ...r, key: key('thread', r.path, r.topic) })).filter(r => !dismissed.has(r.key)),
      oversize: t.oversize, staleDays: t.staleDays, threshold: a.threshold,
    };
  }
  function dismiss({ key, undo } = {}) {
    vaultOf(); const s = readState(), set = new Set(s.dismissed || []);
    if (undo) set.delete(String(key)); else set.add(String(key));
    writeState({ ...s, dismissed: [...set].slice(-2000) });
    return { dismissed: set.size };
  }
  function absPath(rel) { const m = vaultOf(); return m.vault.guard(m.vault.abs(rel)); }

  return { list, search, read, save, bulk, trash: trashNotes, merge, context, audit, dismiss, absPath, cache };
}

// IPC for the panel. deps: memory() (this tab's memory store), shell, notify(channel), workspace() and home.
function register(ipc, deps) {
  const ui = create({ memory: deps.memory, trash: file => deps.shell.trashItem(file), workspace: deps.workspace, home: deps.home });
  const changed = r => { deps.notify?.('memory-changed', null); return r; };
  ipc.handle('vault-ui:list', () => ui.list());
  ipc.handle('vault-ui:search', (_e, q) => ui.search(q));
  ipc.handle('vault-ui:read', (_e, rel) => ui.read(String(rel)));
  ipc.handle('vault-ui:save', async (_e, args) => changed(await ui.save(args || {})));
  ipc.handle('vault-ui:bulk', async (_e, args) => changed(await ui.bulk(args || {})));
  ipc.handle('vault-ui:trash', async (_e, args) => changed(await ui.trash(args || {})));
  ipc.handle('vault-ui:merge', async (_e, args) => changed(await ui.merge(args || {})));
  ipc.handle('vault-ui:context', (_e, args) => ui.context(args || {}));
  ipc.handle('vault-ui:audit', () => ui.audit());
  ipc.handle('vault-ui:dismiss', (_e, args) => ui.dismiss(args || {}));
  ipc.handle('vault-ui:reveal', (_e, rel) => { deps.shell.showItemInFolder(ui.absPath(String(rel))); return true; });
  return ui;
}

module.exports = { create, register, setMeta, linksIn, scopesIn, FOLDERS };
