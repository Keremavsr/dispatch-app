// Move to another computer: all of the user's Dispatch settings in one .dispatch file (a ZIP, like packs).
//   dispatch.json               manifest { format: 'dispatch-settings', version, created, fromOs, fromHost, app, contents, crypto }
//   global/...                  files from ~/.dispatch (ui.json, agents/, teams/, workflows/, skills/, memory, servers.json ...)
//   local-storage.json          the renderer's own settings (language, theme, side panes, skills view)
//   projects/<folder>/...       each recent workspace's .dispatch settings
//   repos.json                  git repos under the projects folder: relative path, origin URL (no credentials), branch
//   secrets.enc                 every password, token and key, AES-256-GCM with a key from scrypt(password)
// Secrets sealed by the system vault (DPAPI / Keychain) are opened on export and sealed again on import:
// a sealed value never opens on another computer. Nothing secret is written to the ZIP in plain text.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const zip = require('./zip.cjs');
const { mergeMemory } = require('./pack.cjs');
const reposLib = require('./repos.cjs');

const FORMAT = 'dispatch-settings', VERSION = 1, EXT = 'dispatch';
const SKIP = new Set(['.git', 'node_modules', '__pycache__', '.venv']);
const SCRYPT = { N: 1 << 15, r: 8, p: 1 };
// ui.json keys that point at programs or devices of the computer they were set on.
const OS_UI_KEYS = ['terminalShell', 'terminalPath', 'terminalArgs', 'terminalCwd', 'voiceMic', 'voiceShortcut'];
// Renderer localStorage keys that travel.
const LOCAL_KEYS = ['dispatch.lang', 'dispatch-theme', 'dispatch-theme-courier', 'dispatch.sidePanes', 'skills-view'];
// Global files copied as they are; folders copied whole.
const GLOBAL_FILES = ['ui.json', 'memory-global.json', 'skills-settings.json'];
const GLOBAL_DIRS = ['agents', 'teams', 'workflows', 'skills'];
// Config files whose sealed fields go into secrets.enc.
const SEALED = { 'servers.json': ['secret', 'passSecret'], 'vpns.json': ['secret'], 'connectors.json': ['secret'], 'local-ai.json': ['key'] };
// Per-project files and folders under <workspace>/.dispatch.
const PROJECT_FILES = ['memory/project.jsonl', 'memory-project.json', 'boss-providers.json', 'boss-visible-templates.json', 'schedules.json', 'intellisense.json'];
const PROJECT_DIRS = ['agents', 'teams', 'workflows', 'skills'];
// Not moved: only their names go in the manifest, so the import can say what to add again.
const TOOL_NAMES = { comfyui: 'ComfyUI', blender: 'Blender', voicestudio: 'VoiceStudio', whisper: 'Whisper', rustxng: 'RustXNG', ddgs: 'DDGS' };

const readJson = (f, d) => { try { return JSON.parse(fs.readFileSync(f, 'utf8')); } catch { return d; } };
const exists = f => { try { fs.statSync(f); return true; } catch { return false; } };
const isDir = f => { try { return fs.statSync(f).isDirectory(); } catch { return false; } };

function files(dir, rel = '', out = []) {
  let list = []; try { list = fs.readdirSync(dir, { withFileTypes: true }); } catch { return out; }
  for (const e of list) {
    if (SKIP.has(e.name)) continue;
    const r = rel ? `${rel}/${e.name}` : e.name;
    if (e.isDirectory()) files(path.join(dir, e.name), r, out); else if (e.isFile()) out.push(r);
  }
  return out;
}

