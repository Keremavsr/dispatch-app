#!/usr/bin/env node
// Dispatch memory MCP server (stdio, JSON-RPC 2.0, no dependencies). Given to the boss only.
// Tool set follows the official MCP Memory server (create_entities, add_observations, ...) with a
// `scope` argument, plus tiered reads: memory_search (L1) and memory_open (L2).
// Env: DISPATCH_MEMORY_GLOBAL_DIR, DISPATCH_MEMORY_PROJECT_DIR, DISPATCH_MEMORY_LOG, DISPATCH_AGENT,
// DISPATCH_MEMORY_SESSION (the boss chat, so its Last-Session card stays one card across restarts and approvals).
const memory = require('./memory.cjs').create({
  globalDir: process.env.DISPATCH_MEMORY_GLOBAL_DIR || require('node:path').join(require('node:os').homedir(), '.dispatch'),
  projectDir: process.env.DISPATCH_MEMORY_PROJECT_DIR || require('node:path').join(process.cwd(), '.dispatch'),
  log: process.env.DISPATCH_MEMORY_LOG || '',
  watchVault: true,
});
const AGENT = process.env.DISPATCH_AGENT || 'boss';

const str = (description, extra = {}) => ({ type: 'string', description, ...extra });
const strs = description => ({ type: 'array', items: { type: 'string' }, description });
const SCOPE_READ = str('project, global, or omit for both (only scopes the user enabled).', { enum: ['project', 'global', 'all'] });
const SCOPE_WRITE = str('project (default): facts about this workspace. global: facts true in every workspace, such as user preferences.', { enum: ['project', 'global'] });
const NOTE = str("A preview for the user: one or two short, plain sentences in the user's language (the language they write to you in) saying what will be remembered or forgotten and why it helps later. No ids, dates, paths or code. The user sees it in a popup and approves or skips the change.");
const FRESH = { type: 'boolean', description: 'true returns facts again even if this session already got them (e.g. after your context was compacted).' };
const obj = (properties, required = []) => ({ type: 'object', properties, required, additionalProperties: false });
const ENTITY = obj({
  name: str('Stable, short identifier, e.g. "build-system" or "user". Reuse existing names; search first.'),
  entityType: str('Kind of thing: user, preference, decision, convention, component, gotcha, person, tool...'),
  summary: str('One line (under 120 chars) shown in the boss index. Say the most useful thing.'),
  observations: strs('Atomic facts, one per string. Include the reason for decisions.'),
  pinned: { type: 'boolean', description: 'Pinned entities are shown in full at every boss start. Use rarely.' },
}, ['name', 'entityType', 'summary', 'observations']);
const RELATION = obj({ from: str('Entity name'), to: str('Entity name'), relationType: str('Active voice, e.g. "depends on", "owned by", "replaces"') }, ['from', 'to', 'relationType']);

// Session dedupe: this server lives as long as the boss session, so facts it already returned are not sent again.
const seen = new Set();
const factKey = (scope, name, o) => `${scope}\u0000${name}\u0000${o}`;
function unseenSearch(results, fresh) {
  return results.map(r => {
    // vault results carry matching lines of a note section, entity results their matching facts
    const field = r.lines ? 'lines' : 'observations', where = r.path || r.scope, name = r.lines ? r.heading : r.name;
    const fresh_ = fresh ? r[field] : r[field].filter(o => !seen.has(factKey(where, name, o)));
    fresh_.forEach(o => seen.add(factKey(where, name, o)));
    const skipped = r[field].length - fresh_.length;
    return skipped ? { ...r, [field]: fresh_, alreadyGiven: skipped } : r;
  });
}
function unseenOpen(out, fresh) {
  const entities = out.entities.map(e => {
    const unseen = fresh ? e.observations : e.observations.filter(o => !seen.has(factKey(e.scope, e.name, o)));
    e.observations.forEach(o => seen.add(factKey(e.scope, e.name, o)));
    return unseen.length === e.observations.length ? e : { ...e, observations: unseen, alreadyGiven: e.observations.length - unseen.length };
  });
  return { ...out, entities, ...(entities.some(e => e.alreadyGiven) ? { note: 'alreadyGiven counts facts you already received earlier in this session; pass fresh: true to get them again.' } : {}) };
}

