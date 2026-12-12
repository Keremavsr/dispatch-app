// Opening memory for the boss in vault mode (L0): the main companion folder, the bound project's files and
// lessons from other projects, each within a budget.
// Adapted from avenoxai/avenoxbeyin (MIT), companion opening; no code taken. Kept from there: per-category
// floors (rules .40, last session .15, threads .12, core .08), only the newest Last-Session card, only the
// active Threads section, only the newest Journal entry, rules clipped by dropping reasons first and then
// head and tail at item boundaries (never half a rule), "[kapsam: x]" rules only in project x.
// Every clip names the file to read in full.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { parseNote, fold, hiddenMeta } = require('./vault.cjs');

const WEIGHTS = { rules: 0.40, card: 0.15, threads: 0.12, core: 0.08, journal: 0.06, notes: 0.06 };
const strip = text => parseNote(text).body.replace(/^\s+|\s+$/g, '');
// Blocks: a list item with its continuation lines, a heading, or a paragraph line.
function blocks(text) {
  const out = [], item = l => /^([-*+]|\d+[.)])\s/.test(l);
  for (const line of text.split(/\r?\n/)) {
    if (out.length && /^\s+\S/.test(line) && item(out[out.length - 1])) out[out.length - 1] += '\n' + line;
    else out.push(line);
  }
  return out;
}

