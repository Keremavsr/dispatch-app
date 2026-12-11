#!/usr/bin/env node
// Dispatch "apps" MCP: one small gateway in front of the MCP apps the user connected (MCP page).
// Agents on CLIs that put every tool schema in every request (Codex, OpenCode, local models) got all of them at once:
// two Vercel accounts and Resend alone are ~650 tools, and a 262K local model was full before its first answer.
// Here the agent sees only the app names; it looks up an app's tools when it needs them and calls them through us.
const readline = require('readline');
const { spawn } = require('child_process');
const send = m => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n');
const parse = (s, d) => { try { return JSON.parse(s || '') || d; } catch { return d; } };
// DISPATCH_APPS_FILE: {apps: [{id, name, desc, url} | {id, name, desc, command, args, env}], catalog: [{name, desc}]}
const CONFIG = (() => { try { return JSON.parse(require('fs').readFileSync(process.env.DISPATCH_APPS_FILE || '', 'utf8')); } catch { return {}; } })();
const APPS = Array.isArray(CONFIG.apps) ? CONFIG.apps : parse(process.env.DISPATCH_APPS, []);
const CATALOG = Array.isArray(CONFIG.catalog) ? CONFIG.catalog : parse(process.env.DISPATCH_APPS_CATALOG, []);
const PROTOCOL = '2025-06-18';
const first = s => String(s || '').replace(/\s+/g, ' ').trim().split(/(?<=[.!?])\s/)[0].slice(0, 160);

const TOOLS = [
  { name: 'apps_list', description: 'List the MCP apps the user connected (name and what each is for).', inputSchema: { type: 'object', properties: {} } },
  { name: 'app_tools', description: 'List one app\'s tools (name and one line each); query filters them. Give tool to get that tool\'s full input schema before calling it.', inputSchema: { type: 'object', properties: { app: { type: 'string', description: 'App id or name from apps_list' }, query: { type: 'string', description: 'Words to filter tool names and descriptions' }, tool: { type: 'string', description: 'One tool name: returns its full description and input schema' } }, required: ['app'] } },
  { name: 'app_call', description: 'Call one tool of a connected app with its arguments (see app_tools for the schema).', inputSchema: { type: 'object', properties: { app: { type: 'string' }, tool: { type: 'string' }, arguments: { type: 'object' } }, required: ['app', 'tool'] } },
  { name: 'apps_catalog', description: 'Every app Dispatch can connect, marked connected or not. To add one, ask the user to connect it on Dispatch\'s MCP page.', inputSchema: { type: 'object', properties: {} } },
];

function findApp(key) {
  const k = String(key || '').toLowerCase().trim();
  const app = APPS.find(a => a.id.toLowerCase() === k) || APPS.find(a => a.name.toLowerCase() === k) || APPS.filter(a => a.name.toLowerCase().includes(k)).sort((a, b) => a.name.length - b.name.length)[0];
  if (!app) throw new Error(`No connected app "${key}". Connected: ${APPS.map(a => a.id).join(', ') || 'none'}.`);
  return app;
}

