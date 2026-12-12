#!/usr/bin/env node
// One-time, reversible move of existing memory into the vault (docs/VAULT-TASARIM.md, section 7).
// Adapted from avenoxai/avenoxbeyin (MIT), migration: plan first, back up outside the vault, keep the
// old paths working, roll back from a manifest; no code taken.
//   plan:     what would happen, nothing written; every target is checked here and again before apply
//   apply:    copies every touched folder and file to the backup folder (checked by hash), then acts. The
//             manifest is an intent log: each step is written to it (atomically) before it runs and marked
//             done after, so a run cut off at any point can be undone
//   rollback: undoes the manifest in reverse order, each step at most once (safe to run again); nothing
//             written to the vault since is lost
// Steps per workspace: a beyin/ folder moves to projeler/<name>/ with a junction left in its place; when
// git tracks that beyin/, the files stay in the repo and projeler/<name> becomes a junction to it instead
// (recorded in the vault's .dispatch-vault.json as a trusted link). .dispatch/memory/project.jsonl entities
// become notes in projeler/<name>/hafiza/ (all of them, even when a brain file says the same; memory_audit
// lists such pairs; an entity that looks like it holds a secret stays only in the old file).
// ~/.claude/beyin moves to Ana/ with a junction, ~/.dispatch/memory/global.jsonl entities go to Ana/hafiza/.
// Old JSONL files stay where they are.
// CLI: node vault-migrate.cjs --vault <dir> [--workspace <dir>]... [--bind-existing] [--apply [--backup <dir>] | --rollback <manifest.json>] [--json]
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { spawnSync } = require('node:child_process');
const { renderEntity, sha256, findSecret, LINKS_FILE } = require('./vault.cjs');
const VI = require('./vault-instructions.cjs');

const readJson = f => { try { return JSON.parse(fs.readFileSync(f, 'utf8')); } catch { return null; } };
const isLink = p => { try { return fs.lstatSync(p).isSymbolicLink(); } catch { return false; } };
const exists = p => { try { fs.lstatSync(p); return true; } catch { return false; } };
const isDir = p => { try { return fs.statSync(p).isDirectory(); } catch { return false; } };
const emptyOrMissing = p => !exists(p) || (isDir(p) && !isLink(p) && fs.readdirSync(p).length === 0);
const listFiles = dir => { const out = []; const walk = (d, rel) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const r = rel ? `${rel}/${e.name}` : e.name; if (e.isDirectory()) walk(path.join(d, e.name), r); else if (e.isFile()) out.push(r); } }; try { walk(dir, ''); } catch {} return out; };
const fileSha = f => { try { return sha256(fs.readFileSync(f)); } catch { return null; } };
const hashes = dir => Object.fromEntries(listFiles(dir).map(f => [f, fileSha(path.join(dir, ...f.split('/')))]));
const sameHashes = (a, b) => { const ka = Object.keys(a).sort(), kb = Object.keys(b).sort(); return ka.length === kb.length && ka.every((k, i) => k === kb[i] && a[k] === b[k]); };
const safeName = s => String(s).replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '').trim() || 'proje';
const entityFile = name => String(name).replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '').slice(0, 120) || 'entity';
const lower = p => path.resolve(p).toLowerCase();
const inside = (a, b) => (lower(a) + path.sep).startsWith(lower(b) + path.sep);
const slash = p => String(p).split(path.sep).join('/');

function gitTracks(ws, rel) {
  const r = spawnSync('git', ['-C', ws, 'ls-files', '--', rel], { encoding: 'utf8', windowsHide: true });
  if (r.error) return exists(path.join(ws, '.git')); // no git: a repo is assumed to track it, so nothing moves
  return r.status === 0 && r.stdout.trim().length > 0;
}
function entitiesOf(file) {
  let data = ''; try { data = fs.readFileSync(file, 'utf8'); } catch { return { entities: [], relations: [] }; }
  const rows = data.split('\n').map(l => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean);
  return { entities: rows.filter(r => r.type === 'entity' && typeof r.name === 'string' && Array.isArray(r.observations)), relations: rows.filter(r => r.type === 'relation' && r.from && r.to) };
}
const secretIn = e => findSecret(JSON.stringify([e.name, e.entityType, e.summary, e.observations]));

