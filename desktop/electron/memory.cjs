// Dispatch boss memory: two knowledge graphs (project + global) over memory-graph.cjs,
// settings, tiered reads and an activity log.
// Tiers (idea from OpenViking's L0/L1/L2 context, no code taken; no extra LLM calls):
//   L0 = entity name + one-line summary, injected into the boss prompt within a token budget
//   L1 = memory_search: ranked entities with summary and only the matching observations
//   L2 = memory_open: full entities with every observation and their relations
// Vault mode (off by default): one Markdown folder holds the memory of every project (vault.cjs,
// vault-context.cjs). With it off, everything here behaves exactly as before it existed.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { KnowledgeGraphManager, withFileLock } = require('./memory-graph.cjs');

const SCOPES = ['project', 'global'];
const GLOBAL_DEFAULTS = { globalEnabled: true, autoInject: true, bossCanWrite: true, askBeforeSave: true, budgetTokens: 1200, disableProviderMemory: true, vaultEnabled: false, vaultPath: '', vaultCompanionDir: 'Ana', vaultBudgetTokens: 3000, sharedBudgetTokens: 400, secretFilter: true, vaultLastManifest: '' };
const PROJECT_DEFAULTS = { projectEnabled: true, includeGlobal: true, vaultProject: '', instructionBlock: false };
const clampTokens = v => Math.max(0, Math.min(20000, Math.round(Number(v) || 0)));
const tokens = text => Math.ceil(String(text || '').length / 4);
const words = s => String(s || '').toLowerCase().match(/[\p{L}\p{N}_]+/gu) || [];
const readJson = f => { try { const v = JSON.parse(fs.readFileSync(f, 'utf8')); return v && typeof v === 'object' ? v : {}; } catch { return {}; } };