const TOOLS = {
  memory_search: {
    description: 'Search Dispatch memory before planning. Returns ranked entities with their one-line summary and only the observations that match (cheap). Use memory_open for everything about an entity.',
    schema: obj({ query: str('Keywords'), scope: SCOPE_READ, limit: { type: 'integer', minimum: 1, maximum: 25 }, fresh: FRESH }, ['query']),
    run: async a => unseenSearch(await memory.search(a.query, { scope: a.scope, limit: a.limit }), a.fresh),
  },
  memory_open: {
    description: 'Read entities in full: every observation and the relations that touch them.',
    schema: obj({ names: strs('Entity names'), scope: SCOPE_READ, fresh: FRESH }, ['names']),
    run: async a => unseenOpen(await memory.open(a.names || [], a.scope), a.fresh),
  },
  memory_overview: {
    description: 'The index you received at start (names and one-line summaries), refreshed. Use after many changes.',
    schema: obj({}),
    run: () => memory.overview().text || 'Memory is empty.',
  },
  create_entities: {
    description: 'Create new entities. Existing names are skipped; use add_observations or update_entity for those.',
    schema: obj({ entities: { type: 'array', items: ENTITY }, scope: SCOPE_WRITE, note: NOTE }, ['entities']),
    write: true, run: a => memory.writable(a.scope).createEntities(a.entities || []).then(created => ({ created, skipped: (a.entities || []).map(e => e.name).filter(n => !created.includes(n)) })),
  },
  add_observations: {
    description: 'Add facts to existing entities. Duplicates are ignored.',
    schema: obj({ observations: { type: 'array', items: obj({ entityName: str('Entity name'), contents: strs('New facts') }, ['entityName', 'contents']) }, scope: SCOPE_WRITE, note: NOTE }, ['observations']),
    write: true, run: a => memory.writable(a.scope).addObservations(a.observations || []),
  },
  update_entity: {
    description: 'Change an entity\'s summary, type or pinned flag. To replace a wrong fact, delete_observations then add_observations.',
    schema: obj({ name: str('Entity name'), summary: str('New one-line summary'), entityType: str('New type'), pinned: { type: 'boolean' }, scope: SCOPE_WRITE, note: NOTE }, ['name']),
    write: true, run: a => memory.writable(a.scope).updateEntity(a.name, a),
  },
  create_relations: {
    description: 'Connect entities. Both entities must exist in the same scope.',
    schema: obj({ relations: { type: 'array', items: RELATION }, scope: SCOPE_WRITE, note: NOTE }, ['relations']),
    write: true, run: a => memory.writable(a.scope).createRelations(a.relations || []),
  },
  delete_observations: {
    description: 'Remove outdated or wrong facts (exact text).',
    schema: obj({ deletions: { type: 'array', items: obj({ entityName: str('Entity name'), observations: strs('Exact facts to remove') }, ['entityName', 'observations']) }, scope: SCOPE_WRITE, note: NOTE }, ['deletions']),
    write: true, run: a => memory.writable(a.scope).deleteObservations(a.deletions || []),
  },
  delete_entities: {
    description: 'Delete entities and their relations.',
    schema: obj({ entityNames: strs('Entity names'), scope: SCOPE_WRITE, note: NOTE }, ['entityNames']),
    write: true, run: a => memory.writable(a.scope).deleteEntities(a.entityNames || []),
  },
  delete_relations: {
    description: 'Delete relations.',
    schema: obj({ relations: { type: 'array', items: RELATION }, scope: SCOPE_WRITE, note: NOTE }, ['relations']),
    write: true, run: a => memory.writable(a.scope).deleteRelations(a.relations || []),
  },
};

