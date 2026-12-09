// Dispatch Mobile API: the channels a phone may call (protocol.json), each mapped onto the desktop's own handlers.
// This is the only place that knows both shapes, so a change inside the desktop is fixed here once and the phone
// keeps working. A channel not in protocol.json is refused: the phone gets nothing it was not meant to have.
const protocol = require('./protocol.json');
const fs = require('node:fs');
const path = require('node:path');
const activity = require('../activity.cjs');

const PALETTE = ['#27324A', '#23382E', '#6B2E22', '#333842', '#4F3833'];
const hhmm = t => { const d = new Date(t || Date.now()); return Number.isNaN(d.getTime()) ? '' : `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`; };
const ago = t => { const s = Math.max(0, (Date.now() - new Date(t).getTime()) / 1000); if (!Number.isFinite(s)) return 'now'; return s < 60 ? 'now' : s < 3600 ? `${Math.round(s / 60)}m` : s < 86400 ? `${Math.round(s / 3600)}h` : `${Math.round(s / 86400)}d`; };
const str = (v, d = '') => typeof v === 'string' ? v : d;

function mapTabs(raw) {
  const list = (raw?.tabs || []).filter(t => t.path);
  return {
    open: list.map(t => ({ path: t.path, name: t.name || t.path.split(/[\\/]/).pop() || 'project', agentsWorking: t.working || 0 })),
    active: (list.find(t => t.active) || list[0])?.path || '',
    recent: [],
  };
}

function mapAgent(a, i, live) {
  const name = str(a.name, 'agent'), tpl = a.template || {};
  const state = live[name];
  return {
    id: name, name, initial: name[0]?.toUpperCase() || 'A', color: PALETTE[i % PALETTE.length],
    provider: str(tpl.provider, 'claude'), model: str(a.model) || str(tpl.model) || 'default',
    ...(tpl.effort ? { effort: tpl.effort } : {}), ...(tpl.permission ? { permission: tpl.permission } : {}),
    status: a.stopped ? 'idle' : state === 'attention' ? 'waiting' : state === 'working' ? 'working' : 'idle',
    elapsed: 'live', task: str(tpl.description, ''), terminalTail: [],
  };
}

function mapChat(m) {
  // The [via Telegram ...] / [via Mobile] marker is for Dispatch and the boss; the phone shows the words only.
  return { id: str(m.id, String(m.time)), sender: m.from === 'boss' ? 'boss' : 'user', time: hhmm(m.time), text: str(m.text).replace(/^\[via (?:Telegram|Mobile)[^\]]*\]\s*/, '') };
}

function mapSchedules(raw) {
  return (Array.isArray(raw) ? raw : []).map(s => {
    const paused = typeof s.paused === 'boolean' ? s.paused : s.status === 'paused';
    return { id: str(s.id), title: str(s.title) || str(s.name), cron: str(s.cron) || str(s.every), paused, nextRun: str(s.nextRun, paused ? 'Paused' : 'Soon'), ...(s.lastRun ? { lastRun: String(s.lastRun) } : {}), ...(Number.isFinite(s.runs) ? { runs: s.runs } : {}) };
  });
}

function mapOutputs(raw) {
  return (Array.isArray(raw) ? raw : []).filter(o => ['image', 'video', 'audio'].includes(o.kind) || (o.kind === 'file' && /\.(png|jpe?g|webp|gif|mp4|mov|mp3|wav|m4a)$/i.test(o.file || ''))).slice(-100).reverse().map((o, i) => {
    const file = str(o.file) || str(o.path);
    const ext = path.extname(file).toLowerCase();
    const kind = ['image', 'video', 'audio'].includes(o.kind) ? o.kind : /\.(png|jpe?g|webp|gif)$/.test(ext) ? 'image' : /\.(mp4|mov)$/.test(ext) ? 'video' : 'audio';
    return { id: str(o.id) || file || String(i), agentName: str(o.agent, 'boss'), title: str(o.name) || path.basename(file) || 'Output', kind, assetKey: file, createdAt: o.time ? ago(o.time) : '' };
  });
}

