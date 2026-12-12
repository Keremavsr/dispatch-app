#!/usr/bin/env node
// One-time, reversible move of existing memory into the vault (docs/VAULT-TASARIM.md, section 7).
// Adapted from avenoxai/avenoxbeyin (MIT), migration: plan first, back up outside the vault, keep the
// old paths working, roll back from a manifest; no code taken.
//   plan:     what would happen, nothing written
//   apply:    copies every touched file to the backup folder, writes manifest.json there, then acts
//   rollback: undoes the manifest in reverse order; nothing written to the vault since is lost
// Steps per workspace: a beyin/ folder moves to projeler/<name>/ with a junction left in its place; when
// git tracks that beyin/, the files stay in the repo and projeler/<name> becomes a junction to it instead.
// .dispatch/memory/project.jsonl entities become notes in projeler/<name>/hafiza/ (all of them, even when
// a brain file says the same; memory_audit lists such pairs). ~/.claude/beyin moves to Ana/ with a junction,
// ~/.dispatch/memory/global.jsonl entities go to Ana/hafiza/. Old JSONL files stay where they are.
// CLI: node vault-migrate.cjs --vault <dir> [--workspace <dir>]... [--apply [--backup <dir>] | --rollback <manifest.json>] [--json]
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { renderEntity, sha256, COMPANION_FILES } = require('./vault.cjs');

const readJson = f => { try { return JSON.parse(fs.readFileSync(f, 'utf8')); } catch { return null; } };
const isLink = p => { try { return fs.lstatSync(p).isSymbolicLink(); } catch { return false; } };
const exists = p => { try { fs.lstatSync(p); return true; } catch { return false; } };
const listFiles = dir => { const out = []; const walk = (d, rel) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const r = rel ? `${rel}/${e.name}` : e.name; if (e.isDirectory()) walk(path.join(d, e.name), r); else if (e.isFile()) out.push(r); } }; try { walk(dir, ''); } catch {} return out; };
const fileSha = f => { try { return sha256(fs.readFileSync(f)); } catch { return null; } };
const safeName = s => String(s).replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '').trim() || 'proje';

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