function create({ globalDir, projectDir, log, watchVault = false, session: sessionId }) {
  const dirs = { global: path.join(globalDir, 'memory'), project: path.join(projectDir, 'memory') };
  // Distinct names, so the two scopes never share a file even when the workspace is the home folder.
  const files = { global: path.join(dirs.global, 'global.jsonl'), project: path.join(dirs.project, 'project.jsonl') };
  const settingsFiles = { global: path.join(globalDir, 'memory-global.json'), project: path.join(projectDir, 'memory-project.json') };
  const settings = () => ({ ...GLOBAL_DEFAULTS, ...readJson(settingsFiles.global), ...PROJECT_DEFAULTS, ...readJson(settingsFiles.project) });
  // Vault mode is read once per store; the boss's memory server lives for one session.
  const here = path.dirname(projectDir), first = settings();
  const vault = first.vaultEnabled && first.vaultPath ? require('./vault.cjs').open({ root: first.vaultPath, stateDir: globalDir, companionDir: first.vaultCompanionDir || 'Ana', secretFilter: first.secretFilter !== false, watch: watchVault }) : null;
  // A workspace uses a vault project only when it is mapped to one (Settings > Vault, or the migration). An unmapped
  // workspace has no project memory: nothing falls back to a folder of the same name that may belong to someone else.
  const vaultProject = () => String(settings().vaultProject || '').trim();
  const unmapped = () => new Error('This workspace is not mapped to a vault project yet. Map it in Dispatch: Settings > Vault > This workspace in the vault.');
  const projectGraph = () => { if (!vaultProject()) throw unmapped(); return vault.graph(vault.projectDir(vaultProject())); };
  const graphs = vault ? { global: vault.graph(vault.companionDir), get project() { return projectGraph(); } } : { global: new KnowledgeGraphManager(files.global), project: new KnowledgeGraphManager(files.project) };
  function saveSettings(patch) {
    const next = { ...settings(), ...patch };
    for (const k of ['budgetTokens', 'vaultBudgetTokens', 'sharedBudgetTokens']) next[k] = clampTokens(next[k]);
    next.vaultPath = String(next.vaultPath || '').trim(); next.vaultCompanionDir = String(next.vaultCompanionDir || '').trim() || 'Ana'; next.vaultProject = String(next.vaultProject || '').trim();
    const pick = keys => Object.fromEntries(keys.map(k => [k, next[k]]));
    for (const [scope, keys] of [['global', Object.keys(GLOBAL_DEFAULTS)], ['project', Object.keys(PROJECT_DEFAULTS)]]) {
      fs.mkdirSync(path.dirname(settingsFiles[scope]), { recursive: true });
      fs.writeFileSync(settingsFiles[scope], JSON.stringify(pick(keys), null, 2));
    }
    return next;
  }
  const enabled = scope => { const s = settings(); return scope === 'project' ? !!s.projectEnabled && (!vault || !!vaultProject()) : !!(s.globalEnabled && s.includeGlobal); };
  const active = () => SCOPES.filter(enabled);
  function scopesFor(scope) {
    if (scope === undefined || scope === null || scope === '' || scope === 'all') return active();
    if (!SCOPES.includes(scope)) throw new Error(`Unknown memory scope "${scope}". Use project or global.`);
    if (scope === 'project' && vault && !vaultProject()) throw unmapped();
    if (!enabled(scope)) throw new Error(`${scope} memory is turned off in Dispatch settings.`);
    return [scope];
  }
  function writable(scope = 'project') {
    const [s] = scopesFor(scope);
    if (!settings().bossCanWrite) throw new Error('Memory is read-only: the user turned off "Boss can write" in Dispatch settings.');
    return graphs[s];
  }

  function record(entry) {
    if (!log) return;
    // in vault mode nothing that looks like a secret reaches the activity log, not even a refused write
    if (vault) entry = { ...entry, ...(entry.detail != null ? { detail: vault.mask(entry.detail) } : {}), ...(entry.error != null ? { error: vault.mask(entry.error) } : {}) };
    try { fs.mkdirSync(path.dirname(log), { recursive: true }); fs.appendFileSync(log, JSON.stringify({ t: new Date().toISOString(), ...entry }) + '\n'); } catch {}
  }
  function activity(limit = 200) {
    try { return fs.readFileSync(log, 'utf8').split('\n').filter(Boolean).slice(-limit).map(l => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean).reverse(); } catch { return []; }
  }

  // Candidates: with askBeforeSave on, a boss write is queued here and only applied when the user approves it.
  const candidatesFile = path.join(projectDir, 'memory-candidates.json');
  const readCandidates = () => { const v = readJson(candidatesFile).items; return Array.isArray(v) ? v : []; };
  const writeCandidates = items => { fs.mkdirSync(path.dirname(candidatesFile), { recursive: true }); const tmp = `${candidatesFile}.${process.pid}.tmp`; fs.writeFileSync(tmp, JSON.stringify({ items }, null, 2)); fs.renameSync(tmp, candidatesFile); };
  const withCandidates = fn => withFileLock(`${candidatesFile}.lock`, async () => { const items = readCandidates(); const out = await fn(items); writeCandidates(items); return out; });
  const candidates = () => readCandidates().filter(c => c.status === 'pending');
  const WRITES = {
    create_entities: (g, a) => g.createEntities(a.entities || []),
    add_observations: (g, a) => g.addObservations(a.observations || []),
    update_entity: (g, a) => g.updateEntity(a.name, a),
    create_relations: (g, a) => g.createRelations(a.relations || []),
    delete_observations: (g, a) => g.deleteObservations(a.deletions || []),
    delete_entities: (g, a) => g.deleteEntities(a.entityNames || []),
    delete_relations: (g, a) => g.deleteRelations(a.relations || []),
  };
  // Vault writes (vault-tools.cjs): notes, the session card, receipts, tasks, lessons, observations, compaction.
  // The boss session: from the engine (the boss chat id), so a suggestion approved later by another store
  // (the app's approve button) still updates the same Last-Session card.
  const session = String(sessionId || process.env.DISPATCH_MEMORY_SESSION || require('node:crypto').randomBytes(4).toString('hex'));
  const VT = vault ? require('./vault-tools.cjs') : null, ctx = c => ({ project: vaultProject(), session: c?.session || session });
  const VAULT_WRITES = vault ? {
    memory_note_create: a => VT.noteCreate(vault, a), memory_note_edit: a => VT.noteEdit(vault, a), memory_session_card: (a, c) => VT.sessionCard(vault, a, ctx(c)),
    memory_receipt: (a, c) => VT.receipt(vault, a, ctx(c)), memory_task: (a, c) => VT.task(vault, a, ctx(c)), memory_learn: (a, c) => VT.learn(vault, a, ctx(c)),
    memory_observation: a => VT.observation(vault, a), memory_compact: (a, c) => VT.compact(vault, { ...a, dry_run: false }, { ...ctx(c), expect: c?.pre }),
  } : {};
  const vaultWritable = () => { if (!settings().bossCanWrite) throw new Error('Memory is read-only: the user turned off "Boss can write" in Dispatch settings.'); };
  // c: the suggestion being approved (its session and the file state it was made against), absent for direct writes
  const apply = (tool, args, c) => {
    // every approved suggestion, vault tool or entity tool, writes only where it was suggested
    if (c && (vault || c.pin)) {
      const now = vault ? pin() : null;
      if (!c.pin || !now || c.pin.vault !== now.vault || c.pin.project !== now.project) throw new Error('The vault folder or this workspace\'s vault project changed after this suggestion; nothing was written. Skip it.');
      if (tool === 'memory_compact' && !c.pre) throw new Error('This compaction suggestion does not say which file it was made for; nothing was moved. Skip it.');
    }
    if (VAULT_WRITES[tool]) { vaultWritable(); return VAULT_WRITES[tool](args, c); }
    if (!WRITES[tool]) throw new Error(`Unknown memory write ${tool}`); return WRITES[tool](writable(args.scope), args);
  };
  // Which vault and project a suggestion was made in; approving it anywhere else is refused.
  const pin = () => ({ vault: vault.realRoot().toLowerCase(), project: vaultProject() });
  // What a suggestion was made against: compaction must archive exactly the text the user was shown.
  const preconditions = (tool, args) => tool === 'memory_compact' ? (p => ({ [p.path]: p.sha256 }))(vault.read(VT.compactTarget(vault, args, ctx()))) : undefined;
  async function propose({ tool, args, note, by = 'boss' }) {
    if (!WRITES[tool] && !VAULT_WRITES[tool]) throw new Error(`Unknown memory write ${tool}`);
    if (VAULT_WRITES[tool]) vaultWritable(); else writable(args.scope); // same checks as a direct write: scope on, boss may write
    if (vault) vault.checkSecrets(args, note); // nothing secret-looking is stored, not even as a suggestion
    const { note: _n, ...clean } = args;
    const key = JSON.stringify([tool, clean]);
    return withCandidates(items => {
      const same = items.find(c => c.status === 'pending' && JSON.stringify([c.tool, c.args]) === key);
      if (same) return { ...same, duplicate: true };
      // Guards against a boss that asks too often: each refusal tells it what to do instead.
      if (!String(note || '').trim()) throw new Error('Give a note: one or two plain sentences telling the user what will be remembered and why it helps later.');
      if (items.some(c => c.status === 'rejected' && JSON.stringify([c.tool, c.args]) === key)) throw new Error('The user already skipped this exact suggestion. Do not propose it again.');
      const waiting = items.filter(c => c.status === 'pending').length;
      if (waiting >= 3) throw new Error(`${waiting} memory suggestions already wait for the user. Do not add more until they decide; fold anything important into one later write.`);
      const c = { id: `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`, t: new Date().toISOString(), by, tool, scope: clean.scope || 'project', note: String(note || '').trim().slice(0, 300), args: clean, status: 'pending', ...(vault ? { session, pin: pin(), pre: preconditions(tool, clean) } : {}) };
      items.push(c);
      // Keep the file small: every pending one, and the last 50 decided.
      const decided = items.filter(x => x.status !== 'pending');
      if (decided.length > 50) for (const old of decided.slice(0, decided.length - 50)) items.splice(items.indexOf(old), 1);
      return c;
    });
  }
  // approve: apply the write, then mark it; a failed write stays pending and the error goes to the caller.
  function resolve(id, approve) {
    return withCandidates(async items => {
      const c = items.find(x => x.id === id && x.status === 'pending');
      if (!c) throw new Error('This suggestion was already handled.');
      if (approve) {
        await apply(c.tool, c.args, c);
        record({ by: `${c.by} (you approved)`, tool: c.tool, scope: c.scope, detail: c.note.slice(0, 400), ok: true });
      } else record({ by: 'you', tool: 'rejected', scope: c.scope, detail: c.note.slice(0, 400), ok: true });
      c.status = approve ? 'saved' : 'rejected'; c.decidedAt = new Date().toISOString();
      return c;
    });
  }

  // an unmapped workspace in vault mode simply has no project entries to show
  async function graph(scope) { if (scope === 'project' && vault && !vaultProject()) return { entities: [], relations: [] }; return graphs[scope].readGraph(); }
  // Synchronous read for the boss prompt (startAgent is synchronous). Same JSONL format.
  function entitiesSync(scope) {
    let data = ''; try { data = fs.readFileSync(files[scope], 'utf8'); } catch { return []; }
    return data.split('\n').map(l => { try { return JSON.parse(l); } catch { return null; } })
      .filter(r => r && r.type === 'entity' && typeof r.name === 'string' && Array.isArray(r.observations))
      .map(r => ({ name: r.name, entityType: String(r.entityType || ''), observations: r.observations.map(String), summary: r.summary || '', pinned: !!r.pinned, updatedAt: r.updatedAt || '', scope }));
  }
  const all = () => active().flatMap(entitiesSync);

  // L0: pinned entities with all observations, then one line per entity, newest first.
  function overview(budget = settings().budgetTokens, opts = {}) {
    if (vault) { const s = settings(), o = require('./vault-context.cjs').build(vault, { project: vaultProject() || undefined, budgetTokens: s.vaultBudgetTokens, sharedBudgetTokens: s.sharedBudgetTokens, alreadyLoaded: opts.alreadyLoaded }); return { text: o.text, shown: o.files.length, total: o.files.length + o.loaded.length, tokens: o.tokens, shared: o.shared, loaded: o.loaded }; }
    const items = all();
    if (!items.length) return { text: '', shown: 0, total: 0, tokens: 0 };
    const line = e => `- ${e.name} [${e.entityType}${e.scope === 'global' ? ', global' : ''}]: ${e.summary || e.observations[0] || ''}${e.observations.length > 1 ? ` (${e.observations.length} facts)` : ''}\n`;
    const full = e => `- ${e.name} [${e.entityType}${e.scope === 'global' ? ', global' : ''}] (pinned)${e.summary ? ': ' + e.summary : ''}\n${e.observations.map(o => `  - ${o}`).join('\n')}\n`;
    const ordered = [...items.filter(e => e.pinned), ...items.filter(e => !e.pinned).sort((a, b) => String(b.updatedAt).localeCompare(String(a.updatedAt)))];
    let body = '', shown = 0;
    for (const e of ordered) { const entry = e.pinned ? full(e) : line(e); if (tokens(body + entry) > budget) continue; body += entry; shown++; }
    const left = items.length - shown;
    const text = `\n## Dispatch memory\n${body}${left ? `${left} more entries not listed; memory_search finds them.\n` : ''}`;
    return { text, shown, total: items.length, tokens: tokens(text) };
  }

  // L1: BM25 over name, type, summary and observations; returns only matching observations.
  async function search(query, { scope, limit = 6, perEntity = 3, project, kind } = {}) {
    if (vault) return vaultSearch(query, { scope, limit, project, kind });
    const terms = [...new Set(words(query))];
    const docs = [];
    for (const s of scopesFor(scope)) for (const e of (await graph(s)).entities) docs.push({ e, s, w: words([e.name, e.entityType, e.summary, ...e.observations].join(' ')) });
    if (!terms.length) return [];
    const avg = docs.reduce((a, d) => a + d.w.length, 0) / Math.max(1, docs.length);
    const df = Object.fromEntries(terms.map(t => [t, docs.filter(d => d.w.includes(t)).length]));
    const scored = docs.map(d => {
      let score = 0;
      for (const t of terms) { const tf = d.w.filter(w => w === t).length; if (!tf) continue; const idf = Math.log(1 + (docs.length - df[t] + 0.5) / (df[t] + 0.5)); score += idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * d.w.length / (avg || 1))); }
      if (words(d.e.name).some(w => terms.includes(w))) score *= 1.5;
      return { d, score };
    }).filter(x => x.score > 0).sort((a, b) => b.score - a.score).slice(0, Math.max(1, Math.min(25, Number(limit) || 6)));
    return scored.map(({ d }) => {
      const hits = d.e.observations.map(o => ({ o, n: words(o).filter(w => terms.includes(w)).length })).filter(x => x.n).sort((a, b) => b.n - a.n).slice(0, perEntity).map(x => x.o);
      return { name: d.e.name, scope: d.s, entityType: d.e.entityType, summary: d.e.summary, observations: hits, totalObservations: d.e.observations.length };
    });
  }

  // Vault: every note in the vault; scope project narrows to the bound project, global to notes outside projects.
  function vaultSearch(query, { scope, limit, project, kind }) {
    const sc = scope === 'projects' ? ['projects'] : scopesFor(scope), mine = vaultProject().toLowerCase();
    const label = h => !h.project ? 'global' : h.project.toLowerCase() === mine ? 'project' : 'projects';
    const allowed = new Set(scope === 'projects' ? ['projects'] : sc.length === 1 ? sc : [...sc, 'projects']);
    const n = Math.max(1, Math.min(25, Number(limit) || 6));
    return vault.search(query, { project: project || (sc.length === 1 && sc[0] === 'project' ? vaultProject() : undefined), kind, limit: n, filter: project ? undefined : x => allowed.has(label(x)) })
      .map(h => ({ ...h, scope: label(h) }));
  }
  const isPath = n => /[\\/]/.test(n) || /\.md$/i.test(n);
  // L2: full entities and every relation touching them. In vault mode a note path returns the note and its sha256.
  async function open(names, scope) {
    const out = { entities: [], relations: [] };
    if (vault) {
      const paths = names.filter(isPath);
      if (paths.length) out.notes = paths.map(p => vault.read(p));
      names = names.filter(n => !isPath(n));
      if (!names.length) return out;
    }
    for (const s of scopesFor(scope)) {
      const g = await graph(s);
      const found = g.entities.filter(e => names.includes(e.name));
      const set = new Set(found.map(e => e.name));
      out.entities.push(...found.map(e => ({ ...e, scope: s })));
      out.relations.push(...g.relations.filter(r => set.has(r.from) || set.has(r.to)).map(r => ({ ...r, scope: s })));
    }
    return out;
  }

  // The memory part of the boss prompt. With the vault off it is exactly the text the engine built before.
  // provider: Claude Code loads CLAUDE.md @imports itself, so those vault files are not repeated.
  function promptText({ provider, home = os.homedir() } = {}) {
    const s = settings();
    if (!vault) return (s.autoInject ? overview().text : '') + `\nDispatch memory is on (${active().join(' + ')}${s.bossCanWrite ? '' : ', read-only'}). Use the memory_* tools from the dispatch_memory server for all long-term memory, never your own built-in memory or memory files.${s.askBeforeSave ? ' Memory writes are suggestions: the user sees each one in a popup and approves or skips it, so give every write a short note in the language the user writes in and save only what is worth asking about.' : ''}`;
    const alreadyLoaded = provider === 'claude' ? require('./vault-context.cjs').claudeImports([path.join(home, '.claude', 'CLAUDE.md'), path.join(here, 'CLAUDE.md'), path.join(here, 'CLAUDE.local.md')], home) : new Set();
    return (s.autoInject ? overview(undefined, { alreadyLoaded }).text : '') + `\nDispatch memory is on: one Markdown vault for every project (${vault.root}; ${vaultProject() ? `this workspace is project "${vaultProject()}"` : 'this workspace is not mapped to a vault project, so only the main notes and other projects apply'}${s.bossCanWrite ? '' : ', read-only'}). Use the memory_* tools from the dispatch_memory server for all long-term memory, never your own built-in memory or memory files. memory_search searches the whole vault (scope project for this project only), memory_open reads notes by path with their sha256, memory_note_edit changes a note against that sha256. Rules for one project go in that project's Kurallar.md, tagged [kapsam: <project>] if they sit in ${vault.companionDir}/Kurallar.md. Record a lesson learned or a setup worth reusing with memory_learn: every other project sees it. At the end of meaningful work, update your Last-Session card with memory_session_card, then record the outcome with memory_receipt. Never write passwords, tokens or keys into memory.${s.askBeforeSave ? ' Memory writes are suggestions: the user sees each one in a popup and approves or skips it, so give every write a short note in the language the user writes in and save only what is worth asking about.' : ''}`;
  }

  return { vault, vaultProject, session, vaultTools: VT, promptText, dirs, files, settingsFiles, candidatesFile, candidates, propose, resolve, apply, graphs, settings, saveSettings, enabled, active, scopesFor, writable, record, activity, graph, all, entitiesSync, overview, search, open, tokens };
}

module.exports = { create, SCOPES, tokens };