// ── encryption ─────────────────────────────────────────────────────
function deriveKey(password, salt) { return crypto.scryptSync(String(password), salt, 32, { ...SCRYPT, maxmem: 128 * SCRYPT.N * SCRYPT.r * 2 }); }
function encrypt(obj, password) {
  const salt = crypto.randomBytes(16), iv = crypto.randomBytes(12);
  const cipher = crypto.createCipheriv('aes-256-gcm', deriveKey(password, salt), iv);
  const data = Buffer.concat([cipher.update(JSON.stringify(obj), 'utf8'), cipher.final()]);
  return { data, info: { cipher: 'aes-256-gcm', kdf: 'scrypt', ...SCRYPT, salt: salt.toString('base64'), iv: iv.toString('base64'), tag: cipher.getAuthTag().toString('base64') } };
}
function decrypt(data, info, password) {
  try {
    // A full 16-byte tag only: a shortened tag from a tampered file would weaken the check.
    const tag = Buffer.from(info.tag, 'base64'); if (tag.length !== 16) throw new Error('bad tag');
    const decipher = crypto.createDecipheriv('aes-256-gcm', deriveKey(password, Buffer.from(info.salt, 'base64')), Buffer.from(info.iv, 'base64'), { authTagLength: 16 });
    decipher.setAuthTag(tag);
    return JSON.parse(Buffer.concat([decipher.update(data), decipher.final()]).toString('utf8'));
  } catch { throw new Error('Wrong password. Nothing was imported.'); }
}

// ── sealed fields: walk the JSON, pull them out, put them back ────
function pullSealed(value, keys, open, at = '', out = {}, lost = { n: 0 }) {
  if (Array.isArray(value)) value.forEach((v, i) => pullSealed(v, keys, open, `${at}/${i}`, out, lost));
  else if (value && typeof value === 'object') for (const k of Object.keys(value)) {
    const v = value[k];
    if (keys.includes(k) && typeof v === 'string') {
      if (v) { let text = ''; try { text = open(v) || ''; } catch {} if (text) out[`${at}/${k}`] = text; else lost.n++; }
      value[k] = '';
    } else pullSealed(v, keys, open, `${at}/${k}`, out, lost);
  }
  return { out, lost: lost.n };
}
function putAt(obj, pointer, v) {
  const parts = pointer.split('/').slice(1); let o = obj;
  for (const p of parts.slice(0, -1)) { if (!o || typeof o !== 'object') return; o = o[p]; }
  if (o && typeof o === 'object') o[parts.at(-1)] = v;
}

/**
 * Build the settings file. local: the renderer's localStorage values. vault: { open, seal } (safeStorage).
 * extraTools: ids of managed tools in use that tools.json does not list (Whisper).
 * repos: { root, list } from repos.scan(): where each project repo sits, so the new computer can clone it.
 */