// Vault mode: the same tool names read and write the Markdown vault, plus the vault-only tools.
if (memory.vault) {
  const num = (description, extra = {}) => ({ type: 'integer', description, ...extra });
  const WHERE = str('project (default): this workspace\'s project folder. global: the main companion folder.', { enum: ['project', 'global'] });
  const vt = memory.vaultTools, ctx = () => ({ project: memory.vaultProject(), session: memory.session });
  Object.assign(TOOLS, {
    memory_search: {
      description: 'Search the vault (every project and the main notes) before planning. Returns note sections: path, heading and the matching lines with line numbers. Use memory_open with a path to read a note.',
      schema: obj({ query: str('Keywords'), scope: str('all (default): the whole vault. project: this project only. global: notes outside projects. projects: other projects only.', { enum: ['all', 'project', 'global', 'projects'] }), project: str('Only this project (folder name under projeler/).'), kind: str('Only notes of this kind, e.g. lesson, pattern, decision, task.'), limit: { type: 'integer', minimum: 1, maximum: 25 }, fresh: FRESH }, ['query']),
      run: async a => unseenSearch(await memory.search(a.query, { scope: a.scope, limit: a.limit, project: a.project, kind: a.kind }), a.fresh),
    },
    memory_open: {
      description: 'Read notes by vault path (returns content and sha256, which memory_note_edit needs), or memory entities by name with their facts and relations.',
      schema: obj({ names: strs('Vault paths such as projeler/x/Kurallar.md, or entity names'), scope: SCOPE_READ, fresh: FRESH }, ['names']),
      run: async a => unseenOpen(await memory.open(a.names || [], a.scope), a.fresh),
    },
    memory_note_create: {
      description: 'Create a new Markdown note in the vault. Never overwrites; for an existing note use memory_note_edit.',
      schema: obj({ path: str('Vault-relative path ending in .md, e.g. projeler/<project>/Olgular.md or knowledge/kavramlar/<topic>.md'), content: str('The whole note text, or use meta + body'), meta: { type: 'object', description: 'Frontmatter fields, e.g. {"kind": "decision", "summary": "..."}' }, body: str('Markdown body when meta is given'), note: NOTE }, ['path']),
      write: true, run: a => memory.apply('memory_note_create', a),
    },
    memory_note_edit: {
      description: 'Change a note: read it with memory_open first and pass its sha256. Each edit replaces text that must occur exactly once; content replaces the whole note. Fails if the note changed meanwhile.',
      schema: obj({ path: str('Vault-relative path'), expected_sha256: { type: ['string', 'null'], description: 'sha256 from memory_open; null only to create a missing note with content' }, edits: { type: 'array', items: obj({ old: str('Exact current text, unique in the note'), new: str('Replacement') }, ['old', 'new']) }, content: str('Whole new text instead of edits'), note: NOTE }, ['path', 'expected_sha256']),
      write: true, run: a => memory.apply('memory_note_edit', a),
    },
    memory_session_card: {
      description: 'Write or rewrite your card at the top of Last-Session.md (this project by default). One card per session; other cards stay untouched. Use **Karar:** and **Açık:** lines for decisions and open items.',
      schema: obj({ label: str('Short topic label'), body: str('The card text, a few lines'), where: WHERE, note: NOTE }, ['label', 'body']),
      write: true, run: a => memory.apply('memory_session_card', a),
    },
    memory_receipt: {
      description: 'Record the outcome of a finished piece of work in today\'s daily note (daily/YYYY-MM-DD.md). Retrying with the same event_id and text does nothing.',
      schema: obj({ summary: str('What was done and the result, plainly. Optionally a last line "Öğrenilen: <one sentence>".'), refs: strs('Vault notes this outcome relates to (paths)'), event_id: str('A stable id for this outcome, so a retry is not recorded twice'), project: str('Project name; default this project'), note: NOTE }, ['summary']),
      write: true, run: a => memory.apply('memory_receipt', a),
    },
    memory_recap: {
      description: 'What was done lately: recorded outcomes of the last days (newest first) and open tasks. Use it for "what did we do last week".',
      schema: obj({ days: num('Days back including today (default 7)', { minimum: 1, maximum: 366 }), project: str('Only this project'), limit: num('Most outcomes (default 20)', { minimum: 1, maximum: 100 }) }),
      run: a => vt.recap(memory.vault, a),
    },
    memory_task: {
      description: 'Create a task (gorevler/<id>.md) or update one. An update names the revision it read and fails if the task changed since.',
      schema: obj({ action: str('create or update', { enum: ['create', 'update'] }), title: str('Task title (create)'), status: str('inbox, active, waiting, blocked, done, cancelled', { enum: ['inbox', 'active', 'waiting', 'blocked', 'done', 'cancelled'] }), due_at: str('YYYY-MM-DD'), project: str('Project name'), body: str('Details (create)'), id: str('Task id (update)'), expected_revision: { type: 'integer', description: 'Revision you read (update)' }, changes: { type: 'object', description: 'Fields to change (update): title, status, due_at, project, owner, next_action, review_at' }, note: NOTE }, ['action']),
      write: true, run: a => memory.apply('memory_task', a),
    },
    memory_learn: {
      description: 'Save a lesson learned (kind lesson) or a setup worth reusing (kind pattern) to knowledge/. Every other project starts with a line about it.',
      schema: obj({ title: str('Short title'), kind: str('lesson or pattern', { enum: ['lesson', 'pattern'] }), summary: str('One line (under 200 characters) other projects see at start'), body: str('The details: what, why, when it applies'), project: str('Project it came from; default this one'), note: NOTE }, ['title', 'summary']),
      write: true, run: a => memory.apply('memory_learn', a),
    },
    memory_observation: {
      description: 'Suggest an observation about the user (a tendency, a reaction or a correction) with their exact words. Always waits for the user to approve; never write such readings elsewhere.',
      schema: obj({ type: str('tendency, reaction or correction', { enum: ['tendency', 'reaction', 'correction'] }), text: str('The observation in one sentence (under 300 characters)'), quote: str("The user's exact words it rests on"), note: NOTE }, ['text', 'quote']),
      write: true, alwaysAsk: true, run: a => memory.apply('memory_observation', a),
    },
    memory_triage: {
      description: 'Read-only report: notes due for review (review_at), stale tasks and threads, Last-Session or Threads files over their size limit, and quick notes still waiting in the inbox (unticked lines under "Gelen kutusu" in daily/).',
      schema: obj({ stale_days: num('Days without a dated update that count as stale (default 14)', { minimum: 1 }), inbox_days: num('How many days back to look for unsorted quick notes (default 30)', { minimum: 1 }) }),
      run: a => vt.triage(memory.vault, a, ctx()),
    },
    memory_audit: {
      description: 'Read-only report: pairs of notes that say much the same thing (near duplicates), for merging or retiring.',
      schema: obj({ threshold: { type: 'number', description: 'Overlap from 0.3 to 1 (default 0.6)' }, limit: num('Most pairs (default 20)', { minimum: 1, maximum: 100 }) }),
      run: a => vt.audit(memory.vault, a),
    },
    memory_compact: {
      description: 'Move old Last-Session cards or closed Threads topics verbatim to the folder\'s Arsiv/ until the file fits its limit (3000 / 8000 characters). dry_run (default true) only shows the plan.',
      schema: obj({ file: str('Last-Session or Threads', { enum: ['Last-Session', 'Threads'] }), where: WHERE, dry_run: { type: 'boolean', description: 'false applies the plan' }, note: NOTE }, ['file']),
      write: a => a.dry_run === false, run: a => a.dry_run === false ? memory.apply('memory_compact', a) : vt.compact(memory.vault, a, ctx()),
    },
  });
}