// ── Plan ─────────────────────────────────────────────────────────────────
function plan({ vault, home = os.homedir(), globalDir = path.join(home, '.dispatch'), workspaces, companionDir = 'Ana' }) {
  if (!vault) throw new Error('Give the vault folder (--vault).');
  vault = path.resolve(vault);
  const steps = [], warnings = [], projects = [], used = new Set();
  const list = [...new Set((workspaces || readJson(path.join(globalDir, 'workspaces.json')) || []).map(w => path.resolve(String(w))))];
  const inside = (a, b) => (a + path.sep).toLowerCase().startsWith((b + path.sep).toLowerCase());
  for (const ws of list) {
    if (!exists(ws) || inside(ws, vault) || inside(vault, ws) || path.resolve(ws).toLowerCase() === path.resolve(home).toLowerCase()) { if (exists(ws)) warnings.push(`${ws}: skipped (home folder or overlaps the vault).`); continue; }
    const beyin = path.join(ws, 'beyin'), jsonl = path.join(ws, '.dispatch', 'memory', 'project.jsonl'), graph = entitiesOf(jsonl);
    const hasBeyin = exists(beyin) && !isLink(beyin) && fs.statSync(beyin).isDirectory();
    if (isLink(beyin)) warnings.push(`${ws}: beyin/ is already a link; left as it is.`);
    if (!hasBeyin && !graph.entities.length) continue;
    let name = safeName(path.basename(ws)), n = 2; while (used.has(name.toLowerCase())) name = `${safeName(path.basename(ws))} ${n++}`;
    used.add(name.toLowerCase());
    const target = path.join(vault, 'projeler', name), p = { workspace: ws, name, mode: null };
    if (hasBeyin) {
      if (gitTracks(ws, 'beyin')) {
        p.mode = 'repo'; // files stay in git; the vault links to them
        steps.push({ type: 'link', path: target, target: beyin, why: `${name}: git tracks beyin/, so the files stay in the repo and projeler/${name} links to it` });
        if (graph.entities.length) warnings.push(`${name}: memory notes will be written to ${path.join(beyin, 'hafiza')} inside the repo (untracked until you commit them).`);
      } else {
        p.mode = 'move';
        if (exists(target) && fs.readdirSync(target).length) { warnings.push(`${name}: ${target} already has files; beyin/ is not moved.`); p.mode = 'blocked'; }
        else steps.push({ type: 'move', from: beyin, to: target, files: listFiles(beyin).length, why: `${name}: beyin/ moves into the vault; a junction keeps the old path` }, { type: 'junction', path: beyin, target, why: `${name}: old beyin/ path and @beyin/ imports keep working` });
      }
    } else p.mode = 'memory-only';
    if (graph.entities.length) steps.push({ type: 'entities', from: jsonl, to: path.join(target, 'hafiza'), count: graph.entities.length, why: `${name}: ${graph.entities.length} Dispatch memory entries become notes` });
    steps.push({ type: 'setting', file: path.join(ws, '.dispatch', 'memory-project.json'), patch: { vaultProject: name }, why: `${name}: workspace bound to projeler/${name}` });
    projects.push(p);
  }
  const ana = path.join(vault, companionDir), claudeBeyin = path.join(home, '.claude', 'beyin');
  if (exists(claudeBeyin) && !isLink(claudeBeyin)) {
    const clash = COMPANION_FILES.filter(f => exists(path.join(ana, f)) && exists(path.join(claudeBeyin, f)));
    if (clash.length) warnings.push(`${ana} already has ${clash.join(', ')}; ~/.claude/beyin is not moved.`);
    else steps.unshift({ type: 'move', from: claudeBeyin, to: ana, files: listFiles(claudeBeyin).length, why: 'global brain (~/.claude/beyin) becomes the main companion folder' }, { type: 'junction', path: claudeBeyin, target: ana, why: '~/.claude/CLAUDE.md @imports keep working' });
  } else if (isLink(claudeBeyin)) warnings.push('~/.claude/beyin is already a link; left as it is.');
  const globalGraph = entitiesOf(path.join(globalDir, 'memory', 'global.jsonl'));
  if (globalGraph.entities.length) steps.push({ type: 'entities', from: path.join(globalDir, 'memory', 'global.jsonl'), to: path.join(ana, 'hafiza'), count: globalGraph.entities.length, why: `${globalGraph.entities.length} global Dispatch memory entries become notes in ${companionDir}/hafiza` });
  steps.push({ type: 'skeleton', vault, companionDir, why: 'missing vault folders and empty companion files are created' });
  steps.push({ type: 'setting', file: path.join(globalDir, 'memory-global.json'), patch: { vaultEnabled: true, vaultPath: vault, vaultCompanionDir: companionDir }, why: 'vault mode turned on' });
  return { vault, companionDir, created: new Date().toISOString(), projects, steps, warnings };
}

function describe(p) {
  const lines = [`Vault: ${p.vault}`, '', 'Projects:'];
  for (const x of p.projects) lines.push(`- ${x.name} (${x.workspace}): ${{ move: 'beyin/ moves into the vault, junction left behind', repo: 'beyin/ stays in git, the vault links to it', 'memory-only': 'only Dispatch memory entries', blocked: 'blocked, see warnings' }[x.mode]}`);
  lines.push('', 'Steps:', ...p.steps.map((s, i) => `${i + 1}. ${s.why}`));
  if (p.warnings.length) lines.push('', 'Warnings:', ...p.warnings.map(w => `- ${w}`));
  return lines.join('\n');
}