function build({ globalDir, password, vault, local = {}, appVersion = '', host = os.hostname(), platform = process.platform, extraTools = [], repos = null }) {
  if (!password || String(password).length < 4) throw new Error('Choose a password of at least 4 characters.');
  const entries = [], secrets = { files: {}, sshKeys: {} };
  const contents = { settings: [], agents: 0, teams: 0, workflows: 0, skills: 0, memory: false, servers: 0, vpns: 0, connectors: 0, customAI: 0, telegram: false, projects: [], secrets: 0, lostSecrets: 0, notMoved: { customTools: [], tools: [], accounts: [] } };
  const add = (name, data) => entries.push({ name, data });
  const G = (...p) => path.join(globalDir, ...p);

  for (const f of GLOBAL_FILES) if (exists(G(f))) { add(`global/${f}`, fs.readFileSync(G(f))); contents.settings.push(f); }
  for (const d of GLOBAL_DIRS) for (const f of files(G(d))) {
    add(`global/${d}/${f}`, fs.readFileSync(G(d, ...f.split('/'))));
    if (d === 'skills') { if (/(^|\/)SKILL\.md$/i.test(f)) contents.skills++; } else contents[d]++;
  }
  if (exists(G('memory', 'global.jsonl'))) { add('global/memory/global.jsonl', fs.readFileSync(G('memory', 'global.jsonl'))); contents.memory = true; }

  for (const [f, keys] of Object.entries(SEALED)) {
    const data = readJson(G(f), null); if (!data) continue;
    const { out, lost } = pullSealed(data, keys, s => vault.open(s));
    for (const [k, v] of Object.entries(out)) secrets.files[`${f}#${k}`] = v;
    contents.lostSecrets += lost;
    if (f === 'servers.json' && Array.isArray(data)) for (const s of data) {
      // The private key itself travels (encrypted); the import writes it to ~/.ssh and points the server at it.
      if (s?.key && s.id && exists(s.key) && !isDir(s.key)) { secrets.sshKeys[s.id] = fs.readFileSync(s.key, 'utf8'); s.key = ''; s.keyMoved = true; }
    }
    const n = Array.isArray(data) ? data.length : Object.keys(data.connections || {}).length;
    contents[{ 'servers.json': 'servers', 'vpns.json': 'vpns', 'connectors.json': 'connectors', 'local-ai.json': 'customAI' }[f]] = n;
    add(`global/${f}`, JSON.stringify(data, null, 2));
  }
  const tg = readJson(G('telegram.json'), null);
  if (tg) { const { token, ...rest } = tg; if (token) secrets.files['telegram.json#/token'] = token; add('global/telegram.json', JSON.stringify(rest, null, 2)); contents.telegram = !!token; }
  const rem = readJson(G('remote.json'), null);
  if (rem) { const { token, target, share, ...rest } = rem; add('global/remote.json', JSON.stringify({ ...rest, share: false }, null, 2)); }

  contents.notMoved.customTools = (readJson(G('custom-tools.json'), []) || []).filter(t => t && t.name).map(t => String(t.name));
  const tools = readJson(G('tools.json'), {}) || {};
  contents.notMoved.tools = [...new Set([...Object.keys(tools), ...extraTools])].filter(id => TOOL_NAMES[id]).map(id => ({ id, name: TOOL_NAMES[id] }));
  const accounts = readJson(G('accounts.json'), {});
  contents.notMoved.accounts = [...new Set(Array.isArray(accounts) ? accounts.map(a => a?.provider).filter(Boolean) : Object.keys(accounts || {}))];

  // Projects: every recent workspace that still exists, by folder name (two of the same name: -2, -3 ...).
  const used = new Set();
  for (const ws of readJson(G('workspaces.json'), []) || []) {
    const dot = path.join(String(ws), '.dispatch');
    if (!isDir(dot)) continue;
    const list = [...PROJECT_FILES.filter(f => exists(path.join(dot, ...f.split('/')))), ...PROJECT_DIRS.flatMap(d => files(path.join(dot, d)).map(f => `${d}/${f}`))];
    if (!list.length) continue;
    const base = path.basename(path.resolve(String(ws))) || 'project';
    let name = base, i = 2; while (used.has(name.toLowerCase())) name = `${base}-${i++}`; used.add(name.toLowerCase());
    for (const f of list) add(`projects/${name}/${f}`, fs.readFileSync(path.join(dot, ...f.split('/'))));
    contents.projects.push({ name, folder: base, from: path.resolve(String(ws)), files: list.length });
  }

  const keep = Object.fromEntries(LOCAL_KEYS.filter(k => typeof local?.[k] === 'string').map(k => [k, local[k]]));
  add('local-storage.json', JSON.stringify(keep, null, 2));

  const repoList = reposLib.clean(repos?.list);
  // Custom tools that run inside one of these repos travel with it: repo + folder inside it, never the absolute path.
  const repoTools = repoList.length && repos.root ? toolsInRepos(readJson(G('custom-tools.json'), []), repos.root, repoList) : [];
  if (repoTools.length) { const moved = new Set(repoTools.map(t => t.id)); contents.notMoved.customTools = (readJson(G('custom-tools.json'), []) || []).filter(t => t && t.name && !moved.has(t.id)).map(t => String(t.name)); contents.repoTools = repoTools.map(t => t.name); }
  if (repoList.length) { add('repos.json', JSON.stringify({ root: String(repos.root || ''), repos: repoList, tools: repoTools }, null, 2)); contents.repos = repoList.filter(r => !r.local).length; contents.localRepos = repoList.filter(r => r.local).map(r => r.path); }

  contents.secrets = Object.keys(secrets.files).length + Object.keys(secrets.sshKeys).length;
  const { data, info } = encrypt(secrets, password);
  add('secrets.enc', data);
  const manifest = { format: FORMAT, version: VERSION, created: new Date().toISOString(), fromOs: platform, fromHost: String(host || ''), app: appVersion, contents, crypto: info };
  entries.unshift({ name: 'dispatch.json', data: JSON.stringify(manifest, null, 2) });
  return { buffer: zip.write(entries), manifest };
}

