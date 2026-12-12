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
// The settings without any entry of ours; groups and events left empty by that are dropped, everything else stays.
function without(data) {
  const out = { ...data };
  if (!out.hooks) return out;
  const hooks = {};
  for (const [event, groups] of Object.entries(out.hooks)) {
    if (!Array.isArray(groups)) { hooks[event] = groups; continue; }
    const kept = [];
    for (const g of groups) {
      if (!g || typeof g !== 'object' || !Array.isArray(g.hooks)) { kept.push(g); continue; }
      const inner = g.hooks.filter(h => !(h && typeof h.command === 'string' && OURS.test(h.command)));
      if (inner.length === g.hooks.length) kept.push(g); else if (inner.length) kept.push({ ...g, hooks: inner });
    }
    if (kept.length) hooks[event] = kept;
  }
  if (Object.keys(hooks).length) out.hooks = hooks; else delete out.hooks;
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

function create({ home, env, bin, now = () => new Date() } = {}) {
  const files = () => paths({ home, env });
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
  // Writes the new settings, keeping a copy of the old file first; a symlinked settings file is written at its target.
  function write(file, before, data) {
    let target = file; try { target = fs.realpathSync(file); } catch {}
    let backup = null;
    if (before != null) { backup = `${target}.dispatch-yedek-${stampNow(now())}`; let n = 2; while (fs.existsSync(backup)) backup = `${target}.dispatch-yedek-${stampNow(now())}-${n++}`; fs.writeFileSync(backup, before, { mode: 0o600 }); }
    const eol = before && before.includes('\r\n') ? '\r\n' : '\n';
    atomicWrite(target, JSON.stringify(data, null, 2).replace(/\n/g, eol) + eol);
    return backup;
  }
  function apply(clients, change) {
    const f = files(), done = {};
    const list = [].concat(clients || ['claude', 'codex']).filter(c => EVENTS[c]);
    if (!list.length) throw new Error('Choose claude, codex or both.');
    // read and check every file before writing any
    const loaded = list.map(c => [c, readConfig(f[c])]);
    for (const [c, { text, data }] of loaded) {
      const next = change(data, c);
      if (JSON.stringify(next) === JSON.stringify(data) && text != null) { done[c] = { file: f[c], changed: false }; continue; }
      if (text == null && !Object.keys(next).length) { done[c] = { file: f[c], changed: false }; continue; }
      done[c] = { file: f[c], changed: true, backup: write(f[c], text, next) };
    }
    return { ...done, status: status() };
  }
  function install(clients) {
    const b = binPath();
    if (!b || !path.isAbsolute(b) || !fs.existsSync(b)) throw new Error('The Dispatch command line tool (dispatch) was not found next to the app, so the hooks would not run.');
    return apply(clients, (data, c) => withOurs(data, c, b));
  }
  const uninstall = clients => apply(clients, data => without(data));
  return { status, install, uninstall, paths: files };
}

module.exports = { create, paths, command, without, withOurs, installedEvents, codexFeature, OURS, EVENTS };