function detail(name, a) {
  if (name === 'memory_search') return a.query;
  if (name === 'memory_receipt' || name === 'memory_learn') return a.title || a.summary;
  if (name === 'memory_task') return a.title || a.id;
  if (name === 'memory_observation') return a.text;
  if (name === 'memory_session_card') return a.label;
  if (name.startsWith('memory_note_') || name === 'memory_compact') return a.path || a.file;
  if (name === 'memory_open') return (a.names || []).join(', ');
  if (name === 'create_entities') return (a.entities || []).map(e => e.name).join(', ');
  if (name === 'add_observations') return (a.observations || []).map(o => `${o.entityName}: ${(o.contents || []).join(' | ')}`).join('; ');
  if (name === 'delete_observations') return (a.deletions || []).map(o => `${o.entityName}: ${(o.observations || []).join(' | ')}`).join('; ');
  if (name === 'delete_entities') return (a.entityNames || []).join(', ');
  if (name === 'update_entity') return a.name;
  if (name.endsWith('_relations')) return (a.relations || []).map(r => `${r.from} ${r.relationType} ${r.to}`).join('; ');
  return '';
}

// Required fields of the tool's schema that the call left out (or, for a write, left as an empty string). A write
// missing them would become a suggestion that can never be saved and that broke the popup (memory_learn without
// summary, 13 Dec 2026), so the agent hears it at once and can call again.
function missing(schema, a, writes) {
  return (schema?.required || []).filter(k => {
    const v = a[k], type = [].concat(schema.properties?.[k]?.type || []);
    if (v === undefined) return true;
    if (v === null) return !type.includes('null');
    return writes && type.length === 1 && type[0] === 'string' && !String(v).trim();
  });
}

