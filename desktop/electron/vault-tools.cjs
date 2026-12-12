// Vault operations behind the boss's memory_* tools in vault mode: notes, the Last-Session card, outcome
// records (receipts), recap, tasks, lessons, observations, and the read-only triage and audit reports.
// Adapted from avenoxai/avenoxbeyin (MIT): receipt, recap, task revisions, learn, observation, triage,
// audit and companion-compact; no code taken. Approval goes through Dispatch's own suggestion popup
// instead of avenox's confirm codes and ledgers.
const fs = require('node:fs');
const path = require('node:path');
const { parseNote, frontmatter, terms, fold, sha256 } = require('./vault.cjs');

const LIMITS = { 'Last-Session.md': 3000, 'Threads.md': 8000 };
const pad = n => String(n).padStart(2, '0');
const stamp = (d = new Date()) => ({ day: `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`, time: `${pad(d.getHours())}:${pad(d.getMinutes())}` });
const slug = s => fold(s).replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 60) || 'not';
const req = (v, what) => { if (!String(v ?? '').trim()) throw new Error(`${what} is required.`); return String(v).trim(); };
const folderFor = (vault, where, project) => { if (where === 'global') return vault.companionDir; if (!String(project || '').trim()) throw new Error('This workspace is not mapped to a vault project yet; use where: global, or map it in Settings > Vault.'); return vault.projectDir(project); };
const daysAgo = n => stamp(new Date(Date.now() - n * 86400000)).day;
const dateIn = s => (String(s || '').match(/\d{4}-\d{2}-\d{2}/) || [])[0] || '';

// Notes
const noteCreate = (vault, a) => vault.create(req(a.path, 'path'), a.content != null ? { content: String(a.content) } : { meta: a.meta || {}, body: String(a.body || '') });
const noteEdit = (vault, a) => vault.edit({ path: req(a.path, 'path'), expected_sha256: a.expected_sha256 ?? null, edits: a.edits, content: a.content });