/** The manifest of a .dispatch file, or null when it is not one. */
function peek(buffer) {
  try { const e = zip.read(buffer).find(x => x.name === 'dispatch.json'); return e ? JSON.parse(e.data.toString('utf8')) : null; } catch { return null; }
}

function open(buffer) {
  const entries = zip.read(buffer);
  const byName = new Map(entries.map(e => [e.name, e.data]));
  let manifest; try { manifest = JSON.parse(byName.get('dispatch.json').toString('utf8')); } catch { throw new Error('This file is not a Dispatch settings file.'); }
  if (manifest.format === 'dispatch-pack') throw new Error('This is a workspace pack, not a settings file. Open it in Share > Import.');
  if (manifest.format !== FORMAT) throw new Error('This file is not a Dispatch settings file.');
  if (manifest.version > VERSION) throw new Error('This file was made by a newer Dispatch. Update Dispatch to open it.');
  if (!byName.has('secrets.enc') || !manifest.crypto?.salt) throw new Error('This settings file is damaged (secrets.enc is missing).');
  return { manifest, entries, byName };
}

/** A summary for the import screen. */
function describe(pkg) {
  const m = pkg.manifest;
  return { created: m.created, fromOs: m.fromOs, fromHost: m.fromHost, app: m.app, sameOs: m.fromOs === process.platform, contents: m.contents };
}

// ── writing ────────────────────────────────────────────────────────
function write(file, data) { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, data); }
// A different file already there is kept next to it as <name>.bak; the imported one wins.
function writeKeep(file, data, done) {
  const buf = Buffer.isBuffer(data) ? data : Buffer.from(String(data), 'utf8');
  if (exists(file)) { const old = fs.readFileSync(file); if (old.equals(buf)) return; fs.writeFileSync(`${file}.bak`, old); done.backups.push(file); }
  write(file, buf);
}
// Lists of { id } merge by id (the imported item wins); { connections: {} } merges by key; anything else is replaced.
function mergeConfig(mine, theirs) {
  if (Array.isArray(mine) && Array.isArray(theirs)) { const ids = new Set(theirs.map(x => x?.id ?? x?.model).filter(Boolean)); return [...mine.filter(x => !ids.has(x?.id ?? x?.model)), ...theirs]; }
  if (mine?.connections && theirs?.connections) return { ...mine, ...theirs, connections: { ...mine.connections, ...theirs.connections } };
  return theirs;
}
function writeConfig(file, data, done) {
  const mine = readJson(file, null);
  const next = mine ? mergeConfig(mine, data) : data;
  if (mine && JSON.stringify(mine) !== JSON.stringify(next)) { fs.writeFileSync(`${file}.bak`, fs.readFileSync(file)); done.backups.push(file); }
  write(file, JSON.stringify(next, null, 2));
}

/** Apply one project's files (rel path under .dispatch -> Buffer) to a workspace's .dispatch folder. */
async function applyProject(items, workspace, note = 'another computer') {
  const dot = path.join(workspace, '.dispatch'), done = { files: 0, backups: [], schedules: 0 };
  for (const [rel, data] of items) {
    const file = path.join(dot, ...rel.split('/'));
    if (rel === 'memory/project.jsonl') { await mergeMemory(file, data.toString('utf8')); done.files++; continue; }
    if (rel === 'schedules.json') {
      // Added paused, like packs: the user turns each one on after reading it.
      let theirs = []; try { theirs = JSON.parse(data.toString('utf8')); } catch {}
      const mine = readJson(file, []), ids = new Set((Array.isArray(mine) ? mine : []).map(s => s.id));
      const added = (Array.isArray(theirs) ? theirs : []).filter(s => s && s.id && s.task && !ids.has(s.id)).map(s => ({ ...s, status: 'paused', runs: 0, last: 0, lastNote: `Imported from ${note}` }));
      write(file, JSON.stringify([...(Array.isArray(mine) ? mine : []), ...added], null, 2)); done.schedules += added.length; done.files++; continue;
    }
    if (/^skills\/sources\.json$/.test(rel)) { let t = {}; try { t = JSON.parse(data.toString('utf8')); } catch {} write(file, JSON.stringify({ ...readJson(file, {}), ...t }, null, 2)); done.files++; continue; }
    writeKeep(file, data, done); done.files++;
  }
  return done;
}