// [kapsam: a, b] or [scope: a] on a list item keeps it only in those projects; genel/global/all/herkes everywhere.
function filterScoped(text, project) {
  if (!project) return text;
  const want = fold(project);
  return blocks(text).filter(b => {
    if (!/^([-*+]|\d+[.)])\s/.test(b)) return true;
    const m = b.match(/\[(?:kapsam|scope)\s*:\s*([^\]]+)\]/i);
    if (!m) return true;
    const names = m[1].split(',').map(s => fold(s.trim()));
    return names.some(n => n === want || ['genel', 'global', 'all', 'herkes'].includes(n));
  }).join('\n');
}
// The newest session card: the first "## " section that is not the previous-sessions list.
function topCard(text) {
  const parts = text.split(/\r?\n(?=## )/);
  const card = parts.find(p => /^## /.test(p) && !/^##\s+(Önceki|Onceki|Previous)/i.test(p));
  return (card || (parts.length === 1 ? text : '')).trim();
}
function activeThreads(text) {
  const m = text.match(/(^|\n)##\s+(Active|Open|Aktif|Açık|Acik)[^\n]*\n([\s\S]*?)(?=\n##\s|$)/i);
  return (m ? m[3] : text).trim();
}
function newestJournal(text) {
  const parts = text.split(/\r?\n(?=## )/).filter(p => /^## /.test(p));
  if (!parts.length) return text.trim();
  const dated = parts.map((p, i) => ({ p, i, d: (p.match(/^##[^\n]*?(\d{4}-\d{2}-\d{2})/) || [])[1] || '' }));
  if (dated.some(x => x.d)) return dated.filter(x => x.d).sort((a, b) => b.d.localeCompare(a.d) || a.i - b.i)[0].p.trim();
  return parts[parts.length - 1].trim();
}
// Clip to n characters: rules lose their reasons first; then head and tail whole blocks with a marker.
function clip(text, n, file, kind) {
  if (text.length <= n) return text;
  if (kind === 'rules') { const lean = text.replace(/\s*\*\*(neden|why):\*\*[^\n]*/gi, ''); if (lean.length <= n) return lean; text = lean; }
  const marker = skipped => `[clipped: ${skipped} characters left out; read ${file}]`;
  const list = blocks(text), head = [], tail = [];
  let room = Math.max(0, n - marker(text.length).length - 2), i = 0, j = list.length - 1;
  if (kind === 'card') { // the newest card keeps its start
    while (i <= j && list[i].length + 1 <= room) { room -= list[i].length + 1; head.push(list[i++]); }
  } else {
    let headRoom = Math.floor(room * 2 / 3);
    while (i <= j && list[i].length + 1 <= headRoom) { headRoom -= list[i].length + 1; room -= list[i].length + 1; head.push(list[i++]); }
    while (j >= i && list[j].length + 1 <= room) { room -= list[j].length + 1; tail.unshift(list[j--]); }
  }
  const kept = head.concat(tail).join('\n').length;
  return [...head, marker(Math.max(0, text.length - kept)), ...tail].join('\n');
}
// Water-filling: every source gets min(its length, weight * t), t chosen so the total fits the budget.
function allocate(items, budget) {
  const total = items.reduce((a, x) => a + x.text.length, 0);
  if (total <= budget) return items.map(x => x.text.length);
  let lo = 0, hi = budget * 10;
  const used = t => items.reduce((a, x) => a + Math.min(x.text.length, Math.floor(x.w * t)), 0);
  for (let k = 0; k < 40; k++) { const mid = (lo + hi) / 2; if (used(mid) > budget) hi = mid; else lo = mid; }
  return items.map(x => Math.min(x.text.length, Math.floor(x.w * lo)));
}

// Files Claude Code already loads through CLAUDE.md @imports (followed up to 4 levels), as real paths,
// so a vault file reached through a junction (~/.claude/beyin -> vault Ana/) is still recognised.
function claudeImports(files, home = os.homedir()) {
  const out = new Set(), seen = new Set();
  const real = p => { try { return fs.realpathSync(p).toLowerCase(); } catch { return null; } };
  const visit = (file, depth) => {
    const r = real(file); if (!r || seen.has(r) || depth > 4) return; seen.add(r);
    let text = ''; try { text = fs.readFileSync(file, 'utf8'); } catch { return; }
    let fence = false;
    for (const line of text.split(/\r?\n/)) {
      if (/^\s*(```|~~~)/.test(line)) fence = !fence;
      if (fence) continue;
      for (const m of line.matchAll(/(?:^|\s)@(~[\\/][^\s`]+|[A-Za-z]:[\\/][^\s`]+|\.{0,2}[\\/]?[\w.-][^\s`]*\.md)/g)) {
        const raw = m[1].replace(/[),.;]+$/, '');
        const p = raw.startsWith('~') ? path.join(home, raw.slice(2)) : path.isAbsolute(raw) ? raw : path.resolve(path.dirname(file), raw);
        const rp = real(p); if (rp) { out.add(rp); visit(p, depth + 1); }
      }
    }
  };
  for (const f of files) visit(f, 0);
  return out;
}

const LESSON = n => /^(lesson|pattern|ders|kalip|kalıp)$/i.test(n.kind) || /^knowledge\/(dersler|kaliplar)\//i.test(n.path);
// The L0 text. alreadyLoaded: real paths (lowercase) the provider loads by itself.
function build(vault, { project, budgetTokens = 3000, sharedBudgetTokens = 400, alreadyLoaded = new Set() } = {}) {
  const ana = vault.companionDir, proj = project ? vault.projectDir(project) : null;
  const srcs = [
    [`${ana}/Core.md`, 'core', strip], [`${ana}/Kurallar.md`, 'rules', t => filterScoped(strip(t), project)], [`${ana}/Last-Session.md`, 'card', t => topCard(strip(t))],
    [`${ana}/Threads.md`, 'threads', t => activeThreads(strip(t))], [`${ana}/Journal.md`, 'journal', t => newestJournal(strip(t))],
    ...(proj ? [[`${proj}/Core.md`, 'core', strip], [`${proj}/Kurallar.md`, 'rules', t => filterScoped(strip(t), project)], [`${proj}/Last-Session.md`, 'card', t => topCard(strip(t))], [`${proj}/Threads.md`, 'threads', t => activeThreads(strip(t))]] : []),
  ];
  const items = [], loaded = [];
  for (const [rel, kind, view] of srcs) {
    let file; try { file = vault.abs(rel); } catch { continue; }
    let raw; try { raw = fs.readFileSync(file, 'utf8'); } catch { continue; }
    if (hiddenMeta(parseNote(raw).meta)) continue; // private, rejected or retired: never in the prompt, like search
    let real = file; try { real = fs.realpathSync(file); } catch {}
    if (alreadyLoaded.has(real.toLowerCase())) { loaded.push(rel); continue; }
    const text = view(raw);
    if (text) items.push({ rel, file, kind, text, w: WEIGHTS[kind] || WEIGHTS.notes });
  }
  const budget = Math.max(0, Math.round(budgetTokens * 4));
  const header = `\n## Dispatch vault\nVault: ${vault.root}${project ? ` · project: ${project}` : ''}. Below: the opening part of the main notes; memory_search and memory_open read the rest.${loaded.length ? ` Already loaded from CLAUDE.md, not repeated: ${loaded.join(', ')}.` : ''}\n`;
  const sizes = allocate(items, Math.max(0, budget - header.length - items.reduce((a, x) => a + x.rel.length + 6, 0)));
  let body = '';
  items.forEach((x, i) => { if (sizes[i] > 40 || x.text.length <= sizes[i]) body += `\n### ${x.rel}\n${clip(x.text, sizes[i], x.file, x.kind)}\n`; else body += `\n### ${x.rel}\n[left out for the budget; read ${x.file}]\n`; });
  let text = items.length || loaded.length ? header + body : '';
  // Lessons and patterns from other projects (and project-free knowledge), pinned first, then newest.
  let shared = { shown: 0, total: 0 };
  if (sharedBudgetTokens > 0) {
    const list = vault.notes().filter(n => LESSON(n) && (!project || fold(n.project) !== fold(project)));
    const ordered = [...list.filter(n => n.meta.pinned), ...list.filter(n => !n.meta.pinned).sort((a, b) => String(b.updated).localeCompare(String(a.updated)))];
    let lines = '', shown = 0;
    for (const n of ordered) {
      const kind = n.kind || (/kaliplar\//i.test(n.path) ? 'pattern' : 'lesson');
      let summary = String(n.meta.summary || '');
      if (!summary) { try { summary = (strip(fs.readFileSync(vault.abs(n.path), 'utf8')).split(/\r?\n/).find(l => l.trim() && !/^#/.test(l)) || '').replace(/^[-*]\s+/, '').trim(); } catch {} }
      const entry = `- ${n.title} [${kind}, ${n.project || n.meta.project || 'global'}]: ${summary.slice(0, 200)}\n`;
      if ((lines + entry).length > sharedBudgetTokens * 4) continue;
      lines += entry; shown++;
    }
    if (list.length) { const left = list.length - shown; text += `\n## Lessons from other projects\n${lines}${left ? `${left} more; memory_search finds them.\n` : ''}`; }
    shared = { shown, total: list.length };
  }
  return { text, tokens: Math.ceil(text.length / 4), files: items.map(x => x.rel), loaded, shared };
}

module.exports = { build, claudeImports, filterScoped, topCard, activeThreads, newestJournal, clip, allocate, blocks };