// ── MCP client: streamable HTTP (the loopback proxy) or stdio, opened on first use ──
const clients = new Map();
function httpClient(app) {
  let session = '', next = 1;
  const post = async (body, wantId) => {
    const r = await fetch(app.url, { method: 'POST', headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream', 'mcp-protocol-version': PROTOCOL, ...(session ? { 'mcp-session-id': session } : {}) }, body: JSON.stringify(body), signal: AbortSignal.timeout(10 * 60000) });
    session = r.headers.get('mcp-session-id') || session;
    if (wantId === undefined) { await r.text().catch(() => ''); return null; }
    const text = await r.text();
    if (!r.ok && !text) throw new Error(`${app.name} answered HTTP ${r.status}`);
    const msgs = /text\/event-stream/.test(r.headers.get('content-type') || '')
      ? text.split(/\r?\n\r?\n/).map(ev => ev.split(/\r?\n/).filter(l => l.startsWith('data:')).map(l => l.slice(5).trimStart()).join('\n')).filter(Boolean).map(d => parse(d, null))
      : [parse(text, null)];
    const msg = msgs.flat().find(m => m && m.id === wantId);
    if (!msg) throw new Error(`${app.name} answered HTTP ${r.status} without a result`);
    if (msg.error) throw new Error(msg.error.message || JSON.stringify(msg.error));
    return msg.result;
  };
  return {
    request: (method, params) => { const id = next++; return post({ jsonrpc: '2.0', id, method, params }, id); },
    notify: (method, params) => post({ jsonrpc: '2.0', method, params }),
  };
}
function stdioClient(app) {
  const child = spawn(app.command, app.args || [], { env: { ...process.env, ...(app.env || {}) }, stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true });
  const waiting = new Map(); let next = 1, dead = null;
  const fail = e => { dead = e; for (const w of waiting.values()) w.reject(e); waiting.clear(); };
  child.on('error', fail); child.on('exit', code => fail(new Error(`${app.name} stopped (exit ${code})`)));
  readline.createInterface({ input: child.stdout }).on('line', line => {
    const m = parse(line, null); const w = m && waiting.get(m.id); if (!w) return;
    waiting.delete(m.id); m.error ? w.reject(new Error(m.error.message || JSON.stringify(m.error))) : w.resolve(m.result);
  });
  const write = m => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n');
  return {
    request: (method, params) => dead ? Promise.reject(dead) : new Promise((resolve, reject) => { const id = next++; waiting.set(id, { resolve, reject }); write({ id, method, params }); }),
    notify: async (method, params) => { if (!dead) write({ method, params }); },
  };
}
function client(app) {
  if (!clients.has(app.id)) {
    const c = app.url ? httpClient(app) : stdioClient(app);
    const ready = (async () => {
      await c.request('initialize', { protocolVersion: PROTOCOL, capabilities: {}, clientInfo: { name: 'dispatch-apps', version: '1.0.0' } });
      await c.notify('notifications/initialized');
      return c;
    })();
    ready.catch(() => clients.delete(app.id)); // a failed start is tried again on the next call
    clients.set(app.id, { ready, tools: null });
  }
  return clients.get(app.id);
}
async function toolsOf(app) {
  const entry = client(app); const c = await entry.ready;
  if (!entry.tools) {
    const all = []; let cursor;
    do { const r = await c.request('tools/list', cursor ? { cursor } : {}); all.push(...(r?.tools || [])); cursor = r?.nextCursor; } while (cursor);
    entry.tools = all;
  }
  return entry.tools;
}

async function run(name, a = {}) {
  if (name === 'apps_list') return APPS.length ? APPS.map(x => `${x.id}: ${x.name}${x.desc ? ' - ' + first(x.desc) : ''}`).join('\n') : 'No MCP apps are connected. See apps_catalog.';
  if (name === 'apps_catalog') {
    const on = new Set(APPS.map(x => x.name.replace(/\s*\(.*\)$/, '').toLowerCase()));
    return CATALOG.map(x => `${on.has(String(x.name).toLowerCase()) ? '[connected] ' : ''}${x.name}: ${first(x.desc)}`).join('\n') + '\n\nTo add an app, ask the user to connect it on Dispatch\'s MCP page.';
  }
  const app = findApp(a.app);
  if (name === 'app_tools') {
    const tools = await toolsOf(app);
    if (a.tool) {
      const t = tools.find(x => x.name === a.tool) || tools.find(x => x.name.toLowerCase() === String(a.tool).toLowerCase());
      if (!t) throw new Error(`${app.name} has no tool "${a.tool}".`);
      return JSON.stringify({ name: t.name, description: t.description || '', inputSchema: t.inputSchema || {} }, null, 1);
    }
    const words = String(a.query || '').toLowerCase().split(/[\s,]+/).filter(Boolean);
    const hits = tools.filter(t => !words.length || words.some(w => `${t.name} ${t.description || ''}`.toLowerCase().includes(w)));
    if (!hits.length) return `No ${app.name} tool matches "${a.query}". It has ${tools.length} tools; call again without query to see all.`;
    return `${app.name}: ${hits.length} of ${tools.length} tools. Get one's schema with app_tools {app, tool} before calling it.\n` + hits.map(t => `${t.name}: ${first(t.description)}`).join('\n');
  }
  if (name === 'app_call') {
    if (!a.tool) throw new Error('Give the tool name (see app_tools).');
    const c = await client(app).ready;
    return { raw: (await c.request('tools/call', { name: a.tool, arguments: a.arguments || {} })) || { content: [] } };
  }
  throw new Error(`Unknown tool ${name}`);
}

const instructions = APPS.length
  ? `Connected apps: ${APPS.map(a => a.name).join(', ')}. Their tools are not listed here: find them with app_tools (query narrows the list) and call them with app_call. apps_catalog lists apps the user could still connect.`
  : 'No apps are connected. apps_catalog lists the apps the user can connect on Dispatch\'s MCP page.';

readline.createInterface({ input: process.stdin }).on('line', async line => {
  const msg = parse(line, null); if (!msg) return;
  const { id, method, params } = msg;
  if (method === 'initialize') return send({ id, result: { protocolVersion: params?.protocolVersion || PROTOCOL, capabilities: { tools: {} }, serverInfo: { name: 'dispatch-apps', version: '1.0.0' }, instructions } });
  if (method === 'tools/list') return send({ id, result: { tools: TOOLS } });
  if (method === 'tools/call') {
    try { const out = await run(params?.name, params?.arguments || {}); send({ id, result: out && out.raw ? out.raw : { content: [{ type: 'text', text: String(out) }] } }); }
    catch (e) { send({ id, result: { content: [{ type: 'text', text: String(e.message || e) }], isError: true } }); }
    return;
  }
  if (method === 'ping') return send({ id, result: {} });
  if (id !== undefined) send({ id, error: { code: -32601, message: 'Method not found' } });
});