const pendingRoot = globalDir => path.join(globalDir, 'import-pending');
const PENDING_META = '.dispatch-import.json';

/**
 * Apply a settings file. projectsRoot: optional folder that holds the projects on this computer.
 * home: where ~/.ssh is. Wrong password: throws before anything is written.
 */
async function apply(pkg, { globalDir, password, vault, projectsRoot = '', home = os.homedir(), platform = process.platform, cloneRepos = true }) {
  const m = pkg.manifest;
  const secrets = decrypt(pkg.byName.get('secrets.enc'), m.crypto, password);
  const done = { settings: 0, files: 0, secrets: 0, sshKeys: [], backups: [], projects: { imported: [], pending: [] }, schedules: 0 };
  const G = (...p) => path.join(globalDir, ...p);
  const sameOs = m.fromOs === platform;
  const fromZip = name => { try { return JSON.parse(pkg.byName.get(name).toString('utf8')); } catch { return null; } };

  for (const e of pkg.entries) {
    if (!e.name.startsWith('global/')) continue;
    const rel = e.name.slice(7), file = G(...rel.split('/'));
    if (rel === 'ui.json') {
      const theirs = fromZip(e.name) || {};
      if (!sameOs) for (const k of OS_UI_KEYS) delete theirs[k];
      const mine = readJson(file, {});
      // On another OS this computer's own terminal and microphone stay as they are.
      const keepMine = sameOs ? {} : Object.fromEntries(OS_UI_KEYS.filter(k => k in mine).map(k => [k, mine[k]]));
      write(file, JSON.stringify({ ...mine, ...theirs, ...keepMine }, null, 2)); done.settings++; continue;
    }
    if (rel === 'memory/global.jsonl') { await mergeMemory(file, e.data.toString('utf8')); done.files++; continue; }
    if (rel === 'skills/sources.json') { write(file, JSON.stringify({ ...readJson(file, {}), ...(fromZip(e.name) || {}) }, null, 2)); done.files++; continue; }
    if (SEALED[rel]) {
      const data = fromZip(e.name); if (!data) continue;
      for (const [k, v] of Object.entries(secrets.files || {})) if (k.startsWith(`${rel}#`)) { putAt(data, k.slice(rel.length + 1), vault.seal(v)); done.secrets++; }
      if (rel === 'servers.json' && Array.isArray(data)) for (const s of data) {
        const key = s && secrets.sshKeys?.[s.id];
        if (s) delete s.keyMoved;
        if (!key) continue;
        const sshDir = path.join(home, '.ssh'); fs.mkdirSync(sshDir, { recursive: true, mode: 0o700 }); try { fs.chmodSync(sshDir, 0o700); } catch {}
        const keyFile = path.join(sshDir, `dispatch-${String(s.id).replace(/[^A-Za-z0-9_-]/g, '')}`);
        if (exists(keyFile) && fs.readFileSync(keyFile, 'utf8') !== key) { fs.copyFileSync(keyFile, `${keyFile}.bak`); done.backups.push(keyFile); }
        fs.writeFileSync(keyFile, key, { mode: 0o600 }); try { fs.chmodSync(keyFile, 0o600); } catch {}
        s.key = keyFile; done.sshKeys.push(keyFile);
      }
      writeConfig(file, data, done); done.settings++; continue;
    }
    if (rel === 'telegram.json') {
      const data = fromZip(e.name) || {}; const token = secrets.files?.['telegram.json#/token'];
      if (token) { data.token = token; done.secrets++; }
      writeKeep(file, JSON.stringify(data, null, 2), done); done.settings++; continue;
    }
    if (rel === 'remote.json') {
      // A new link is made on this computer: its own token and target stay, sharing starts off.
      const mine = readJson(file, {}); write(file, JSON.stringify({ ...(fromZip(e.name) || {}), ...(mine.token ? { token: mine.token } : {}), ...(mine.target ? { target: mine.target } : {}), share: false }, null, 2)); done.settings++; continue;
    }
    if (GLOBAL_FILES.includes(rel)) { writeKeep(file, e.data, done); done.settings++; continue; }
    writeKeep(file, e.data, done); done.files++;
  }

  // Projects: the original folder if it is here (same computer or same paths), else <projectsRoot>/<folder>, else pending.
  // Two projects of the same folder name: the first takes the folder, the next waits.
  const taken = new Set();
  for (const p of m.contents?.projects || []) {
    const prefix = `projects/${p.name}/`;
    const items = pkg.entries.filter(e => e.name.startsWith(prefix)).map(e => [e.name.slice(prefix.length), e.data]);
    if (!items.length) continue;
    const target = [sameOs && p.from, projectsRoot && path.join(projectsRoot, p.folder || p.name)].find(t => t && isDir(t) && !taken.has(path.resolve(t).toLowerCase()));
    if (target) {
      taken.add(path.resolve(target).toLowerCase());
      const r = await applyProject(items, target, m.fromHost || 'another computer');
      done.backups.push(...r.backups); done.schedules += r.schedules;
      done.projects.imported.push({ name: p.folder || p.name, path: target });
    } else {
      const dir = path.join(pendingRoot(globalDir), p.name);
      fs.rmSync(dir, { recursive: true, force: true });
      for (const [rel, data] of items) write(path.join(dir, ...rel.split('/')), data);
      write(path.join(dir, PENDING_META), JSON.stringify({ folder: p.folder || p.name, from: p.from, host: m.fromHost || '', at: new Date().toISOString() }, null, 2));
      done.projects.pending.push({ name: p.folder || p.name });
    }
  }

  let local = {}; try { local = JSON.parse(pkg.byName.get('local-storage.json').toString('utf8')); } catch {}
  done.local = Object.fromEntries(Object.entries(local).filter(([k, v]) => LOCAL_KEYS.includes(k) && typeof v === 'string'));
  const report = { at: new Date().toISOString(), fromOs: m.fromOs, fromHost: m.fromHost, sameOs, projects: done.projects, notMoved: m.contents?.notMoved || { customTools: [], tools: [], accounts: [] }, lostSecrets: m.contents?.lostSecrets || 0 };
  // Repos to clone: listed in the setup list, cloned there when the user says so.
  const repoFile = fromZip('repos.json');
  if (repoFile && cloneRepos) report.repos = { root: projectsRoot, list: reposLib.clean(repoFile.repos), tools: cleanTools(repoFile.tools) };
  // Not cloning: tools that came with a repo are listed to add again by hand.
  else if (repoFile) report.notMoved = { ...report.notMoved, customTools: [...(report.notMoved.customTools || []), ...cleanTools(repoFile.tools).map(t => t.name)] };
  write(G('settings-import.json'), JSON.stringify(report, null, 2));
  return { ...done, report };
}