// Last-Session: one card per session at the top, rewritten in place; other sessions' cards are never touched.
async function sessionCard(vault, a, ctx) {
  const body = req(a.body, 'body'), label = req(a.label, 'label').replace(/[·\n]/g, ' ').slice(0, 60);
  const sid = String(a.session || ctx.session || '').replace(/\W/g, '').slice(0, 8) || 'boss';
  const rel = `${folderFor(vault, a.where, ctx.project)}/Last-Session.md`;
  const { day, time } = stamp();
  const card = `## ${day} ${time} · ${label} · ${sid}\n${body.trim()}\n`;
  vault.checkSecrets(body);
  // read and write under one vault lock: the card is merged into the file as it is at that moment
  return vault.transaction(({ read, edit }) => {
  const cur = read(rel);
  if (!cur.exists) return edit({ path: rel, expected_sha256: null, content: `# Last-Session\n\n${card}` });
  const text = cur.content.replace(/\r\n/g, '\n');
  const lines = text.split('\n');
  const mine = lines.findIndex(l => /^## /.test(l) && l.trimEnd().endsWith(`· ${sid}`));
  let next;
  if (mine >= 0) { let end = lines.findIndex((l, i) => i > mine && /^## /.test(l)); if (end < 0) end = lines.length; next = [...lines.slice(0, mine), ...card.trimEnd().split('\n'), '', ...lines.slice(end)].join('\n'); }
  else { const first = lines.findIndex(l => /^## /.test(l)); next = first < 0 ? `${text.trimEnd()}\n\n${card}` : [...lines.slice(0, first), ...card.trimEnd().split('\n'), '', ...lines.slice(first)].join('\n'); }
  if (cur.content.includes('\r\n')) next = next.replace(/\n/g, '\r\n');
  const out = edit({ path: rel, expected_sha256: cur.sha256, content: next });
  const size = next.length, limit = LIMITS['Last-Session.md'];
  return size > limit ? { ...out, warning: `${rel} is ${size} characters, over its ${limit} limit. Run memory_compact on it.` } : out;
  });
}

// Receipts: the outcome of a piece of work, in the day's file daily/YYYY-MM-DD.md. The same event_id with the
// same content is a no-op; the same event_id with other content is a conflict.
function receiptsIn(text, file) {
  const out = [], parts = text.replace(/\r\n/g, '\n').split(/\n(?=## )/);
  for (const p of parts) {
    const m = p.match(/^## (\d{2}:\d{2})(?: · ([^\n]*))?\n<!-- receipt:([0-9a-f]+):([0-9a-f]+) -->\n([\s\S]*)$/);
    if (!m) continue;
    const body = m[5].trim(), refs = (body.match(/^Kaynaklar: (.*)$/m) || [])[1];
    out.push({ time: m[1], project: (m[2] || '').trim(), id: m[3], hash: m[4], summary: body.replace(/\n?Kaynaklar: .*$/m, '').trim(), refs: refs ? [...refs.matchAll(/\[\[([^\]]+)\]\]/g)].map(x => x[1]) : [], path: file });
  }
  return out;
}
const dailyFiles = vault => { try { return fs.readdirSync(vault.abs('daily')).filter(f => /^\d{4}-\d{2}-\d{2}\.md$/.test(f)).sort(); } catch { return []; } };
async function receipt(vault, a, ctx) {
  const summary = req(a.summary, 'summary'), refs = [...new Set((a.refs || []).map(String))];
  for (const r of refs) if (!vault.read(r).exists) throw new Error(`Reference "${r}" is not a note in the vault.`);
  vault.checkSecrets(summary);
  const id = sha256(String(a.event_id || `${ctx.session}:${summary}`)).slice(0, 16), hash = sha256(JSON.stringify([summary, refs])).slice(0, 12);
  // the duplicate check and the append run under one vault lock, so two approvals cannot both add it
  return vault.transaction(({ read, edit }) => {
  for (const f of dailyFiles(vault).slice(-62)) {
    const hit = receiptsIn(read(`daily/${f}`).content || '', `daily/${f}`).find(x => x.id === id);
    if (hit) { if (hit.hash === hash) return { status: 'unchanged', path: hit.path }; throw new Error('Conflict: this event_id was already recorded with other content. Use a new event_id for a new outcome.'); }
  }
  const { day, time } = stamp(), rel = `daily/${day}.md`;
  const project = String(a.project || ctx.project || '').replace(/\n/g, ' ');
  const section = `## ${time}${project ? ` · ${project}` : ''}\n<!-- receipt:${id}:${hash} -->\n${summary}\n${refs.length ? `Kaynaklar: ${refs.map(r => `[[${r.replace(/\.md$/i, '')}]]`).join(', ')}\n` : ''}`;
  const cur = read(rel);
  if (!cur.exists) return { ...edit({ path: rel, expected_sha256: null, content: `${frontmatter({ kind: 'daily', date: day })}# ${day}\n\n${section}` }), id };
  return { ...edit({ path: rel, expected_sha256: cur.sha256, content: `${cur.content.replace(/\s*$/, '')}\n\n${section}` }), id };
  });
}
// "What did we do lately": receipts of the last N days (newest first) and open tasks. Agent-written claims, not verified facts.
function recap(vault, a = {}) {
  const days = Math.max(1, Math.min(366, Number(a.days) || 7)), from = daysAgo(days - 1), want = a.project ? fold(a.project) : null;
  const items = dailyFiles(vault).filter(f => f.slice(0, 10) >= from).reverse()
    .flatMap(f => receiptsIn(vault.read(`daily/${f}`).content || '', `daily/${f}`).reverse().map(r => ({ day: f.slice(0, 10), ...r })))
    .filter(r => !want || fold(r.project) === want).slice(0, Math.max(1, Math.min(100, Number(a.limit) || 20)))
    .map(({ id, hash, ...r }) => r);
  const tasks = vault.notes().filter(n => n.kind === 'task' && ['inbox', 'active', 'waiting', 'blocked'].includes(String(n.meta.status)) && (!want || fold(n.project) === want))
    .slice(0, 15).map(n => ({ path: n.path, title: n.meta.title || n.title, status: n.meta.status, due_at: n.meta.due_at || undefined }));
  return { days, outcomes: items, openTasks: tasks, note: 'Outcomes are what agents recorded, not independently verified.' };
}

// Tasks: gorevler/<id>.md, JSON frontmatter with a revision; an update must name the revision it read.
const TASK_KEYS = ['title', 'status', 'due_at', 'project', 'owner', 'next_action', 'review_at'];
const STATUSES = ['inbox', 'active', 'waiting', 'blocked', 'done', 'cancelled'];
async function task(vault, a, ctx) {
  if (a.action === 'create') {
    const title = req(a.title, 'title'), status = a.status || 'inbox';
    if (!STATUSES.includes(status)) throw new Error(`status must be one of ${STATUSES.join(', ')}.`);
    const id = `${slug(title)}-${Date.now().toString(36).slice(-4)}`;
    const meta = { id, title, kind: 'task', revision: 1, status, owner: a.owner || 'boss', project: a.project || ctx.project || '', visibility: 'internal', created_at: new Date().toISOString(), ...(a.due_at ? { due_at: a.due_at } : {}) };
    return { ...(await vault.create(`gorevler/${id}.md`, { meta, body: `# ${title}\n\n${String(a.body || '').trim()}\n` })), id, revision: 1 };
  }
  if (a.action !== 'update') throw new Error('action is create or update.');
  const n = vault.notes().find(x => x.kind === 'task' && String(x.meta.id) === String(a.id));
  if (!n) throw new Error(`No task with id "${a.id}".`);
  const cur = vault.read(n.path), { meta, body } = parseNote(cur.content);
  if (Number(a.expected_revision) !== Number(meta.revision)) throw new Error(`Conflict: the task is at revision ${meta.revision}, you read ${a.expected_revision}. Read it again.`);
  const changes = a.changes || {};
  for (const k of Object.keys(changes)) if (!TASK_KEYS.includes(k)) throw new Error(`Cannot change "${k}" on a task. Allowed: ${TASK_KEYS.join(', ')}.`);
  if (changes.status && !STATUSES.includes(changes.status)) throw new Error(`status must be one of ${STATUSES.join(', ')}.`);
  const next = { ...meta, ...changes, revision: Number(meta.revision) + 1, updated_at: new Date().toISOString() };
  return { ...(await vault.edit({ path: n.path, expected_sha256: cur.sha256, content: frontmatter(next) + body })), id: meta.id, revision: next.revision };
}

// Lessons and patterns: knowledge/dersler/ or knowledge/kaliplar/, shown to every other project at start.
async function learn(vault, a, ctx) {
  const title = req(a.title, 'title'), kind = a.kind === 'pattern' ? 'pattern' : 'lesson', summary = req(a.summary, 'summary').replace(/\n/g, ' ').slice(0, 200);
  const rel = `knowledge/${kind === 'pattern' ? 'kaliplar' : 'dersler'}/${slug(title)}.md`;
  return vault.create(rel, { meta: { kind, summary, project: a.project === '' ? '' : (a.project || ctx.project || ''), created: stamp().day, visibility: 'internal' }, body: `# ${title}\n\n${String(a.body || summary).trim()}\n` });
}
// An observation about the user (tendency, reaction, correction) is written only after the user approves it.
async function observation(vault, a) {
  const text = req(a.text, 'text').slice(0, 300), quote = String(a.quote || '').slice(0, 500), type = ['tendency', 'reaction', 'correction'].includes(a.type) ? a.type : 'tendency';
  const id = `o-${sha256(text + quote).slice(0, 12)}`;
  return vault.create(`gozlemler/${id}.md`, { meta: { kind: 'inference', observation: type, validity: 'current', approved_at: new Date().toISOString(), visibility: 'internal' }, body: `# ${text}\n\n${quote ? `> ${quote.replace(/\n/g, '\n> ')}\n` : ''}` });
}

// Triage (read-only): notes due for review, stale tasks and threads, companion files over their limits, and the
// quick notes still waiting in the inbox (unticked "Gelen kutusu" lines in daily/, vault-capture.cjs).
function triage(vault, a = {}, ctx = {}) {
  const staleDays = Math.max(1, Number(a.stale_days) || 14), today = stamp().day, cutoff = daysAgo(staleDays), notes = vault.notes();
  const review = notes.filter(n => dateIn(n.meta.review_at) && dateIn(n.meta.review_at) <= today).sort((x, y) => dateIn(x.meta.review_at).localeCompare(dateIn(y.meta.review_at))).slice(0, 20).map(n => ({ path: n.path, review_at: dateIn(n.meta.review_at) }));
  const tasks = notes.filter(n => n.kind === 'task' && ['active', 'waiting', 'blocked', 'inbox'].includes(String(n.meta.status))).map(n => ({ path: n.path, status: n.meta.status, last: dateIn(n.meta.updated_at || n.meta.created_at) })).filter(t => !t.last || t.last < cutoff).slice(0, 20);
  const threads = [], oversize = [];
  for (const dir of [vault.companionDir, ...vault.projects().map(p => vault.projectDir(p))]) {
    for (const [file, limit] of Object.entries(LIMITS)) { const r = vault.read(`${dir}/${file}`); if (r.exists && r.content.length > limit) oversize.push({ path: `${dir}/${file}`, chars: r.content.length, limit }); }
    const t = vault.read(`${dir}/Threads.md`); if (!t.exists) continue;
    const active = (t.content.match(/(^|\n)##\s+(Active|Open|Aktif|Açık|Acik)[^\n]*\n([\s\S]*?)(?=\n##\s|$)/i) || [])[3] || '';
    for (const topic of active.split(/\n(?=### )/).filter(x => /^### /.test(x))) {
      const last = (topic.match(/\d{4}-\d{2}-\d{2}/g) || []).sort().pop() || '';
      if (!last || last < cutoff) threads.push({ path: `${dir}/Threads.md`, topic: topic.split('\n')[0].replace(/^###\s+/, ''), last: last || null });
    }
  }
  const waiting = require('./vault-capture.cjs').pending(vault, { days: Math.max(1, Math.min(366, Number(a.inbox_days) || 30)), limit: 500 });
  const inbox = waiting.slice(0, 20).map(x => ({ path: x.path, line: x.line, day: x.day, time: x.time, ...(x.project ? { project: x.project } : {}), text: x.text.length > 200 ? x.text.slice(0, 200) + '…' : x.text, id: x.id }));
  return { staleDays, review, staleTasks: tasks, staleThreads: threads.slice(0, 20), oversize, inbox, inboxTotal: waiting.length, note: 'Read-only. Dates come from the notes, never from file times. Inbox items are quick notes to sort: move what matters into a note, then tick the line ("- [ ]" to "- [x]") with memory_note_edit.' };
}
// Audit (read-only): pairs of notes that say much the same thing (containment overlap of their word stems).
function audit(vault, a = {}) {
  const threshold = Math.max(0.3, Math.min(1, Number(a.threshold) || 0.6)), minShared = Math.max(2, Number(a.min_shared) || 5);
  const docs = vault.notes().filter(n => !/^daily\//.test(n.path)).map(n => { let t = ''; try { t = parseNote(fs.readFileSync(vault.abs(n.path), 'utf8')).body; } catch {} return { path: n.path, set: new Set(terms(t)) }; }).filter(d => d.set.size >= minShared);
  const byTerm = new Map(); docs.forEach((d, i) => { for (const t of d.set) byTerm.set(t, [...(byTerm.get(t) || []), i]); });
  const shared = new Map();
  for (const list of byTerm.values()) if (list.length <= 50) for (let x = 0; x < list.length; x++) for (let y = x + 1; y < list.length; y++) { const k = `${list[x]}:${list[y]}`; shared.set(k, (shared.get(k) || 0) + 1); }
  const pairs = [];
  for (const [k, n] of shared) {
    if (n < minShared) continue;
    const [i, j] = k.split(':').map(Number), overlap = n / Math.min(docs[i].set.size, docs[j].set.size);
    if (overlap >= threshold) pairs.push({ a: docs[i].path, b: docs[j].path, overlap: Math.round(overlap * 100) / 100, shared: n });
  }
  pairs.sort((x, y) => y.overlap - x.overlap || y.shared - x.shared);
  return { threshold, nearDuplicates: pairs.slice(0, Math.max(1, Math.min(100, Number(a.limit) || 20))), total: pairs.length, note: 'Advisory only; nothing is changed. Merge or retire notes yourself, or ask the user.' };
}

// Compact: moves old Last-Session cards (and closed Threads topics) verbatim to <folder>/Arsiv/<File>-YYYY-MM.md
// until the live file fits its limit. The newest card and every open thread stay. Nothing is summarised or deleted.
// Applied under one vault lock: the archive and the live file are written together, against the file the
// suggestion was made for (ctx.expect: path -> sha256); a section already in the archive is not added twice.
const compactTarget = (vault, a, ctx) => `${folderFor(vault, a.where, ctx.project)}/${/thread/i.test(String(a.file)) ? 'Threads.md' : 'Last-Session.md'}`;
function compactPlan(cur, rel, name, dir) {
  const limit = LIMITS[name], text = cur.content.replace(/\r\n/g, '\n');
  if (text.length <= limit) return { status: 'unchanged', path: rel, chars: text.length, limit };
  const parts = text.split(/\n(?=## )/), keep = [...parts], moved = [];
  const closed = i => /^##\s+(Önceki|Onceki|Previous|Kapanan|Kapalı|Kapali|Closed)/i.test(keep[i]);
  const size = () => keep.join('\n').length;
  // closed or previous sections first, then the oldest dated cards from the end; the first card always stays
  for (let i = keep.length - 1; i > 0 && size() > limit; i--) if (closed(i)) moved.unshift(...keep.splice(i, 1));
  if (name === 'Last-Session.md') { const firstCard = keep.findIndex(p => /^## /.test(p)); for (let i = keep.length - 1; i > firstCard && size() > limit; i--) if (/^## /.test(keep[i])) moved.unshift(...keep.splice(i, 1)); }
  const month = stamp().day.slice(0, 7), archive = `${dir}/Arsiv/${name.replace(/\.md$/, '')}-${month}.md`;
  return { status: 'plan', path: rel, archive, keep, movedText: moved, moved: moved.map(p => p.split('\n')[0]), charsBefore: text.length, charsAfter: size() + 60, limit, needsRewrite: size() > limit };
}
const publicPlan = ({ keep, movedText, ...p }) => p;
async function compact(vault, a, ctx) {
  const name = /thread/i.test(String(a.file)) ? 'Threads.md' : 'Last-Session.md', dir = folderFor(vault, a.where, ctx.project), rel = compactTarget(vault, a, ctx);
  if (a.dry_run !== false) { const cur = vault.read(rel); if (!cur.exists) throw new Error(`${rel} does not exist.`); return publicPlan(compactPlan(cur, rel, name, dir)); }
  return vault.transaction(({ read, edit }) => {
    const cur = read(rel); if (!cur.exists) throw new Error(`${rel} does not exist.`);
    if (ctx.expect && !(rel in ctx.expect)) throw new Error(`Conflict: this compaction was suggested for ${Object.keys(ctx.expect).join(', ')}, not ${rel}; nothing was moved. Skip it.`);
    if (ctx.expect && ctx.expect[rel] !== cur.sha256) throw new Error(`Conflict: ${rel} changed after this compaction was suggested; nothing was moved. Skip it and let the boss suggest it again.`);
    const plan = compactPlan(cur, rel, name, dir);
    if (plan.status !== 'plan' || !plan.movedText.length) return publicPlan(plan);
    const pointer = `Arşivlenen metin: \`${plan.archive}\``;
    const live = plan.keep.join('\n').replace(/\s*$/, '\n') + (plan.keep.join('\n').includes(pointer) ? '' : `\n${pointer}\n`);
    const arc = read(plan.archive), had = (arc.content || '').replace(/\r\n/g, '\n');
    const add = plan.movedText.filter(p => !had.includes(p.trim())).join('\n').trim();
    if (add) edit({ path: plan.archive, expected_sha256: arc.exists ? arc.sha256 : null, content: arc.exists ? `${arc.content.replace(/\s*$/, '')}\n\n${add}\n` : `${frontmatter({ visibility: 'private', kind: 'archive', source: rel })}${add}\n` });
    const out = edit({ path: rel, expected_sha256: cur.sha256, content: cur.content.includes('\r\n') ? live.replace(/\n/g, '\r\n') : live });
    return { ...out, ...publicPlan(plan) };
  });
}

module.exports = { compactTarget, noteCreate, noteEdit, sessionCard, receipt, receiptsIn, recap, task, learn, observation, triage, audit, compact, stamp, slug, LIMITS };