// ── Plan ─────────────────────────────────────────────────────────────────
// Every target is checked here: a folder can only move into a missing or empty one, a link only where nothing
// is. A blocked project is not bound to the vault unless bindExisting says to use the folder already there.
function plan({ vault, home = os.homedir(), globalDir = path.join(home, '.dispatch'), workspaces, companionDir = 'Ana', bindExisting = false }) {
  if (!vault) throw new Error('Give the vault folder (--vault).');
  vault = path.resolve(vault); globalDir = path.resolve(globalDir);
  const steps = [], warnings = [], projects = [], used = new Set();
  const list = [...new Set((workspaces || readJson(path.join(globalDir, 'workspaces.json')) || []).map(w => path.resolve(String(w))))];
  const entitySteps = (from, to, name) => {
    const g = entitiesOf(from); if (!g.entities.length) return;
    const skip = g.entities.filter(secretIn).map(e => e.name);
    for (const n of skip) warnings.push(`${name}: memory entry "${n}" looks like it holds a password, token or key; it stays only in ${from}.`);
    if (g.entities.length > skip.length) steps.push({ type: 'entities', from, to, skip, count: g.entities.length - skip.length, why: `${name}: ${g.entities.length - skip.length} Dispatch memory entries become notes in ${slash(path.relative(vault, to))}` });
  };
  for (const ws of list) {
    if (!exists(ws) || inside(ws, vault) || inside(vault, ws) || lower(ws) === lower(home)) { if (exists(ws)) warnings.push(`${ws}: skipped (home folder or overlaps the vault).`); continue; }
    const beyin = path.join(ws, 'beyin'), jsonl = path.join(ws, '.dispatch', 'memory', 'project.jsonl');
    const hasBeyin = isDir(beyin) && !isLink(beyin), hasMemory = entitiesOf(jsonl).entities.length > 0;
    if (isLink(beyin)) warnings.push(`${ws}: beyin/ is already a link; left as it is.`);
    if (!hasBeyin && !hasMemory) continue;
    let name = safeName(path.basename(ws)), n = 2; while (used.has(name.toLowerCase())) name = `${safeName(path.basename(ws))} ${n++}`;
    used.add(name.toLowerCase());
    const target = path.join(vault, 'projeler', name), p = { workspace: ws, name, mode: null };
    let bind = true;
    if (hasBeyin) {
      const repo = gitTracks(ws, 'beyin');
      if (!emptyOrMissing(target)) {
        p.mode = 'blocked'; bind = bindExisting;
        warnings.push(`${name}: ${target} already has files, so beyin/ ${repo ? 'cannot be linked' : 'is not moved'}. ${bindExisting ? 'The workspace is bound to that existing folder (--bind-existing).' : 'The workspace is not bound; bind it in Settings > Vault or run again with --bind-existing.'}`);
      } else if (repo) {
        p.mode = 'repo'; // files stay in git; the vault links to them
        steps.push({ type: 'link', path: target, target: beyin, trust: `projeler/${name}`, why: `${name}: git tracks beyin/, so the files stay in the repo and projeler/${name} links to it` });
        if (hasMemory) warnings.push(`${name}: memory notes will be written to ${path.join(beyin, 'hafiza')} inside the repo (untracked until you commit them).`);
      } else {
        p.mode = 'move';
        steps.push({ type: 'move', from: beyin, to: target, files: listFiles(beyin).length, why: `${name}: beyin/ moves into the vault; a junction keeps the old path` }, { type: 'junction', path: beyin, target, imports: ['CLAUDE.md', 'CLAUDE.local.md', 'AGENTS.md', 'GEMINI.md'].map(f => path.join(ws, f)), why: `${name}: old beyin/ path and @beyin/ imports keep working` });
      }
    } else if (!emptyOrMissing(target) && !bindExisting) {
      p.mode = 'blocked'; bind = false;
      warnings.push(`${name}: ${target} already has files; not bound. Run again with --bind-existing to use it.`);
    } else p.mode = 'memory-only';
    if (bind) {
      entitySteps(jsonl, path.join(target, 'hafiza'), name);
      steps.push({ type: 'setting', file: path.join(ws, '.dispatch', 'memory-project.json'), patch: { vaultProject: name }, why: `${name}: workspace bound to projeler/${name}${p.mode === 'blocked' ? ' (the folder already there)' : ''}` });
      if (readJson(path.join(ws, '.dispatch', 'memory-project.json'))?.instructionBlock) steps.push({ type: 'instructions', workspace: ws, project: name, why: `${name}: the vault block in CLAUDE.md and AGENTS.md points at projeler/${name}` });
    }
    projects.push(p);
  }
  const ana = path.join(vault, companionDir), claudeBeyin = path.join(home, '.claude', 'beyin');
  if (exists(claudeBeyin) && !isLink(claudeBeyin)) {
    if (!emptyOrMissing(ana)) warnings.push(`${ana} already has files; ~/.claude/beyin is not moved. Merge it by hand or choose an empty vault folder.`);
    else steps.unshift({ type: 'move', from: claudeBeyin, to: ana, files: listFiles(claudeBeyin).length, why: 'global brain (~/.claude/beyin) becomes the main companion folder' }, { type: 'junction', path: claudeBeyin, target: ana, imports: [path.join(home, '.claude', 'CLAUDE.md')], why: '~/.claude/CLAUDE.md @imports keep working' });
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
// Rewrites Claude @imports that lead into a moved folder (relative, ~/ and absolute forms; not in code fences)
// so they point at the same file in its new place. Only paths that exist there are changed.
function rewriteImports(text, file, home, from, to) {
  let fence = false;
  return text.split(/(\r?\n)/).map(line => {
    if (/^\s*(```|~~~)/.test(line)) { fence = !fence; return line; }
    if (fence) return line;
    return line.replace(/(^|\s)@(\S+)/g, (m, pre, raw) => {
      const p = raw.startsWith('~/') || raw.startsWith('~\\') ? path.join(home, raw.slice(2)) : path.isAbsolute(raw) ? raw : path.resolve(path.dirname(file), raw);
      if (!inside(p, from)) return m;
      const moved = path.join(to, path.relative(from, p));
      return exists(moved) ? `${pre}@${slash(moved)}` : m;
    });
  }).join('');
}
const linkDir = (p, target) => { fs.mkdirSync(path.dirname(p), { recursive: true }); fs.symlinkSync(target, p, process.platform === 'win32' ? 'junction' : 'dir'); };

function apply(p, { backupDir, noLinks = false, forceCopy = false, afterOp } = {}) {
  backupDir = path.resolve(backupDir || `${p.vault}-yedek-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')}`);
  preflight(p, backupDir);
  fs.mkdirSync(backupDir, { recursive: true });
  const manifestFile = path.join(backupDir, 'manifest.json');
  const manifest = { version: 2, id: crypto.randomBytes(4).toString('hex'), vault: p.vault, home: p.home, backupDir, applied: new Date().toISOString(), ops: [] };
  // atomic and flushed: a manifest on disk is always whole
  const save = () => { const tmp = `${manifestFile}.tmp`; const fd = fs.openSync(tmp, 'w'); try { fs.writeSync(fd, JSON.stringify(manifest, null, 2)); fs.fsyncSync(fd); } finally { fs.closeSync(fd); } fs.renameSync(tmp, manifestFile); };
  // intent log: the op is on disk before the change, marked done after it
  const run = (op, fn) => { op.state = 'pending'; manifest.ops.push(op); save(); fn(op); afterOp?.(op, 'done'); op.state = 'done'; save(); return op; };
  let n = 0;
  const copyOut = (src, label) => { const dest = path.join(backupDir, `${String(++n).padStart(2, '0')}-${label.replace(/[^\w.-]+/g, '_')}`); fs.cpSync(src, dest, { recursive: true }); return dest; };
  // every source folder is copied and checked before anything changes
  for (const s of p.steps) if (s.type === 'move') {
    s.hashes = hashes(s.from); s.backup = copyOut(s.from, path.basename(path.dirname(s.from)) + '-' + path.basename(s.from));
    if (!sameHashes(s.hashes, hashes(s.backup))) throw new Error(`The backup of ${s.from} does not match the original; nothing was changed.`);
  }
  save();
  const write = (file, text) => {
    const had = exists(file), op = { type: 'write', path: file, sha: sha256(Buffer.from(text)) };
    if (had) { op.backup = copyOut(file, path.basename(path.dirname(file)) + '-' + path.basename(file)); op.backupSha = fileSha(op.backup); if (op.backupSha !== fileSha(file)) throw new Error(`The backup of ${file} does not match it.`); }
    run(op, () => { fs.mkdirSync(path.dirname(file), { recursive: true }); const tmp = `${file}.${manifest.id}.tmp`; fs.writeFileSync(tmp, text); fs.renameSync(tmp, file); });
  };
  const mkdir = dir => { if (!exists(dir)) run({ type: 'mkdir', path: dir }, () => fs.mkdirSync(dir)); };
  const mkdirs = dir => { const missing = []; for (let d = dir; !exists(d); d = path.dirname(d)) missing.unshift(d); missing.forEach(mkdir); };
  try {
    for (const s of p.steps) {
      if (s.type === 'move') {
        mkdirs(path.dirname(s.to));
        run({ type: 'move', from: s.from, to: s.to, backup: s.backup, files: s.hashes }, op => {
          if (exists(s.to)) fs.rmdirSync(s.to); // empty, checked in preflight
          let same = !forceCopy; if (same) { try { fs.renameSync(s.from, s.to); } catch (e) { if (e.code !== 'EXDEV') throw e; same = false; } }
          if (!same) {
            // another disk: a checked copy next to the target, renamed into place, then the source goes
            const part = `${s.to}.tasiniyor`; op.part = part; save();
            fs.cpSync(s.from, part, { recursive: true });
            if (!sameHashes(s.hashes, hashes(part))) throw new Error(`The copy of ${s.from} does not match; the original is untouched.`);
            fs.renameSync(part, s.to); op.stage = 'copied'; save(); afterOp?.(op, 'copied');
            fs.rmSync(s.from, { recursive: true });
          }
        });
      } else if (s.type === 'link') {
        mkdirs(path.dirname(s.path));
        run({ type: 'link', path: s.path, target: s.target }, () => linkDir(s.path, s.target));
        const lf = path.join(p.vault, LINKS_FILE), cur = readJson(lf) || {};
        write(lf, JSON.stringify({ ...cur, links: { ...(cur.links || {}), [s.trust]: s.target } }, null, 2));
      } else if (s.type === 'junction') {
        let linked = !noLinks;
        if (linked) { try { run({ type: 'link', path: s.path, target: s.target }, () => linkDir(s.path, s.target)); } catch { manifest.ops.pop(); save(); linked = false; } }
        if (!linked) {
          // No junction possible: a pointer note in the old folder, and @imports into it rewritten to the vault path.
          mkdir(s.path);
          write(path.join(s.path, 'TASINDI.md'), `# Taşındı\n\nBu klasörün dosyaları kasada: ${s.target}\n`);
          for (const file of s.imports || []) { let t; try { t = fs.readFileSync(file, 'utf8'); } catch { continue; } const next = rewriteImports(t, file, p.home, s.path, s.target); if (next !== t) write(file, next); }
        }
      } else if (s.type === 'entities') {
        const g = entitiesOf(s.from), byFrom = new Map(), skip = new Set(s.skip || []);
        for (const r of g.relations) byFrom.set(r.from, [...(byFrom.get(r.from) || []), { from: r.from, to: r.to, relationType: r.relationType }]);
        mkdirs(s.to);
        const taken = new Set(fs.readdirSync(s.to).map(f => f.toLowerCase()));
        for (const e of g.entities) {
          if (skip.has(e.name) || secretIn(e)) continue;
          const base = entityFile(e.name); let f = `${base}.md`, k = 2; while (taken.has(f.toLowerCase())) f = `${base}-${k++}.md`; taken.add(f.toLowerCase());
          write(path.join(s.to, f), renderEntity({ name: e.name, entityType: String(e.entityType || 'note'), observations: e.observations.map(String) }, { summary: e.summary || '', pinned: !!e.pinned, updatedAt: e.updatedAt || new Date().toISOString(), _meta: { migrated_from: s.from } }, byFrom.get(e.name) || []));
        }
      } else if (s.type === 'skeleton') {
        for (const d of [s.companionDir, 'projeler', 'knowledge/dersler', 'knowledge/kaliplar', 'knowledge/kavramlar', 'daily', 'gorevler', 'kisiler', 'gozlemler', 'Arsiv']) mkdirs(path.join(s.vault, ...d.split('/')));
        for (const f of ['Core.md', 'Kurallar.md', 'Kurallar-Detay.md', 'Threads.md', 'Last-Session.md', 'Journal.md']) { const file = path.join(s.vault, s.companionDir, f); if (!exists(file)) write(file, `# ${f.replace(/\.md$/, '')}\n`); }
        const idx = path.join(s.vault, 'knowledge', 'index.md'); if (!exists(idx)) write(idx, '# Bilgi dizini\n\nHer kavram ve ders için bir satır.\n');
      } else if (s.type === 'instructions') {
        const text = VI.block({ root: p.vault, project: s.project, companionDir: p.companionDir });
        for (const f of VI.FILES) { const file = path.join(s.workspace, f); let cur = null; try { cur = fs.readFileSync(file, 'utf8'); } catch {} const next = VI.withBlock(cur, text); if (next !== cur) write(file, next); }
      } else if (s.type === 'setting') {
        mkdirs(path.dirname(s.file));
        // the app finds the undo list through vaultLastManifest, so that write is part of the manifest too
        write(s.file, JSON.stringify({ ...(readJson(s.file) || {}), ...s.patch, ...(s.patch.vaultEnabled ? { vaultLastManifest: manifestFile } : {}) }, null, 2));
      }
    }
  } catch (e) { manifest.failed = String(e.message || e); save(); e.message = `${e.message} (manifest: ${manifestFile}; roll back with it)`; throw e; }
  manifest.done = true; save();
  return { manifest: manifestFile, ops: manifest.ops.length };
}

// ── Rollback ─────────────────────────────────────────────────────────────
// Reverse order, each op once (marked undone in the manifest as it goes, so a second run continues or does
// nothing). A moved folder goes back with every later edit in it; a file that was in it and is gone now
// comes back from the backup. A file the migration wrote and someone changed since is copied to
// <vault>/Arsiv/geri-alma-<date>-<id>/ before it is put back.
function rollback(manifestFile) {
  const m = readJson(manifestFile); if (!m || !Array.isArray(m.ops)) throw new Error(`Not a migration manifest: ${manifestFile}`);
  const report = { restored: [], fromBackup: [], kept: [], already: m.ops.every(op => op.undone) };
  const save = () => { const tmp = `${manifestFile}.tmp`; fs.writeFileSync(tmp, JSON.stringify(m, null, 2)); fs.renameSync(tmp, manifestFile); };
  let keepDir = null;
  const keep = (file, why) => {
    if (!keepDir) { const base = path.join(m.vault, 'Arsiv', `geri-alma-${new Date().toISOString().slice(0, 10)}-${m.id || 'eski'}`); keepDir = base; for (let i = 2; exists(keepDir); i++) keepDir = `${base}-${i}`; fs.mkdirSync(keepDir, { recursive: true }); }
    let dest; for (let i = report.kept.length + 1; ; i++) { dest = path.join(keepDir, `${i}-${path.basename(file)}`); if (!exists(dest)) break; }
    fs.copyFileSync(file, dest, fs.constants.COPYFILE_EXCL); report.kept.push({ file, copy: dest, why });
  };
  const moveBack = (to, from) => { fs.mkdirSync(path.dirname(from), { recursive: true }); try { fs.renameSync(to, from); } catch (e) { if (e.code !== 'EXDEV') throw e; fs.cpSync(to, from, { recursive: true }); fs.rmSync(to, { recursive: true }); } };
  for (const op of [...m.ops].reverse()) {
    if (op.undone) continue;
    if (op.type === 'write') {
      if (exists(op.path) && op.state === 'done' && fileSha(op.path) !== op.sha) keep(op.path, 'changed after the migration');
      if (op.backup) { if (fileSha(op.backup) !== op.backupSha) throw new Error(`The backup ${op.backup} does not match its record; ${op.path} was left as it is.`); fs.mkdirSync(path.dirname(op.path), { recursive: true }); fs.copyFileSync(op.backup, op.path); }
      else if (exists(op.path)) { if (op.state !== 'done' && fileSha(op.path) !== op.sha) keep(op.path, 'unknown content from a cut-off write'); fs.rmSync(op.path); }
      for (const t of fs.existsSync(path.dirname(op.path)) ? fs.readdirSync(path.dirname(op.path)).filter(f => f.endsWith(`.${m.id}.tmp`)) : []) fs.rmSync(path.join(path.dirname(op.path), t));
      report.restored.push(op.path);
    } else if (op.type === 'link') {
      if (isLink(op.path)) { try { fs.unlinkSync(op.path); } catch { fs.rmdirSync(op.path); } report.restored.push(op.path); }
    } else if (op.type === 'move') {
      const atFrom = exists(op.from), atTo = exists(op.to);
      if (op.part && exists(op.part)) fs.rmSync(op.part, { recursive: true }); // an unfinished copy to another disk
      if (atTo && atFrom) {
        // cut off while the source of a copy to another disk was being removed; the target is the checked copy
        if (op.stage !== 'copied' || isLink(op.from)) throw new Error(`Both ${op.from} and ${op.to} exist; move one aside and run rollback again.`);
        fs.rmSync(op.from, { recursive: true }); moveBack(op.to, op.from);
      } else if (atTo) moveBack(op.to, op.from);
      else if (!atFrom) fs.cpSync(op.backup, op.from, { recursive: true });
      // files deleted after the move come back from the backup
      for (const f of Object.keys(op.files || {})) { const dest = path.join(op.from, ...f.split('/')); if (!exists(dest)) { const src = path.join(op.backup, ...f.split('/')); if (fileSha(src) === op.files[f]) { fs.mkdirSync(path.dirname(dest), { recursive: true }); fs.copyFileSync(src, dest); report.fromBackup.push(dest); } } }
      report.restored.push(op.from);
    } else if (op.type === 'mkdir') { try { if (!fs.readdirSync(op.path).length) fs.rmdirSync(op.path); } catch {} }
    op.undone = true; save();
  }
  if (!m.rolledBack) { m.rolledBack = new Date().toISOString(); save(); }
  return report;
}

module.exports = { plan, describe, apply, rollback, rewriteImports };

if (require.main === module) {
  const argv = process.argv.slice(2), get = k => { const i = argv.indexOf(k); return i >= 0 ? argv[i + 1] : undefined; };
  const all = k => argv.flatMap((a, i) => a === k ? [argv[i + 1]] : []);
  try {
    if (argv.includes('--rollback')) { console.log(JSON.stringify(rollback(path.resolve(get('--rollback'))), null, 2)); process.exit(0); }
    const p = plan({ vault: get('--vault'), home: get('--home') || os.homedir(), globalDir: get('--global-dir'), workspaces: all('--workspace').length ? all('--workspace') : undefined, companionDir: get('--companion') || 'Ana', bindExisting: argv.includes('--bind-existing') });
    if (!argv.includes('--apply')) { console.log(argv.includes('--json') ? JSON.stringify(p, null, 2) : `${describe(p)}\n\nDry run: nothing was changed. Add --apply to do it.`); process.exit(0); }
    const r = apply(p, { backupDir: get('--backup') });
    console.log(`${describe(p)}\n\nDone. Backup and manifest: ${r.manifest}\nUndo with: node ${path.basename(__filename)} --rollback "${r.manifest}"`);
  } catch (e) { console.error(String(e.message || e)); process.exit(1); }
}