/** Projects still waiting for their folder on this computer. */
function pending(globalDir) {
  const root = pendingRoot(globalDir);
  let list = []; try { list = fs.readdirSync(root, { withFileTypes: true }).filter(e => e.isDirectory()); } catch {}
  return list.map(e => ({ dir: path.join(root, e.name), ...(readJson(path.join(root, e.name, PENDING_META), {}) || {}) })).map(p => ({ ...p, folder: p.folder || path.basename(p.dir) }));
}

/** Called when a workspace opens: settings waiting for a folder of this name are applied, then removed. */
async function applyPending({ globalDir, workspace, folder = '' }) {
  // folder: the project's name on the old computer, when the folder here is named differently.
  const name = (folder || path.basename(path.resolve(workspace))).toLowerCase();
  const hit = pending(globalDir).find(p => p.folder.toLowerCase() === name);
  if (!hit) return null;
  const items = files(hit.dir).filter(f => f !== PENDING_META).map(f => [f, fs.readFileSync(path.join(hit.dir, ...f.split('/')))]);
  const r = await applyProject(items, workspace, hit.host || 'another computer');
  fs.rmSync(hit.dir, { recursive: true, force: true });
  try { if (!fs.readdirSync(pendingRoot(globalDir)).length) fs.rmdirSync(pendingRoot(globalDir)); } catch {}
  return { folder: hit.folder, ...r };
}