const send = msg => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...msg }) + '\n');
async function handle(m) {
  if (m.method === 'initialize') return send({ id: m.id, result: { protocolVersion: m.params?.protocolVersion || '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'dispatch-memory', version: '1.0.0' } } });
  if (m.method === 'tools/list') return send({ id: m.id, result: { tools: Object.entries(TOOLS).map(([name, t]) => ({ name, description: t.description, inputSchema: t.schema })) } });
  if (m.method === 'tools/call') {
    const name = m.params?.name, a = m.params?.arguments || {}, tool = TOOLS[name];
    const writes = typeof tool?.write === 'function' ? tool.write(a) : !!tool?.write;
    const base = { by: AGENT, tool: name, scope: a.scope || (writes ? 'project' : 'all'), detail: String(detail(name, a) || '').slice(0, 400) };
    try {
      if (!tool) throw new Error(`Unknown tool ${name}`);
      const gaps = missing(tool.schema, a, writes);
      if (gaps.length) throw new Error(`${name} needs ${gaps.join(', ')}. Nothing was saved or suggested; call it again with ${gaps.length > 1 ? 'these fields' : 'this field'} filled in.`);
      let result;
      if (writes && (memory.settings().askBeforeSave || tool.alwaysAsk)) {
        const c = await memory.propose({ tool: name, args: a, note: a.note || detail(name, a), by: AGENT });
        memory.record({ ...base, tool: 'proposed', detail: c.note.slice(0, 400), ok: true });
        const text = c.duplicate ? 'The same change is already waiting for the user; do not propose it again.' : 'Not saved yet: the user sees this as a suggestion and decides. Do not repeat it or tell them to approve; carry on with your task.';
        return send({ id: m.id, result: { content: [{ type: 'text', text }] } });
      }
      result = await tool.run(a);
      const text = typeof result === 'string' ? result : JSON.stringify(result);
      memory.record({ ...base, ok: true, tokens: memory.tokens(text), results: Array.isArray(result) ? result.length : result?.entities ? result.entities.length : undefined });
      return send({ id: m.id, result: { content: [{ type: 'text', text }] } });
    } catch (e) {
      const text = String(e?.message || e);
      memory.record({ ...base, ok: false, error: text });
      return send({ id: m.id, result: { content: [{ type: 'text', text }], isError: true } });
    }
  }
  if (m.method === 'ping') return send({ id: m.id, result: {} });
  if (m.id !== undefined) send({ id: m.id, error: { code: -32601, message: 'Method not found' } });
}
let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', d => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const line = buf.slice(0, i).trim(); buf = buf.slice(i + 1); if (line) { try { void handle(JSON.parse(line)); } catch {} } } });