// ── Apply ────────────────────────────────────────────────────────────────
function moveDir(from, to) {
  fs.mkdirSync(path.dirname(to), { recursive: true });
  if (exists(to)) { if (fs.readdirSync(to).length) throw new Error(`${to} is not empty.`); fs.rmdirSync(to); }
  try { fs.renameSync(from, to); } catch (e) { if (e.code !== 'EXDEV') throw e; fs.cpSync(from, to, { recursive: true }); fs.rmSync(from, { recursive: true }); }
}
const link = (p, target) => { fs.mkdirSync(path.dirname(p), { recursive: true }); fs.symlinkSync(target, p, process.platform === 'win32' ? 'junction' : 'dir'); };
function apply(p, { backupDir, noLinks = false } = {}) {
  backupDir = path.resolve(backupDir || `${p.vault}-yedek-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')}`);
  if (exists(backupDir) && fs.readdirSync(backupDir).length) throw new Error(`Backup folder ${backupDir} is not empty.`);
  fs.mkdirSync(backupDir, { recursive: true });
  const manifest = { version: 1, vault: p.vault, backupDir, applied: new Date().toISOString(), ops: [] };
  const save = () => fs.writeFileSync(path.join(backupDir, 'manifest.json'), JSON.stringify(manifest, null, 2));
  let n = 0;
  const backup = (src, label) => { const dest = path.join(backupDir, `${String(++n).padStart(2, '0')}-${label.replace(/[^\w.-]+/g, '_')}`); fs.cpSync(src, dest, { recursive: true }); return dest; };
  // every source is copied before anything changes
  for (const s of p.steps) if (s.type === 'move') s.backup = backup(s.from, path.basename(path.dirname(s.from)) + '-' + path.basename(s.from));
  save();
  const write = (file, text) => { const had = exists(file); const op = { type: 'write', path: file, backup: had ? backup(file, path.basename(path.dirname(file)) + '-' + path.basename(file)) : null }; fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, text); op.sha = fileSha(file); manifest.ops.push(op); save(); };
  try {
    for (const s of p.steps) {
      if (s.type === 'move') { const files = Object.fromEntries(listFiles(s.from).map(f => [f, fileSha(path.join(s.from, f))])); moveDir(s.from, s.to); manifest.ops.push({ type: 'move', from: s.from, to: s.to, backup: s.backup, files }); }
      else if (s.type === 'link') { link(s.path, s.target); manifest.ops.push({ type: 'link', path: s.path, target: s.target }); }
      else if (s.type === 'junction') {
        try { if (noLinks) throw new Error('links off'); link(s.path, s.target); manifest.ops.push({ type: 'link', path: s.path, target: s.target }); }
        catch {
          // No junction possible: a pointer note in the old folder, and @beyin/ imports rewritten to the vault path.
          fs.mkdirSync(s.path, { recursive: true }); manifest.ops.push({ type: 'mkdir', path: s.path });
          write(path.join(s.path, 'TASINDI.md'), `# Taşındı\n\nBu klasörün dosyaları kasada: ${s.target}\n`);
          const ws = path.dirname(s.path), to = s.target.split(path.sep).join('/');
          for (const f of ['CLAUDE.md', 'AGENTS.md', 'GEMINI.md']) { const file = path.join(ws, f); let t; try { t = fs.readFileSync(file, 'utf8'); } catch { continue; } const n = t.replace(/@beyin\//g, `@${to}/`); if (n !== t) write(file, n); }
        }
      }
      else if (s.type === 'entities') {
        const g = entitiesOf(s.from), byFrom = new Map();
        for (const r of g.relations) byFrom.set(r.from, [...(byFrom.get(r.from) || []), { from: r.from, to: r.to, relationType: r.relationType }]);
        for (const e of g.entities) {
          const base = e.name.replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '').slice(0, 120) || 'entity';
          let file = path.join(s.to, `${base}.md`), k = 2; while (exists(file)) file = path.join(s.to, `${base}-${k++}.md`);
          write(file, renderEntity({ name: e.name, entityType: String(e.entityType || 'note'), observations: e.observations.map(String) }, { summary: e.summary || '', pinned: !!e.pinned, updatedAt: e.updatedAt || new Date().toISOString(), _meta: { migrated_from: s.from } }, byFrom.get(e.name) || []));
        }
      } else if (s.type === 'skeleton') {
        for (const d of [s.companionDir, 'projeler', 'knowledge/dersler', 'knowledge/kaliplar', 'knowledge/kavramlar', 'daily', 'gorevler', 'kisiler', 'gozlemler', 'Arsiv']) { const dir = path.join(s.vault, ...d.split('/')); if (!exists(dir)) { fs.mkdirSync(dir, { recursive: true }); manifest.ops.push({ type: 'mkdir', path: dir }); } }
        for (const f of COMPANION_FILES) { const file = path.join(s.vault, s.companionDir, f); if (!exists(file)) write(file, `# ${f.replace(/\.md$/, '')}\n`); }
        const idx = path.join(s.vault, 'knowledge', 'index.md'); if (!exists(idx)) write(idx, '# Bilgi dizini\n\nHer kavram ve ders için bir satır.\n');
      } else if (s.type === 'setting') write(s.file, JSON.stringify({ ...(readJson(s.file) || {}), ...s.patch }, null, 2));
      save();
    }
  } catch (e) { manifest.failed = String(e.message || e); save(); e.message = `${e.message} (manifest: ${path.join(backupDir, 'manifest.json')}; roll back with it)`; throw e; }
  manifest.done = true; save();
  return { manifest: path.join(backupDir, 'manifest.json'), ops: manifest.ops.length };
}