function fileName(d = new Date()) { const p = n => String(n).padStart(2, '0'); return `Dispatch settings ${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}.${EXT}`; }

/**
 * Clone repos one by one into <root>/<path>; onStatus({ path, status, error, auth, target }) after each step.
 * A project whose settings waited for its folder gets them right after its clone.
 */
async function cloneRepos({ globalDir, root, list, tools = [], onStatus = () => {} }) {
  // A repo already anywhere under root (same origin, any layout) is not cloned again: its settings go to that folder.
  const found = await adoptExisting({ globalDir, root, list, tools });
  const repos = reposLib.clean(list).filter(r => !r.local && !found.some(f => f.path === r.path));
  const out = [...found]; for (const f of found) onStatus(f);
  for (const r of repos) onStatus({ path: r.path, status: 'waiting' });
  for (const r of repos) {
    onStatus({ path: r.path, status: 'cloning' });
    let res; try { res = await reposLib.clone(r, root); } catch (e) { res = { status: 'failed', error: e.message }; }
    if (res.status === 'done' || res.status === 'here') { await applyPending({ globalDir, workspace: res.target, folder: path.posix.basename(r.path) }).catch(() => null); res.tools = registerTools({ globalDir, repo: r.path, folder: res.target, tools }); }
    const row = { path: r.path, ...res }; out.push(row); onStatus(row);
  }
  return out;
}

/**
 * Repos of the list that already exist under root (matched by origin, wherever they sit): rows
 * { path, status: 'here', at, target }. The project's waiting Dispatch settings are applied to that folder.
 */
async function adoptExisting({ globalDir, root, list, tools = [] }) {
  if (!root || !isDir(root)) return [];
  const have = await reposLib.existing(root), out = [];
  for (const r of reposLib.clean(list).filter(x => !x.local)) {
    const at = have.get(reposLib.repoKey(r.url)); if (!at) continue;
    const target = path.join(root, ...at.split('/'));
    await applyPending({ globalDir, workspace: target, folder: path.posix.basename(r.path) }).catch(() => null);
    out.push({ path: r.path, status: 'here', at, target, tools: registerTools({ globalDir, repo: r.path, folder: target, tools }) });
  }
  return out;
}

