// Hooks that let Claude Code and Codex sessions opened outside Dispatch use the vault (off until the user installs them).
// Adapted from avenoxai/avenoxbeyin (MIT; see desktop/THIRD_PARTY_LICENSES.md): the idea of its global bridge
// (hook entries added to the client's own settings, a backup first, other hooks kept, a clean uninstall). No code
// taken. Here the hook command is Dispatch's own CLI: `dispatch beyin hook session-start` prints where the vault
// and this folder's project notes are; `dispatch beyin hook stop` queues a session trace that the app writes into
// daily/ (vault-capture.cjs). Sessions Dispatch starts itself are skipped by the CLI (DISPATCH_AGENT is set).
//
// Files: Claude Code ~/.claude/settings.json (or $CLAUDE_CONFIG_DIR/settings.json); Codex ~/.codex/hooks.json (or
// $CODEX_HOME/hooks.json). Before a file is changed a copy is kept next to it ("<file>.dispatch-yedek-<time>");
// a file that does not parse is never touched. Codex also needs hooks switched on in its config.toml; that file
// is only read, and the status says when the switch is missing.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const { atomicWrite } = require('./vault.cjs');

const EVENTS = {
  claude: [['SessionStart', 'session-start', 15], ['Stop', 'stop', 10], ['SessionEnd', 'session-end', 10]],
  codex: [['SessionStart', 'session-start', 15], ['Stop', 'stop', 10]],
};
// Our entries are recognized by their command, whatever path the CLI had when they were written.
const OURS = /(^|[\s"'/\\])dispatch(\.exe)?["']?\s+beyin\s+hook\s+(session-start|stop|session-end)\b/i;
const pad = n => String(n).padStart(2, '0');
const stampNow = (d = new Date()) => `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`;

function paths({ home = os.homedir(), env = process.env } = {}) {
  const claudeDir = env.CLAUDE_CONFIG_DIR || path.join(home, '.claude'), codexDir = env.CODEX_HOME || path.join(home, '.codex');
  return { claude: path.join(claudeDir, 'settings.json'), codex: path.join(codexDir, 'hooks.json'), codexConfig: path.join(codexDir, 'config.toml') };
}
// The command line a hook runs: the CLI by absolute path (forward slashes work in cmd, PowerShell and sh), quoted.
function command(bin, event, client) {
  const b = String(bin).replace(/\\/g, '/');
  if (/["\r\n]/.test(b)) throw new Error('The Dispatch CLI path cannot be used in a hook command.');
  return `"${b}" beyin hook ${event} --client ${client}`;
}
function readConfig(file) {
  let text = null; try { text = fs.readFileSync(file, 'utf8'); } catch (e) { if (e.code !== 'ENOENT') throw e; }
  if (text == null || !text.trim()) return { text, data: {} };
  let data; try { data = JSON.parse(text.replace(/^﻿/, '')); } catch { throw new Error(`${file} is not valid JSON; it was left as it is. Fix it, then try again.`); }
  if (!data || typeof data !== 'object' || Array.isArray(data)) throw new Error(`${file} does not hold a JSON object; it was left as it is.`);
  if (data.hooks != null && (typeof data.hooks !== 'object' || Array.isArray(data.hooks))) throw new Error(`"hooks" in ${file} is not an object; it was left as it is.`);
  return { text, data };
}
// The settings without any entry of ours. A group or event is dropped only when removing our entries emptied it;
// what the user had (an empty event list included) stays as it was. keep: events (and the hooks object) the file
// had before the install, kept even when they end up empty.
function without(data, keep) {
  const out = { ...data };
  if (!out.hooks) return out;
  const hooks = {};
  for (const [event, groups] of Object.entries(out.hooks)) {
    if (!Array.isArray(groups)) { hooks[event] = groups; continue; }
    if (!groups.some(g => g && Array.isArray(g.hooks) && g.hooks.some(h => h && typeof h.command === 'string' && OURS.test(h.command)))) { hooks[event] = groups; continue; }
    const kept = [];
    for (const g of groups) {
      if (!g || typeof g !== 'object' || !Array.isArray(g.hooks)) { kept.push(g); continue; }
      const inner = g.hooks.filter(h => !(h && typeof h.command === 'string' && OURS.test(h.command)));
      if (inner.length === g.hooks.length) kept.push(g); else if (inner.length) kept.push({ ...g, hooks: inner });
    }
    if (kept.length || (keep && keep.events.includes(event))) hooks[event] = kept;
  }
  if (Object.keys(hooks).length || !Object.keys(out.hooks).length || (keep && keep.hooks)) out.hooks = hooks; else delete out.hooks;
  return out;
}
function withOurs(data, client, bin) {
  const out = without(data);
  out.hooks = { ...(out.hooks || {}) };
  for (const [event, name, timeout] of EVENTS[client]) out.hooks[event] = [...(out.hooks[event] || []), { hooks: [{ type: 'command', command: command(bin, name, client), timeout }] }];
  return out;
}
const installedEvents = data => Object.entries(data.hooks || {}).filter(([, gs]) => Array.isArray(gs) && gs.some(g => g && Array.isArray(g.hooks) && g.hooks.some(h => h && typeof h.command === 'string' && OURS.test(h.command)))).map(([e]) => e);
// Codex runs hooks only with the feature on: "hooks = true" (or the older "codex_hooks = true") under [features].
function codexFeature(file) {
  let text; try { text = fs.readFileSync(file, 'utf8'); } catch { return false; }
  let table = '';
  for (const line of text.split(/\r?\n/)) {
    const t = line.match(/^\s*\[\s*([^\]]+?)\s*\]\s*(#.*)?$/); if (t) { table = t[1].replace(/["']/g, ''); continue; }
    if (table === 'features' && /^\s*(codex_)?hooks\s*=\s*true\b/.test(line)) return true;
    if (!table && /^\s*features\.(codex_)?hooks\s*=\s*true\b/.test(line)) return true;
  }
  return false;
}

function create({ home, env, bin, stateDir, now = () => new Date(), writeFile = atomicWrite } = {}) {
  const files = () => paths({ home, env });
  // What each install found and wrote, so an uninstall can give back exactly the file that was there before.
  const stateFile = () => path.join(stateDir || path.join(home || os.homedir(), '.dispatch'), 'vault-hooks-state.json');
  const readState = () => { try { const v = JSON.parse(fs.readFileSync(stateFile(), 'utf8')); return v && typeof v === 'object' ? v : {}; } catch { return {}; } };
  const saveState = st => { fs.mkdirSync(path.dirname(stateFile()), { recursive: true }); atomicWrite(stateFile(), JSON.stringify(st, null, 2)); };
  const binPath = () => (typeof bin === 'function' ? bin() : bin);
  function status() {
    const f = files(), out = {};
    for (const client of ['claude', 'codex']) {
      let events = [], error = null;
      try { events = installedEvents(readConfig(f[client]).data); } catch (e) { error = e.message; }
      out[client] = { file: f[client], installed: events.length > 0, events, ...(error ? { error } : {}) };
    }
    out.codex.hooksFeature = codexFeature(f.codexConfig);
    out.codex.config = f.codexConfig;
    return out;
  }
  const targetOf = file => { try { return fs.realpathSync(file); } catch { return file; } };
  const backupOf = (target, text) => { let b = `${target}.dispatch-yedek-${stampNow(now())}`, n = 2; while (fs.existsSync(b)) b = `${target}.dispatch-yedek-${stampNow(now())}-${n++}`; fs.writeFileSync(b, text, { mode: 0o600 }); return b; };
  const render = (data, like) => { const eol = like && like.includes('\r\n') ? '\r\n' : '\n'; return JSON.stringify(data, null, 2).replace(/\n/g, eol) + eol; };
  const hasOurs = data => installedEvents(data).length > 0;
  // Every file is read and checked before any is written.
  const load = clients => {
    const list = [].concat(clients || ['claude', 'codex']).filter(c => EVENTS[c]);
    if (!list.length) throw new Error('Choose claude, codex or both.');
    const f = files();
    return list.map(c => ({ c, file: f[c], ...readConfig(f[c]) }));
  };
  const readRaw = file => { try { return fs.readFileSync(file, 'utf8'); } catch (e) { if (e.code === 'ENOENT') return null; throw e; } };
  // A record is saved (pending) before its settings file is written, and cleared after. A pending record left by a
  // run that stopped halfway is settled by looking at the file: our bytes there -> the write happened; the old bytes
  // (or no file, when there was none) -> it never happened and the record goes; anything else -> someone edited the
  // file since, the record stays and an uninstall takes out only our entries.
  function settle(state) {
    let changed = false;
    for (const [c, rec] of Object.entries(state)) {
      if (!rec || !rec.pending) continue;
      let cur; try { cur = readRaw(targetOf(rec.file)); } catch { continue; }
      if (cur !== rec.after && (rec.existed ? cur === rec.before : cur == null)) delete state[c];
      else delete rec.pending;
      changed = true;
    }
    if (changed) saveState(state);
    return state;
  }
  function install(clients) {
    const b = binPath();
    if (!b || !path.isAbsolute(b) || !fs.existsSync(b)) throw new Error('The Dispatch command line tool (dispatch) was not found next to the app, so the hooks would not run.');
    const state = settle(readState()), done = {}, written = [];
    try {
      for (const { c, file, text, data } of load(clients)) {
        const next = render(withOurs(data, c, b), text);
        if (text === next) { done[c] = { file, changed: false }; continue; }
        const rec = state[c];
        // the file as it was without us: kept from the first install while nobody touched the file since; otherwise
        // the current file (without any older entries of ours) becomes the new starting point
        const base = rec && rec.file === file && text === rec.after ? { existed: rec.existed, before: rec.before }
          : hasOurs(data) ? { existed: true, before: render(without(data), text) } : { existed: text != null, before: text };
        const target = targetOf(file);
        // the way back is on disk before the settings change
        state[c] = { file, ...base, after: next, pending: true }; saveState(state);
        written.push({ c, target, text, next, prev: rec });
        const backup = text != null ? backupOf(target, text) : null;
        writeFile(target, next);
        delete state[c].pending; saveState(state);
        done[c] = { file, changed: true, backup };
      }
    } catch (e) {
      // A half install is undone without ever overwriting the user: a file that still holds exactly the bytes this
      // call wrote gets its old bytes back (or goes, if the call created it); a file changed since (the user saved a
      // setting meanwhile) keeps that change and loses only our entries; a file this call never reached is left alone.
      for (const w of written.reverse()) {
        try {
          const cur = readRaw(w.target);
          if (cur === w.next) { if (w.text == null) fs.unlinkSync(w.target); else writeFile(w.target, w.text); if (w.prev) state[w.c] = w.prev; else delete state[w.c]; }
          else if (cur === w.text) { if (w.prev) state[w.c] = w.prev; else delete state[w.c]; }
          else if (cur != null) {
            const data = JSON.parse(cur.replace(/^\uFEFF/, ''));
            if (hasOurs(data)) {
              let was = null; try { was = w.text ? JSON.parse(w.text.replace(/^\uFEFF/, '')) : null; } catch {}
              const keep = was && typeof was === 'object' ? { hooks: !!was.hooks, events: Object.keys(was.hooks || {}) } : null;
              backupOf(w.target, cur); writeFile(w.target, render(without(data, keep), cur));
            }
            delete state[w.c];
          } else delete state[w.c];
        } catch { if (state[w.c]) delete state[w.c].pending; } // could not settle it: the record stays, an uninstall finishes the job
      }
      try { saveState(state); } catch {}
      throw new Error(`Nothing was installed (every changed file was put back): ${e.message}`);
    }
    return { ...done, status: status() };
  }
  // Untouched since the install: the old bytes come back, or the file goes away if the install created it.
  // Edited since: only our entries are taken out, the user's edits stay (a copy of the file is kept first).
  // The record goes only after its file is done.
  function uninstall(clients) {
    const state = settle(readState()), done = {};
    for (const { c, file, text, data } of load(clients)) {
      const rec = state[c] && state[c].file === file ? state[c] : null, target = targetOf(file);
      if (rec && text != null && text === rec.after) {
        if (rec.existed) writeFile(target, rec.before); else fs.unlinkSync(target);
        done[c] = { file, changed: true, backup: null, restored: rec.existed ? 'previous file' : 'no file' };
      } else if (text != null && hasOurs(data)) {
        let was = null; try { was = rec && rec.before ? JSON.parse(rec.before.replace(/^\uFEFF/, '')) : null; } catch {}
        const keep = was && typeof was === 'object' ? { hooks: !!was.hooks, events: Object.keys(was.hooks || {}) } : null;
        const backup = backupOf(target, text);
        writeFile(target, render(without(data, keep), text));
        done[c] = { file, changed: true, backup, restored: 'our entries removed' };
      } else done[c] = { file, changed: false };
      if (state[c]) { delete state[c]; saveState(state); }
    }
    return { ...done, status: status() };
  }
  return { status, install, uninstall, paths: files };
}

module.exports = { create, paths, command, without, withOurs, installedEvents, codexFeature, OURS, EVENTS };