// ── Rollback ─────────────────────────────────────────────────────────────
// Reverse order. A file the migration wrote and someone changed since is moved to <vault>/Arsiv/geri-alma-<date>/
// instead of being removed; moved folders go back with every later edit in them.
function rollback(manifestFile) {
  const m = readJson(manifestFile); if (!m || !Array.isArray(m.ops)) throw new Error(`Not a migration manifest: ${manifestFile}`);
  const keepDir = path.join(m.vault, 'Arsiv', `geri-alma-${new Date().toISOString().slice(0, 10)}`), report = { restored: [], kept: [] };
  const keep = (file, why) => { const dest = path.join(keepDir, `${report.kept.length + 1}-${path.basename(file)}`); fs.mkdirSync(keepDir, { recursive: true }); fs.copyFileSync(file, dest); report.kept.push({ file, copy: dest, why }); };
  for (const op of [...m.ops].reverse()) {
    if (op.type === 'write') {
      const now = fileSha(op.path);
      if (now && now !== op.sha && exists(op.path)) keep(op.path, 'changed after the migration');
      if (op.backup) fs.copyFileSync(op.backup, op.path); else if (exists(op.path)) { fs.rmSync(op.path); try { if (!fs.readdirSync(path.dirname(op.path)).length) fs.rmdirSync(path.dirname(op.path)); } catch {} }
      report.restored.push(op.path);
    } else if (op.type === 'link') {
      if (isLink(op.path)) { try { fs.unlinkSync(op.path); } catch { fs.rmdirSync(op.path); } report.restored.push(op.path); }
    } else if (op.type === 'move') {
      if (exists(op.from)) throw new Error(`${op.from} exists again; move it aside and run rollback again.`);
      moveDir(op.to, op.from); report.restored.push(op.from);
    } else if (op.type === 'mkdir') { try { if (!fs.readdirSync(op.path).length) fs.rmdirSync(op.path); } catch {} }
  }
  m.rolledBack = new Date().toISOString(); fs.writeFileSync(manifestFile, JSON.stringify(m, null, 2));
  return report;
}

module.exports = { plan, describe, apply, rollback };

if (require.main === module) {
  const argv = process.argv.slice(2), get = k => { const i = argv.indexOf(k); return i >= 0 ? argv[i + 1] : undefined; };
  const all = k => argv.flatMap((a, i) => a === k ? [argv[i + 1]] : []);
  try {
    if (argv.includes('--rollback')) { console.log(JSON.stringify(rollback(path.resolve(get('--rollback'))), null, 2)); process.exit(0); }
    const p = plan({ vault: get('--vault'), home: get('--home') || os.homedir(), globalDir: get('--global-dir'), workspaces: all('--workspace').length ? all('--workspace') : undefined, companionDir: get('--companion') || 'Ana' });
    if (!argv.includes('--apply')) { console.log(argv.includes('--json') ? JSON.stringify(p, null, 2) : `${describe(p)}\n\nDry run: nothing was changed. Add --apply to do it.`); process.exit(0); }
    const r = apply(p, { backupDir: get('--backup') });
    console.log(`${describe(p)}\n\nDone. Backup and manifest: ${r.manifest}\nUndo with: node ${path.basename(__filename)} --rollback "${r.manifest}"`);
  } catch (e) { console.error(String(e.message || e)); process.exit(1); }
}