// ── custom tools that live in a repo ────────────────────────────────
const TOOL_FIELDS = ['id', 'name', 'command', 'note', 'page', 'autostart', 'agents', 'stopped'];
const inside = (dir, root) => { const rel = path.relative(root, dir); return rel === '' || (!!rel && !rel.startsWith('..') && !path.isAbsolute(rel)); };
function toolsInRepos(list, root, repos) {
  const out = [];
  for (const t of Array.isArray(list) ? list : []) {
    if (!t?.id || !t.name || !t.cwd) continue;
    const cwd = path.resolve(String(t.cwd));
    // The deepest repo that holds the folder (a repo inside another folder's repo wins).
    const hit = repos.filter(r => !r.local).map(r => ({ r, dir: path.resolve(root, ...r.path.split('/')) })).filter(x => inside(cwd, x.dir)).sort((a, b) => b.dir.length - a.dir.length)[0];
    if (!hit) continue;
    const sub = path.relative(hit.dir, cwd).split(path.sep).join('/');
    out.push({ ...Object.fromEntries(TOOL_FIELDS.filter(k => t[k] !== undefined).map(k => [k, t[k]])), repo: hit.r.path, sub });
  }
  return out;
}
function cleanTools(list) {
  return (Array.isArray(list) ? list : []).filter(t => t && typeof t.id === 'string' && typeof t.name === 'string' && typeof t.repo === 'string').map(t => ({
    id: t.id.toLowerCase().replace(/[^a-z0-9-]+/g, '-').slice(0, 40) || 'tool', name: t.name.slice(0, 60), command: String(t.command || ''), note: String(t.note || '').slice(0, 4000),
    ...(typeof t.page === 'string' && t.page ? { page: t.page } : {}), autostart: !!t.autostart, agents: t.agents !== false, ...(t.stopped ? { stopped: true } : {}),
    repo: t.repo, sub: String(t.sub || '').replace(/\\/g, '/').split('/').filter(s => s && s !== '.' && s !== '..').join('/'),
  }));
}
/**
 * A command that runs the same on any OS, or null: no .exe/.bat/.cmd/.ps1, no drive letter, no UNC path.
 * Backslashes in a relative path become '/' (node scripts\start.js -> node scripts/start.js).
 */
function portableCommand(command) {
  const c = String(command || '').trim();
  if (!c || /\b[A-Za-z]:[\\/]/.test(c) || /(^|\s|")\\\\/.test(c) || /\.(exe|bat|cmd|ps1)\b/i.test(c)) return null;
  return c.replace(/\\/g, '/');
}
/** Register the repo's tools again with cwd = <folder>/<sub>. Returns [{ id, name, status: 'added' | 'manual', command }]. */
function registerTools({ globalDir, repo, folder, tools }) {
  const mine = cleanTools(tools).filter(t => t.repo === repo);
  if (!mine.length) return [];
  const file = path.join(globalDir, 'custom-tools.json');
  let items = readJson(file, []); if (!Array.isArray(items)) items = [];
  const out = [];
  for (const t of mine) {
    const command = t.command ? portableCommand(t.command) : '';
    if (command === null) { out.push({ id: t.id, name: t.name, status: 'manual', command: t.command }); continue; }
    const cwd = path.join(folder, ...t.sub.split('/').filter(Boolean));
    if (!isDir(cwd)) { out.push({ id: t.id, name: t.name, status: 'manual', command: t.command }); continue; }
    const { repo: _r, sub: _s, ...rest } = t;
    const tool = { ...rest, command, cwd, autostart: !!t.autostart && !!command };
    items = [...items.filter(x => x?.id !== t.id), tool];
    out.push({ id: t.id, name: t.name, status: 'added', command });
  }
  write(file, JSON.stringify(items, null, 2));
  return out;
}

/** Where each repo tool stands: added (registered here), manual (not portable: add it again by hand), waiting (repo not here yet). */
function repoToolsState({ globalDir, tools }) {
  const have = new Map((readJson(path.join(globalDir, 'custom-tools.json'), []) || []).filter(x => x?.id).map(x => [x.id, x]));
  return cleanTools(tools).map(t => {
    const status = t.command && portableCommand(t.command) === null ? 'manual' : have.get(t.id)?.cwd && isDir(have.get(t.id).cwd) ? 'added' : 'waiting';
    return { id: t.id, name: t.name, command: t.command, repo: t.repo, status };
  });
}

/** Repos listed in a settings file (for the import dialog). */
function repoList(pkg) { try { return reposLib.clean(JSON.parse(pkg.byName.get('repos.json').toString('utf8')).repos); } catch { return []; } }

module.exports = { repoList, cloneRepos, adoptExisting, registerTools, repoToolsState, portableCommand, toolsInRepos, FORMAT, VERSION, EXT, OS_UI_KEYS, LOCAL_KEYS, TOOL_NAMES, build, peek, open, describe, apply, pending, applyPending, fileName, _test: { encrypt, decrypt, pullSealed } };