/**
 * ctx (from main.cjs): tabs() -> tabs:list state; activate(id); open(path); close(id);
 * call(tabId|null, channel, ...args) -> that project tab's handler (null: the active tab).
 */
function createMobileApi(ctx) {
  const tabIdFor = projectPath => projectPath ? ctx.tabs().tabs.find(t => t.path === projectPath)?.id ?? null : null;
  const call = (projectPath, ch, ...args) => ctx.call(tabIdFor(projectPath), ch, ...args);
  const asSmallIcon = value => {
    if (typeof value !== 'string') return value || '';
    if (value.startsWith('data:image/') || /^https:\/\//i.test(value)) return value;
    try { const st = fs.statSync(value); if (!st.isFile() || st.size > 2 * 1024 * 1024) return ''; const img = require('electron').nativeImage.createFromPath(value); return img.isEmpty() ? '' : img.resize({ width: 96, height: 96 }).toDataURL(); } catch { return ''; }
  };

  async function agents(projectPath) {
    const info = await call(projectPath, 'info');
    const op = (info?.operations || []).find(o => !o.ended) || (info?.operations || [])[0];
    const live = {};
    try { const att = await call(projectPath, 'attention:list'); for (const n of Object.keys(att || {})) live[n] = 'attention'; } catch {}
    const list = op?.agents || [];
    await Promise.all(list.map(async a => { if (!live[a.name] && !a.stopped) try { if (await call(projectPath, 'agent:working', a.name)) live[a.name] = 'working'; } catch {} }));
    return list.map((a, i) => mapAgent(a, i, live));
  }

  async function approvals(projectPath) {
    const [q, att] = await Promise.all([call(projectPath, 'questions:list').catch(() => ({})), call(projectPath, 'attention:list').catch(() => ({}))]);
    const out = [];
    for (const [name, question] of Object.entries(q || {})) out.push({ id: `q:${name}`, agentName: name, command: 'question', reason: str(question?.questions?.[0]?.question) || str(question?.text) || 'Waiting for an answer', dangerous: false, createdAt: 'now' });
    for (const [name, reason] of Object.entries(att || {})) if (!q?.[name]) out.push({ id: `att:${name}`, agentName: name, command: String(reason), reason: String(reason), dangerous: false, createdAt: 'now' });
    return out;
  }

// Vite copies public/ into dist/: the packaged app only has dist/providers, a dev checkout has public/providers.
const PROVIDERS_DIRS = [path.join(__dirname, '..', '..', 'dist', 'providers'), path.join(__dirname, '..', '..', 'public', 'providers')];
const svgUri = svg => svg ? `data:image/svg+xml;base64,${Buffer.from(svg).toString('base64')}` : null;
let MCP_ICONS = null;
// A plugin's brand mark as an image the phone can draw. Near-black marks (colour '') are drawn light on the phone's dark tiles.
function pluginIcon(key) {
  MCP_ICONS ||= (() => { try { return require('../mcp-icons.json'); } catch { return {}; } })();
  const m = typeof key === 'string' && key ? MCP_ICONS[key] : null;
  if (!m) return null;
  if (m.src) return m.src;
  if (m.svg) return svgUri(m.svg);
  if (m.d) return svgUri(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="${m.color || '#F5F5F7'}" d="${m.d}"/></svg>`);
  return null;
}
function providerIcon(id) {
  if (typeof id !== 'string' || !/^[a-z0-9-]+$/i.test(id)) return null;
  try {
    const file = PROVIDERS_DIRS.map(d => path.join(d, `${id}.svg`)).find(f => fs.existsSync(f));
    if (!file) return null;
    const st = fs.statSync(file);
    if (!st.isFile() || st.size > 64 * 1024) return null;
    return fs.readFileSync(file, 'utf8');
  } catch {
    return null;
  }
}

  async function providers() {
    const [list, usage] = await Promise.all([ctx.call(null, 'providers:list'), ctx.call(null, 'usage:get').catch(() => ({}))]);
    const byProvider = {};
    for (const u of Object.values(usage || {})) if (u?.provider) (byProvider[u.provider] ||= []).push({ plan: u.plan, updatedAt: str(u.updatedAt), windows: Array.isArray(u.windows) ? u.windows : [] });
    return Promise.all((list || []).map(async p => ({ id: p.id, icon: providerIcon(p.id), iconUri: svgUri(providerIcon(p.id)), models: await ctx.call(null, 'providers:models', p.id).catch(() => []) || [], usage: byProvider[p.id] || [] })));
  }

  const handlers = {
    'tabs:list': () => mapTabs(ctx.tabs()),
    'tabs:switch': path => { const id = tabIdFor(path); if (id == null) throw new Error('Project is not open'); ctx.activate(id); return mapTabs(ctx.tabs()); },
    'tabs:open': async path => { await ctx.open(String(path)); return mapTabs(ctx.tabs()); },
    'tabs:close': path => { const id = tabIdFor(path); if (id != null) ctx.close(id); return mapTabs(ctx.tabs()); },
    'chat:list': async (_unused, projectPath) => ((await call(projectPath, 'chat:recent', 80)) || []).map(mapChat),
    'chat:send': async (text, projectPath) => {
      const t = String(text || '').trim(); if (!t) throw new Error('Empty message');
      // Marked so Dispatch shows a phone next to it (and the boss knows the user is on the mobile app).
      await call(projectPath, 'send', 'boss', `[via Mobile] ${t}`);
      return ((await call(projectPath, 'chat:recent', 80)) || []).map(mapChat);
    },
    'overview:agents': (_machine, projectPath) => agents(projectPath),
    'overview:agentSetting': async (agent, field, value, projectPath) => {
      const ch = { model: 'agent:set-model', effort: 'agent:set-effort', permission: 'agent:set-permission' }[field];
      if (!ch) throw new Error('Unknown setting');
      await call(projectPath, ch, String(agent), String(value));
      return agents(projectPath);
    },
    'overview:agentAction': async (agent, action, projectPath) => {
      if (!['stop', 'restart'].includes(action)) throw new Error('Unknown action');
      await call(projectPath, 'agent:action', String(agent), action);
      return agents(projectPath);
    },
    'overview:tasks': async (_machine, projectPath) => ((await call(projectPath, 'tasks:list')) || []).map((t, i) => ({
      id: str(t.id, `t-${i}`), title: str(t.subject) || str(t.title) || 'Task', agentId: str(t.owner) || str(t.agent) || 'boss', agentName: str(t.owner) || str(t.agent) || 'boss',
      status: ['done', 'completed'].includes(t.status) ? 'done' : ['waiting', 'blocked'].includes(t.status) ? 'waiting' : 'working', age: t.updatedAt ? ago(t.updatedAt) : 'now',
    })),
    'overview:messages': async (_machine, projectPath) => ((await call(projectPath, 'chat:recent', 200)) || []).slice(-50).reverse().map(m => ({ id: str(m.id), from: str(m.from), to: str(m.to), time: hhmm(m.time), text: str(m.text) })),
    'overview:agentActivity': async (agentId, cursor, limit = 60, projectPath) => {
      const id = str(agentId);
      const max = Math.max(1, Math.min(100, Number(limit) || 60));
      const [info, msgs, working] = await Promise.all([
        call(projectPath, 'info').catch(() => null),
        call(projectPath, 'chat:recent', 200).catch(() => []),
        call(projectPath, 'agent:working', id).catch(() => false),
      ]);
      const op = (info?.operations || []).find(o => !o.ended) || (info?.operations || [])[0];
      const agent = (op?.agents || []).find(a => a.name === id);
      const task = str(agent?.template?.description) || str(op?.name) || 'Session';
      const provider = str(agent?.template?.provider);
      const steps = provider && agent?.sessionId
        ? activity.readSteps({ provider, cwd: str(info?.workspace), session: str(agent.sessionId), accountDir: agent.accountDir, limit: 180 })
        : [];
      const events = steps.map((s, idx) => {
        const text = str(s.text);
        if (s.kind === 'tool') {
          const sep = text.indexOf(' · ');
          const title = sep > 0 ? text.slice(0, sep) : text || 'Tool';
          const command = sep > 0 ? text.slice(sep + 3) : undefined;
          return { id: `${id}-step-${idx}`, kind: 'tool', task, title, time: s.time ? ago(s.time) : '', ...(command ? { command } : {}) };
        }
        if (s.kind === 'thinking') {
          return { id: `${id}-step-${idx}`, kind: 'thinking', task, title: 'Thinking', time: s.time ? ago(s.time) : '', ...(text ? { text } : {}) };
        }
        const firstLine = text.split('\n')[0].trim().slice(0, 80) || 'Message';
        return { id: `${id}-step-${idx}`, kind: 'message', task, title: firstLine, time: s.time ? ago(s.time) : '', ...(text ? { text } : {}) };
      });
      if (events.length === 0 && Array.isArray(msgs)) {
        for (const [idx, m] of msgs.filter(x => x && (x.from === id || x.to === id)).slice(-180).entries()) {
          const incoming = m.to === id;
          events.push({
            id: `${id}-msg-${str(m.id, String(idx))}`,
            kind: 'message',
            task,
            title: incoming ? `${str(m.from, 'user')} → ${id}` : `${id} → ${str(m.to, 'boss')}`,
            time: m.time ? ago(m.time) : '',
            direction: incoming ? 'in' : 'out',
            peer: incoming ? str(m.from) : str(m.to),
            text: str(m.text),
          });
        }
      }
      if (working && events.length > 0) {
        events[events.length - 1] = { ...events[events.length - 1], live: true, time: events[events.length - 1].time || 'now' };
      }
      const end = typeof cursor === 'number' ? Math.min(cursor, events.length) : events.length;
      const start = Math.max(0, end - max);
      return { events: events.slice(start, end), nextCursor: start > 0 ? start : null };
    },
    'approvals:list': () => approvals(null),
    'approvals:resolve': async (id, decision, projectPath) => {
      const name = String(id || '').replace(/^q:/, '');
      if (!String(id).startsWith('q:')) throw new Error('Only questions can be answered from the phone');
      await call(projectPath, 'question:answer', name, { label: decision === 'no' ? 'No' : 'Yes' });
      return approvals(projectPath);
    },
    'providers:list': () => providers(),
    'servers:list': async () => {
      const [list, vpns] = await Promise.all([
        ctx.call(null, 'servers:list'),
        ctx.call(null, 'vpns:list').catch(() => []),
      ]);
      const vpnById = Object.fromEntries((Array.isArray(vpns) ? vpns : []).map(v => [v.id, v]));
      return (Array.isArray(list) ? list : []).map(s => {
        const vpn = s.vpnId ? vpnById[s.vpnId] : null;
        const authType = s.key
          ? (s.hasPassphrase ? 'SSH key + passphrase' : 'SSH key')
          : s.hasPassword
            ? 'Password'
            : 'SSH agent';
        return {
          id: str(s.id),
          name: str(s.name),
          host: str(s.host),
          port: Number(s.port) || 22,
          user: str(s.user),
          note: str(s.note),
          icon: asSmallIcon(s.icon),
          access: s.access === 'on' || s.access === 'ask' ? s.access : 'off',
          authType,
          ...(vpn ? { vpnName: str(vpn.name), vpnType: str(vpn.type) } : {}),
        };
      });
    },
    'outputs:list': async () => mapOutputs(await call(null, 'outputs:list')),
    'outputs:media': async id => {
      const item = mapOutputs(await call(null, 'outputs:list')).find(o => o.id === String(id));
      if (!item || item.kind !== 'image') return null;
      try { const st = fs.statSync(item.assetKey); if (!st.isFile() || st.size > 40 * 1024 * 1024) return null; let img = require('electron').nativeImage.createFromPath(item.assetKey); if (img.isEmpty()) return null; if (img.getSize().width > 1600) img = img.resize({ width: 1600 }); return 'data:image/jpeg;base64,' + img.toJPEG(82).toString('base64'); } catch { return null; }
    },
    'brain:skills': async () => { const r = await ctx.call(null, 'skills:list'); return Array.isArray(r) ? r : r?.skills || []; },
    'brain:templates': async () => { const r = await ctx.call(null, 'templates:list'); return (Array.isArray(r) ? r : r?.items || []).map(t => ({ name: str(t.name), provider: str(t.provider), model: t.model || undefined, description: t.description || undefined, scope: str(t.scope, 'project') })); },
    'brain:memory': async () => {
      const r = await ctx.call(null, 'memory:get');
      return Object.values(r?.scopes || {}).flatMap(s => s?.entities || []).map(e => ({ name: str(e.name), entityType: str(e.entityType), observations: (e.observations || []).map(o => typeof o === 'string' ? o : str(o?.text)) }));
    },
    'more:schedules': async () => mapSchedules(await ctx.call(null, 'schedules:list')),
    'more:toggleSchedule': async id => {
      const list = mapSchedules(await ctx.call(null, 'schedules:list')); const s = list.find(x => x.id === id); if (!s) throw new Error('Schedule not found');
      return mapSchedules(await ctx.call(null, 'schedules:status', id, s.paused ? 'active' : 'paused'));
    },
    'more:runSchedule': async id => { await ctx.call(null, 'schedules:run-now', String(id)); return mapSchedules(await ctx.call(null, 'schedules:list')); },
    'extensions:tools': async () => (await ctx.call(null, 'custom-tools:list') || []).map(t => ({ id: str(t.id), name: str(t.name), note: str(t.note), page: str(t.page), autostart: !!t.autostart, running: !!t.running })),
    'extensions:restartTool': async id => { await ctx.call(null, 'custom-tools:start', String(id)); return handlers['extensions:tools'](); },
    'extensions:plugins': async () => ((await ctx.call(null, 'connectors:list'))?.connections || []).map(c => ({ id: str(c.id), name: str(c.name), url: str(c.url), auth: str(c.auth), status: str(c.status, 'connected'), addedAt: Number(c.addedAt) || 0, icon: c.icon || null, iconUri: pluginIcon(c.icon) || pluginIcon(str(c.catalog)) || pluginIcon(str(c.id).split('__')[0]) })),
    'extensions:catalog': async () => { const r = await ctx.call(null, 'connectors:catalog'); return { groups: r?.groups || [], items: (r?.items || []).map(i => ({ ...i, icon: asSmallIcon(i.icon), iconUri: pluginIcon(i.icon) || pluginIcon(i.id) })) }; },
    'extensions:connectPlugin': async input => ctx.call(null, 'connectors:connect', input),
    'push:register': async (input, from) => { if (!from?.push) throw new Error('Push is not available'); return from.push.register(from.device, input); },
  };

  return {
    channels: Object.keys(protocol.channels),
    events: Object.keys(protocol.events),
    async invoke(channel, args, from) {
      if (!Object.hasOwn(protocol.channels, channel) || !handlers[channel]) throw new Error(`Not available on this desktop: ${channel}`);
      return handlers[channel](...(Array.isArray(args) ? args : []), ...(channel === 'push:register' ? [from] : []));
    },
    _handlers: handlers,
  };
}

module.exports = { createMobileApi, _test: { mapTabs, mapAgent, mapChat, mapSchedules, mapOutputs } };
