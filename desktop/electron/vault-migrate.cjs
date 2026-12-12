#!/usr/bin/env node
// One-time, reversible move of existing memory into the vault (docs/VAULT-TASARIM.md, section 7).
// Adapted from avenoxai/avenoxbeyin (MIT), migration: plan first, back up outside the vault, keep the
// old paths working, roll back from a record; no code taken.
//
// Journal. Every change apply makes is one step in a journal (journal.json in the backup folder): the step,
// with the state before and the state it will leave, is written to disk (atomically, flushed) first, and only
// then carried out. There are five kinds: write a file, make a folder, make a folder link, move a folder, and
// set Claude Code's two approval fields of some projects in ~/.claude.json (their old values recorded).
// Rollback plays the journal backwards and decides each step from what is on disk now, not from how far apply
// got, so a run cut off at any point (even inside a step) rolls back the same way:
//   file:   now as the step left it -> put back what was there before (from the checked backup)
//           now as it was before    -> nothing happened, nothing to do
//           anything else           -> someone changed it since: copied to <vault>/Arsiv/geri-alma-<date>-<id>/
//                                      first (never overwritten), then put back
//   folder: removed when empty; link: removed when it is still the link the step made
//   move:   the folder goes back with every later edit; a cut-off copy to another disk is resolved from
//           whichever side is whole; a file that changed on the losing side is archived; a recorded file that
//           is missing comes back from the backup, checked by hash; a backup that does not match is a problem
//           reported by name, never a silent success
// Each undone step is marked in the journal, so rollback can run again and continues where it stopped.
// The journal carries format and version; any other version is refused with a clear error.
//
// Steps per workspace: a beyin/ folder moves to projeler/<name>/ with a junction left in its place; when git
// tracks that beyin/, the files stay in the repo and projeler/<name> becomes a junction to it, trusted in the
// vault's .dispatch-vault.json. .dispatch/memory/project.jsonl entities become notes in projeler/<name>/hafiza/
// (all of them; memory_audit lists repeats; one whose note would hold a secret stays only in the old file).
// ~/.claude/beyin moves to Ana/ with a junction; ~/.dispatch/memory/global.jsonl entities go to Ana/hafiza/.
// A workspace whose target is occupied stays unmapped unless --bind-existing. Old JSONL files stay.
// Every workspace whose beyin/ now resolves into the vault gets Claude Code's approval for CLAUDE.md imports from
// outside the project (~/.claude.json, projects[<path>]); a missing or broken ~/.claude.json is left alone, with a warning.
// CLI: node vault-migrate.cjs --vault <dir> [--workspace <dir>]... [--bind-existing] [--apply [--backup <dir>] | --rollback <journal.json>] [--json]
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { spawnSync } = require('node:child_process');
const { renderEntity, sha256, findSecret, maskSecrets, LINKS_FILE } = require('./vault.cjs');
const VI = require('./vault-instructions.cjs');
const CI = require('./claude-imports.cjs');

const FORMAT = 'dispatch-vault-journal', VERSION = 3;
const readJson = f => { try { return JSON.parse(fs.readFileSync(f, 'utf8')); } catch { return null; } };
const isLink = p => { try { return fs.lstatSync(p).isSymbolicLink(); } catch { return false; } };
const exists = p => { try { fs.lstatSync(p); return true; } catch { return false; } };
const isDir = p => { try { return fs.statSync(p).isDirectory(); } catch { return false; } };
const realOr = p => { try { return fs.realpathSync(p); } catch { return null; } };
const emptyOrMissing = p => !exists(p) || (isDir(p) && !isLink(p) && fs.readdirSync(p).length === 0);
const listFiles = dir => { const out = []; const walk = (d, rel) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const r = rel ? `${rel}/${e.name}` : e.name; if (e.isDirectory()) walk(path.join(d, e.name), r); else if (e.isFile()) out.push(r); } }; try { walk(dir, ''); } catch {} return out; };
const fileSha = f => { try { return fs.statSync(f).isFile() ? sha256(fs.readFileSync(f)) : null; } catch { return null; } };
const at = (dir, rel) => path.join(dir, ...rel.split('/'));
const hashes = dir => Object.fromEntries(listFiles(dir).map(f => [f, fileSha(at(dir, f))]));
const sameHashes = (a, b) => { const ka = Object.keys(a).sort(), kb = Object.keys(b).sort(); return ka.length === kb.length && ka.every((k, i) => k === kb[i] && a[k] === b[k]); };
const safeName = s => String(s).replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '').trim() || 'proje';
const entityFile = name => String(name).replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '').slice(0, 120) || 'entity';
// A note already written with the same text (an earlier run of the migration): left as it is, never copied as name-2.md.
const alreadyThere = (dir, note) => { try { return fs.readFileSync(path.join(dir, `${entityFile(note.name)}.md`), 'utf8') === note.text; } catch { return false; } };
const lower = p => path.resolve(p).toLowerCase();
const inside = (a, b) => (lower(a) + path.sep).startsWith(lower(b) + path.sep);
const slash = p => String(p).split(path.sep).join('/');

function gitTracks(ws, rel) {
  const r = spawnSync('git', ['-C', ws, 'ls-files', '--', rel], { encoding: 'utf8', windowsHide: true });
  if (r.error) return exists(path.join(ws, '.git')); // no git: a repo is assumed to track it, so nothing moves
  return r.status === 0 && r.stdout.trim().length > 0;
}
// Claude Code loads a CLAUDE.md @import that resolves outside the project (beyin/ as a junction into the vault)
// only when ~/.claude.json approves it for that project; otherwise it skips the import without a word. The keys
// are project paths with forward slashes, the drive letter in either case.
const CLAUDE_FIELDS = ['hasClaudeMdExternalIncludesApproved', 'hasClaudeMdExternalIncludesWarningShown'];
const claudeKeys = ws => { const s = slash(path.resolve(ws)); return /^[a-zA-Z]:/.test(s) ? [s[0].toUpperCase() + s.slice(1), s[0].toLowerCase() + s.slice(1)] : [s]; };
const isObj = v => !!v && typeof v === 'object' && !Array.isArray(v);
function readClaude(file) {
  let text; try { text = fs.readFileSync(file, 'utf8'); } catch { return { ok: false, why: 'it does not exist' }; }
  let data; try { data = JSON.parse(text); } catch { return { ok: false, why: 'it is not valid JSON' }; }
  if (!isObj(data)) return { ok: false, why: 'it is not a JSON object' };
  return { ok: true, data, indent: /^\{\r?\n([ \t]+)"/.exec(text)?.[1] ?? (text.trim() === '{}' ? 2 : ''), eol: text.includes('\r\n') ? '\r\n' : '\n', end: /\r?\n$/.test(text) };
}
// written the way it was found (indent, line ends, final newline), through a temporary file and a rename
function writeClaude(file, cur, tmp) {
  let text = JSON.stringify(cur.data, null, cur.indent); if (cur.eol === '\r\n') text = text.replace(/\n/g, '\r\n'); if (cur.end) text += cur.eol;
  const fd = fs.openSync(tmp, 'w'); try { fs.writeSync(fd, text); fs.fsyncSync(fd); } finally { fs.closeSync(fd); }
  fs.renameSync(tmp, file);
}
// Per project key that needs a change: whether the entry existed and the two fields as they were (absent ones left out).
function approvalChanges(data, workspaces) {
  const projects = isObj(data.projects) ? data.projects : {}, out = [], seen = new Set();
  for (const ws of workspaces) {
    const keys = claudeKeys(ws), found = keys.filter(k => isObj(projects[k]));
    if (!found.length && projects[keys[0]] !== undefined) continue; // an entry that is not an object: not ours to replace
    for (const key of found.length ? found : [keys[0]]) {
      if (seen.has(key)) continue; seen.add(key);
      const e = projects[key];
      if (e && CLAUDE_FIELDS.every(f => e[f] === true)) continue;
      out.push({ key, existed: !!e, before: Object.fromEntries(CLAUDE_FIELDS.filter(f => e && f in e).map(f => [f, e[f]])) });
    }
  }
  return out;
}

// Entities of a JSONL memory file, each with the note it becomes (relations included).
function notesOf(file) {
  let data = ''; try { data = fs.readFileSync(file, 'utf8'); } catch { return []; }
  const rows = data.split('\n').map(l => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean);
  const rels = rows.filter(r => r.type === 'relation' && r.from && r.to), byFrom = new Map();
  for (const r of rels) byFrom.set(r.from, [...(byFrom.get(r.from) || []), { from: r.from, to: r.to, relationType: String(r.relationType || '') }]);
  return rows.filter(r => r.type === 'entity' && typeof r.name === 'string' && Array.isArray(r.observations)).map(e => ({
    name: e.name,
    text: renderEntity({ name: e.name, entityType: String(e.entityType || 'note'), observations: e.observations.map(String) }, { summary: e.summary || '', pinned: !!e.pinned, updatedAt: e.updatedAt || '1970-01-01T00:00:00.000Z', _meta: { migrated_from: file } }, byFrom.get(e.name) || []),
  }));
}

// ── Plan ─────────────────────────────────────────────────────────────────
// Every target is checked here: a folder can only move into a missing or empty one, a link only where nothing
// is. A blocked workspace is left unmapped (no vault project) unless bindExisting says to use what is there.
function plan({ vault, home = os.homedir(), globalDir = path.join(home, '.dispatch'), workspaces, companionDir = 'Ana', bindExisting = false }) {
  if (!vault) throw new Error('Give the vault folder (--vault).');
  vault = path.resolve(vault); globalDir = path.resolve(globalDir);
  const steps = [], warnings = [], projects = [], used = new Set();
  const list = [...new Set((workspaces || readJson(path.join(globalDir, 'workspaces.json')) || []).map(w => path.resolve(String(w))))];
  const entitySteps = (from, to, label) => {
    const notes = notesOf(from).filter(n => !alreadyThere(to, n)); if (!notes.length) return;
    const skip = notes.filter(n => findSecret(n.text)).map(n => n.name);
    for (const n of skip) warnings.push(`${label}: a memory entry ("${maskSecrets(n).slice(0, 60)}") looks like it holds a password, token or key; it stays only in ${from}.`);
    if (notes.length > skip.length) steps.push({ type: 'entities', from, to, count: notes.length - skip.length, why: `${label}: ${notes.length - skip.length} Dispatch memory entries become notes in ${slash(path.relative(vault, to))}` });
  };
  for (const ws of list) {
    if (!exists(ws) || inside(ws, vault) || inside(vault, ws) || lower(ws) === lower(home)) { if (exists(ws)) warnings.push(`${ws}: skipped (home folder or overlaps the vault).`); continue; }
    const beyin = path.join(ws, 'beyin'), jsonl = path.join(ws, '.dispatch', 'memory', 'project.jsonl');
    const hasBeyin = isDir(beyin) && !isLink(beyin), hasMemory = notesOf(jsonl).length > 0;
    if (isLink(beyin)) warnings.push(`${ws}: beyin/ is already a link; left as it is.`);
    if (!hasBeyin && !hasMemory) continue;
    let name = safeName(path.basename(ws)), n = 2; while (used.has(name.toLowerCase())) name = `${safeName(path.basename(ws))} ${n++}`;
    used.add(name.toLowerCase());
    const target = path.join(vault, 'projeler', name), p = { workspace: ws, name, mode: null };
    let bind = true;
    if (!emptyOrMissing(target)) {
      p.mode = 'blocked'; bind = bindExisting;
      warnings.push(`${name}: ${target} already has files, so ${hasBeyin ? 'beyin/ is not moved or linked' : 'nothing is written there'}. ${bindExisting ? 'The workspace is bound to that existing folder (--bind-existing).' : 'The workspace stays unmapped; map it in Settings > Vault or run again with --bind-existing.'}`);
    } else if (hasBeyin && gitTracks(ws, 'beyin')) {
      p.mode = 'repo'; // files stay in git; the vault links to them
      steps.push({ type: 'link', path: target, target: beyin, trust: `projeler/${name}`, why: `${name}: git tracks beyin/, so the files stay in the repo and projeler/${name} links to it` });
      if (hasMemory) warnings.push(`${name}: memory notes will be written to ${path.join(beyin, 'hafiza')} inside the repo (untracked until you commit them).`);
    } else if (hasBeyin) {
      p.mode = 'move';
      steps.push({ type: 'move', from: beyin, to: target, why: `${name}: beyin/ moves into the vault; a junction keeps the old path` }, { type: 'junction', path: beyin, target, imports: ['CLAUDE.md', 'CLAUDE.local.md', 'AGENTS.md', 'GEMINI.md'].map(f => path.join(ws, f)), why: `${name}: old beyin/ path and @beyin/ imports keep working` });
    } else p.mode = 'memory-only';
    if (bind) {
      entitySteps(jsonl, path.join(target, 'hafiza'), name);
      steps.push({ type: 'setting', file: path.join(ws, '.dispatch', 'memory-project.json'), patch: { vaultProject: name }, why: `${name}: workspace mapped to projeler/${name}${p.mode === 'blocked' ? ' (the folder already there)' : ''}` });
      if (readJson(path.join(ws, '.dispatch', 'memory-project.json'))?.instructionBlock) steps.push({ type: 'instructions', workspace: ws, project: name, why: `${name}: the vault block in CLAUDE.md and AGENTS.md points at projeler/${name}` });
    }
    projects.push(p);
  }
  // beyin/ now resolves into the vault (a junction, or the vault's link to a repo): Claude Code has to approve
  // imports from outside the project, or the project brain stops loading
  const linked = projects.filter(x => x.mode === 'move' || x.mode === 'repo').map(x => x.workspace);
  if (linked.length) {
    const file = path.join(home, '.claude.json'), cur = readClaude(file);
    if (!cur.ok) warnings.push(`${file}: ${cur.why}, so it is left as it is. In Claude Code, approve the external @imports of CLAUDE.md once in ${linked.map(w => path.basename(w)).join(', ')}, or the project brain is not loaded.`);
    else if (approvalChanges(cur.data, linked).length) steps.push({ type: 'claude-approval', file, workspaces: linked, why: `Claude Code: CLAUDE.md imports from outside the project approved in ~/.claude.json for ${linked.map(w => path.basename(w)).join(', ')}` });
  }
  const ana = path.join(vault, companionDir), claudeBeyin = path.join(home, '.claude', 'beyin');
  if (exists(claudeBeyin) && !isLink(claudeBeyin)) {
    if (!emptyOrMissing(ana)) warnings.push(`${ana} already has files; ~/.claude/beyin is not moved. Merge it by hand or choose an empty vault folder.`);
    else steps.unshift({ type: 'move', from: claudeBeyin, to: ana, why: 'global brain (~/.claude/beyin) becomes the main companion folder' }, { type: 'junction', path: claudeBeyin, target: ana, imports: [path.join(home, '.claude', 'CLAUDE.md')], why: '~/.claude/CLAUDE.md @imports keep working' });
  } else if (isLink(claudeBeyin)) warnings.push('~/.claude/beyin is already a link; left as it is.');
  entitySteps(path.join(globalDir, 'memory', 'global.jsonl'), path.join(ana, 'hafiza'), 'global');
  steps.push({ type: 'skeleton', vault, companionDir, why: 'missing vault folders and empty companion files are created' });
  steps.push({ type: 'setting', file: path.join(globalDir, 'memory-global.json'), patch: { vaultEnabled: true, vaultPath: vault, vaultCompanionDir: companionDir }, why: 'vault mode turned on' });
  return { vault, home, globalDir, companionDir, created: new Date().toISOString(), projects, steps, warnings };
}

function describe(p) {
  const lines = [`Vault: ${p.vault}`, '', 'Projects:'];
  for (const x of p.projects) lines.push(`- ${x.name} (${x.workspace}): ${{ move: 'beyin/ moves into the vault, junction left behind', repo: 'beyin/ stays in git, the vault links to it', 'memory-only': 'only Dispatch memory entries', blocked: 'blocked, see warnings' }[x.mode]}`);
  lines.push('', 'Steps:', ...p.steps.map((s, i) => `${i + 1}. ${s.why}`));
  if (p.warnings.length) lines.push('', 'Warnings:', ...p.warnings.map(w => `- ${w}`));
  return lines.join('\n');
}

// Everything apply would touch is checked before the first change; a problem stops it with nothing done.
function preflight(p, backupDir) {
  const problems = [];
  for (const s of p.steps) {
    if (s.type === 'move') { if (!isDir(s.from) || isLink(s.from)) problems.push(`${s.from} is not a folder any more.`); if (!emptyOrMissing(s.to)) problems.push(`${s.to} is not empty.`); }
    if (s.type === 'link') { if (exists(s.path)) problems.push(`${s.path} already exists.`); if (!isDir(s.target)) problems.push(`${s.target} is not a folder.`); }
  }
  const roots = [p.vault, path.join(p.home, '.claude', 'beyin'), ...p.projects.map(x => x.workspace), ...p.steps.flatMap(s => [s.from, s.to, s.target].filter(Boolean))];
  for (const r of roots) if (inside(backupDir, r) || inside(r, backupDir)) problems.push(`The backup folder ${backupDir} overlaps ${r}; choose one outside the vault and the projects.`);
  if (exists(backupDir) && fs.readdirSync(backupDir).length) problems.push(`Backup folder ${backupDir} is not empty.`);
  if (problems.length) throw new Error(`Nothing was changed:\n- ${[...new Set(problems)].join('\n- ')}`);
}

// ── Apply ────────────────────────────────────────────────────────────────
const linkDir = (p, target) => fs.symlinkSync(target, p, process.platform === 'win32' ? 'junction' : 'dir');
// Claude @imports that lead into a moved folder now point at the same file in its new place (shared parser).
const rewriteImports = (text, file, home, from, to) => CI.rewrite(text, file, home, f => inside(f, from) && exists(path.join(to, path.relative(from, f))) ? path.join(to, path.relative(from, f)) : null);

// afterStep(step, phase): a test hook to cut the process off at a known point.
function apply(p, { backupDir, noLinks = false, forceCopy = false, afterStep } = {}) {
  backupDir = path.resolve(backupDir || `${p.vault}-yedek-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')}`);
  preflight(p, backupDir);
  fs.mkdirSync(path.join(backupDir, 'files'), { recursive: true });
  const journalFile = path.join(backupDir, 'journal.json');
  const j = { format: FORMAT, version: VERSION, id: crypto.randomBytes(4).toString('hex'), vault: p.vault, home: p.home, backupDir, created: new Date().toISOString(), steps: [] };
  const save = () => { const tmp = `${journalFile}.tmp`; const fd = fs.openSync(tmp, 'w'); try { fs.writeSync(fd, JSON.stringify(j, null, 2)); fs.fsyncSync(fd); } finally { fs.closeSync(fd); } fs.renameSync(tmp, journalFile); };
  let n = 0;
  const copyOut = (src, label) => { const dest = path.join(backupDir, 'files', `${String(++n).padStart(3, '0')}-${label.replace(/[^\w.-]+/g, '_')}`); fs.cpSync(src, dest, { recursive: true }); return dest; };
  // journal first, then the change
  const step = (s, fn) => { s.n = j.steps.length + 1; j.steps.push(s); save(); afterStep?.(s, 'logged'); fn(s); afterStep?.(s, 'applied'); s.applied = true; save(); return s; };
  const write = (file, text, extra = {}) => {
    const before = exists(file) ? { exists: true, sha: fileSha(file) } : { exists: false };
    if (before.exists) { before.backup = copyOut(file, `${path.basename(path.dirname(file))}-${path.basename(file)}`); if (fileSha(before.backup) !== before.sha) throw new Error(`The backup of ${file} does not match it; stopped.`); }
    step({ type: 'file', path: file, before, after: { sha: sha256(Buffer.from(text)) }, ...extra }, s => { const tmp = `${file}.${j.id}.tmp`; fs.writeFileSync(tmp, text); fs.renameSync(tmp, file); });
  };
  const mkdir = dir => { if (!exists(dir)) step({ type: 'mkdir', path: dir }, () => fs.mkdirSync(dir)); };
  const mkdirs = dir => { const missing = []; for (let d = path.resolve(dir); !exists(d); d = path.dirname(d)) missing.unshift(d); missing.forEach(mkdir); };
  // every folder that moves is copied out and checked before the first change
  const moves = new Map();
  for (const s of p.steps) if (s.type === 'move') { const files = hashes(s.from), backup = copyOut(s.from, `${path.basename(path.dirname(s.from))}-${path.basename(s.from)}`); if (!sameHashes(files, hashes(backup))) throw new Error(`The backup of ${s.from} does not match the original; nothing was changed.`); moves.set(s, { files, backup }); }
  save();
  try {
    for (const s of p.steps) {
      if (s.type === 'move') {
        mkdirs(path.dirname(s.to));
        const { files, backup } = moves.get(s);
        step({ type: 'move', from: s.from, to: s.to, toExisted: exists(s.to), part: `${s.to}.tasiniyor-${j.id}`, files, backup }, st => {
          if (exists(s.to)) fs.rmdirSync(s.to); // empty, checked in preflight
          let same = !forceCopy; if (same) { try { fs.renameSync(s.from, s.to); } catch (e) { if (e.code !== 'EXDEV') throw e; same = false; } }
          if (!same) {
            // another disk: a checked copy beside the target, renamed into place, then the source goes
            fs.cpSync(s.from, st.part, { recursive: true });
            if (!sameHashes(files, hashes(st.part))) throw new Error(`The copy of ${s.from} does not match; the original is untouched.`);
            afterStep?.(st, 'copied'); fs.renameSync(st.part, s.to); afterStep?.(st, 'promoted');
            fs.rmSync(s.from, { recursive: true });
          }
        });
      } else if (s.type === 'link') {
        mkdirs(path.dirname(s.path));
        step({ type: 'link', path: s.path, target: s.target }, () => linkDir(s.path, s.target));
        const lf = path.join(p.vault, LINKS_FILE), cur = readJson(lf) || {};
        write(lf, JSON.stringify({ ...cur, links: { ...(cur.links || {}), [s.trust]: s.target } }, null, 2));
      } else if (s.type === 'junction') {
        let linked = !noLinks;
        if (linked) { try { step({ type: 'link', path: s.path, target: s.target }, () => linkDir(s.path, s.target)); } catch { linked = false; } }
        if (!linked) {
          // No junction possible: a pointer note in the old folder, and @imports into it rewritten to the vault path.
          mkdir(s.path);
          write(path.join(s.path, 'TASINDI.md'), `# Taşındı\n\nBu klasörün dosyaları kasada: ${s.target}\n`);
          for (const file of s.imports || []) { let t; try { t = fs.readFileSync(file, 'utf8'); } catch { continue; } const next = rewriteImports(t, file, p.home, s.path, s.target); if (next !== t) write(file, next); }
        }
      } else if (s.type === 'entities') {
        mkdirs(s.to);
        const taken = new Set(fs.readdirSync(s.to).map(f => f.toLowerCase()));
        for (const note of notesOf(s.from)) {
          if (findSecret(note.text)) continue; // the whole note as it would be written, relations included
          if (alreadyThere(s.to, note)) continue;
          const base = entityFile(note.name); let f = `${base}.md`, k = 2; while (taken.has(f.toLowerCase())) f = `${base}-${k++}.md`; taken.add(f.toLowerCase());
          write(path.join(s.to, f), note.text);
        }
      } else if (s.type === 'skeleton') {
        for (const d of [s.companionDir, 'projeler', 'knowledge/dersler', 'knowledge/kaliplar', 'knowledge/kavramlar', 'daily', 'gorevler', 'kisiler', 'gozlemler', 'Arsiv']) mkdirs(at(s.vault, d));
        for (const f of ['Core.md', 'Kurallar.md', 'Kurallar-Detay.md', 'Threads.md', 'Last-Session.md', 'Journal.md']) { const file = path.join(s.vault, s.companionDir, f); if (!exists(file)) write(file, `# ${f.replace(/\.md$/, '')}\n`); }
        const idx = path.join(s.vault, 'knowledge', 'index.md'); if (!exists(idx)) write(idx, '# Bilgi dizini\n\nHer kavram ve ders için bir satır.\n');
      } else if (s.type === 'instructions') {
        const text = VI.block({ root: p.vault, project: s.project, companionDir: p.companionDir });
        for (const f of VI.FILES) { const file = path.join(s.workspace, f); let cur = null; try { cur = fs.readFileSync(file, 'utf8'); } catch {} const next = VI.withBlock(cur, text); if (next !== cur) write(file, next); }
      } else if (s.type === 'claude-approval') {
        // only the two fields of the listed projects change; the journal keeps their values from before, not a
        // copy of the file (Claude Code writes to it all the time, and it can hold MCP keys)
        const cur = readClaude(s.file);
        if (!cur.ok) { (j.warnings = j.warnings || []).push(`${s.file}: ${cur.why}; left as it is, approve the external CLAUDE.md imports in Claude Code.`); continue; }
        const changes = approvalChanges(cur.data, s.workspaces);
        if (!changes.length) continue;
        step({ type: 'claude-approval', path: s.file, projectsExisted: isObj(cur.data.projects), changes }, st => {
          const now = readClaude(st.path); if (!now.ok) throw new Error(`${st.path}: ${now.why}; it was not changed.`);
          if (!isObj(now.data.projects)) now.data.projects = {};
          for (const c of st.changes) { const e = isObj(now.data.projects[c.key]) ? now.data.projects[c.key] : (now.data.projects[c.key] = {}); for (const f of CLAUDE_FIELDS) e[f] = true; }
          writeClaude(st.path, now, `${st.path}.${j.id}.tmp`);
        });
      } else if (s.type === 'setting') {
        mkdirs(path.dirname(s.file));
        // the app finds the undo record through vaultLastManifest, so that write is a journal step too
        write(s.file, JSON.stringify({ ...(readJson(s.file) || {}), ...s.patch, ...(s.patch.vaultEnabled ? { vaultLastManifest: journalFile } : {}) }, null, 2), s.patch.vaultEnabled ? { marker: true } : {});
      }
    }
  } catch (e) { j.failed = String(e.message || e); save(); e.message = `${e.message} (journal: ${journalFile}; roll back with it)`; throw e; }
  j.done = true; save();
  return { manifest: journalFile, journal: journalFile, steps: j.steps.length, warnings: j.warnings || [] };
}

// ── Rollback ─────────────────────────────────────────────────────────────
function rollback(journalFile) {
  const j = readJson(journalFile);
  const old = j && !j.format && Array.isArray(j.ops) ? ` It is the manifest (version ${j.version}) of an earlier development build of the vault migration, which this Dispatch does not undo; undo it with the build that made it. Nothing was changed.` : '';
  if (!j || j.format !== FORMAT || !Array.isArray(j.steps)) throw new Error(`Not a vault migration journal: ${journalFile}.${old}`);
  if (j.version !== VERSION) throw new Error(`Unknown vault migration journal version "${j.version}" in ${journalFile}: this Dispatch undoes version ${VERSION} only${j.version < VERSION ? '; this journal belongs to an earlier development build of the vault migration, undo it with the build that made it' : ''}. Nothing was changed.`);
  // A step counts as undone only when everything it has to bring back is back and checked against its SHA; a
  // step that could not be finished stays open, so every later call retries it and reports it again.
  const report = { restored: [], fromBackup: [], archived: [], problems: [], already: j.steps.every(s => s.undone) };
  const save = () => { const tmp = `${journalFile}.tmp`; fs.writeFileSync(tmp, JSON.stringify(j, null, 2)); fs.renameSync(tmp, journalFile); };
  let keepDir = null;
  // a copy into the vault archive that never replaces anything; the same content is archived once per step
  const archive = (s, file, why) => {
    const sha = fileSha(file); s.archived = s.archived || []; if (s.archived.includes(sha)) return; s.archived.push(sha);
    if (!keepDir) { const base = path.join(j.vault, 'Arsiv', `geri-alma-${new Date().toISOString().slice(0, 10)}-${j.id}`); keepDir = base; for (let i = 2; exists(keepDir); i++) keepDir = `${base}-${i}`; fs.mkdirSync(keepDir, { recursive: true }); }
    let dest; for (let i = report.archived.length + 1; ; i++) { dest = path.join(keepDir, `${i}-${path.basename(file)}`); if (!exists(dest)) break; }
    fs.copyFileSync(file, dest, fs.constants.COPYFILE_EXCL); report.archived.push({ file, copy: dest, why });
  };
  // restore one file from its backup; true only when the result is checked to be the recorded content
  const fromBackup = (src, dest, sha) => {
    if (fileSha(src) !== sha) { report.problems.push(`${dest}: its backup ${src} is missing or does not match; not restored. Repair the backup and undo again.`); return false; }
    fs.mkdirSync(path.dirname(dest), { recursive: true }); fs.copyFileSync(src, dest);
    if (fileSha(dest) !== sha) { report.problems.push(`${dest}: restored but does not match its backup; undo again.`); return false; }
    return true;
  };
  const moveDir = (from, to) => { fs.mkdirSync(path.dirname(to), { recursive: true }); try { fs.renameSync(from, to); } catch (e) { if (e.code !== 'EXDEV') throw e; fs.cpSync(from, to, { recursive: true }); fs.rmSync(from, { recursive: true }); } };
  // each returns 'done', 'open' (try again later, the rest can go on) or 'blocked' (stop here)
  const undo = {
    file(s) {
      const tmp = `${s.path}.${j.id}.tmp`; if (exists(tmp)) fs.rmSync(tmp);
      const now = fileSha(s.path), was = s.before.exists ? s.before.sha : null;
      if (now === was) return 'done'; // never written, or already back
      if (now !== s.after.sha && now !== null) archive(s, s.path, 'changed after the migration wrote it');
      if (!s.before.exists) { fs.rmSync(s.path); report.restored.push(s.path); return 'done'; }
      if (!fromBackup(s.before.backup, s.path, s.before.sha)) return 'open';
      report.restored.push(s.path); return 'done';
    },
    // the two fields go back to their recorded values (absent ones removed); an entry the migration added is
    // removed, unless Claude Code has since written its own fields into it, then only the two fields go
    'claude-approval'(s) {
      const tmp = `${s.path}.${j.id}.tmp`; if (exists(tmp)) fs.rmSync(tmp);
      const cur = readClaude(s.path);
      if (!cur.ok) { report.problems.push(`${s.path}: ${cur.why}, so the Claude Code approvals were not put back. Repair it and undo again.`); return 'open'; }
      const projects = isObj(cur.data.projects) ? cur.data.projects : null; let changed = false;
      for (const c of s.changes) {
        const e = projects && projects[c.key]; if (!isObj(e)) continue;
        if (!c.existed && Object.keys(e).every(f => CLAUDE_FIELDS.includes(f))) { delete projects[c.key]; changed = true; continue; }
        for (const f of CLAUDE_FIELDS) {
          if (f in c.before) { if (e[f] !== c.before[f]) { e[f] = c.before[f]; changed = true; } }
          else if (f in e) { delete e[f]; changed = true; }
        }
      }
      if (!s.projectsExisted && projects && !Object.keys(projects).length) { delete cur.data.projects; changed = true; }
      if (changed) { writeClaude(s.path, cur, tmp); report.restored.push(s.path); }
      return 'done';
    },
    mkdir(s) { try { if (isDir(s.path) && !isLink(s.path) && !fs.readdirSync(s.path).length) fs.rmdirSync(s.path); } catch {} return 'done'; },
    link(s) {
      if (!isLink(s.path)) return 'done';
      const r = realOr(s.path); if (r && lower(r) !== lower(realOr(s.target) || s.target)) { report.problems.push(`${s.path} is a link to ${r} now, not the one the migration made; left as it is.`); return 'open'; }
      try { fs.unlinkSync(s.path); } catch { fs.rmdirSync(s.path); } report.restored.push(s.path); return 'done';
    },
    move(s) {
      if (exists(s.part)) fs.rmSync(s.part, { recursive: true }); // an unfinished copy beside the target
      if (isLink(s.from)) { report.problems.push(`${s.from} is still a link; remove it and undo again.`); return 'blocked'; }
      const atFrom = exists(s.from), atTo = exists(s.to) && !isLink(s.to);
      if (atTo && atFrom) {
        // cut off between placing the checked copy and removing the source: the target is whole; any file on the
        // source side that is not exactly as recorded is archived before the source goes
        for (const f of listFiles(s.from)) if (s.files[f] !== fileSha(at(s.from, f)) && fileSha(at(s.from, f)) !== fileSha(at(s.to, f))) archive(s, at(s.from, f), 'changed on the source side of a cut-off move');
        fs.rmSync(s.from, { recursive: true });
      }
      if (atTo) moveDir(s.to, s.from);
      else if (!atFrom) fs.mkdirSync(s.from, { recursive: true }); // both gone: rebuilt from the backup below
      let whole = true;
      for (const [f, sha] of Object.entries(s.files)) if (!exists(at(s.from, f))) { if (fromBackup(at(s.backup, f), at(s.from, f), sha)) report.fromBackup.push(at(s.from, f)); else whole = false; }
      if (s.toExisted && !exists(s.to)) fs.mkdirSync(s.to);
      report.restored.push(s.from);
      return whole ? 'done' : 'open';
    },
  };
  // backwards, except the settings write that points the app at this journal: it is undone last, and only when
  // everything else is undone, so an unfinished undo can always be found and run again from the app
  const order = [...j.steps].reverse(), marker = order.filter(s => s.marker);
  for (const s of [...order.filter(s => !s.marker), ...marker]) {
    if (s.undone) continue;
    if (s.marker && j.steps.some(x => !x.marker && !x.undone)) continue;
    const before = report.problems.length, r = undo[s.type](s);
    if (r === 'done' && report.problems.length === before) { s.undone = true; delete s.open; } else s.open = report.problems.slice(before);
    save();
    if (r === 'blocked') break;
  }
  const left = j.steps.filter(s => !s.undone);
  if (left.length) {
    // what is still open is reported on every call, also when this call made no new attempt at it
    for (const s of left) if (!s.marker && !s.open?.some(p => report.problems.includes(p))) report.problems.push(...(s.open?.length ? s.open : [`step ${s.n} (${s.type} ${s.path || s.from}) is not undone yet`]));
    report.problems.push(`${left.length} of ${j.steps.length} steps are not undone; the settings still point at ${journalFile}, so Undo can run again.`);
  } else if (!j.rolledBack) { j.rolledBack = new Date().toISOString(); save(); }
  report.already = report.already && !left.length;
  report.ok = !report.problems.length;
  return report;
}

module.exports = { plan, describe, apply, rollback, rewriteImports, VERSION };

if (require.main === module) {
  const argv = process.argv.slice(2), get = k => { const i = argv.indexOf(k); return i >= 0 ? argv[i + 1] : undefined; };
  const all = k => argv.flatMap((a, i) => a === k ? [argv[i + 1]] : []);
  try {
    if (argv.includes('--rollback')) { const r = rollback(path.resolve(get('--rollback'))); console.log(JSON.stringify(r, null, 2)); process.exit(r.ok ? 0 : 1); }
    const p = plan({ vault: get('--vault'), home: get('--home') || os.homedir(), globalDir: get('--global-dir'), workspaces: all('--workspace').length ? all('--workspace') : undefined, companionDir: get('--companion') || 'Ana', bindExisting: argv.includes('--bind-existing') });
    if (!argv.includes('--apply')) { console.log(argv.includes('--json') ? JSON.stringify(p, null, 2) : `${describe(p)}\n\nDry run: nothing was changed. Add --apply to do it.`); process.exit(0); }
    const r = apply(p, { backupDir: get('--backup') });
    console.log(`${describe(p)}\n\nDone. Backup and journal: ${r.journal}\nUndo with: node ${path.basename(__filename)} --rollback "${r.journal}"`);
  } catch (e) { console.error(String(e.message || e)); process.exit(1); }
}
