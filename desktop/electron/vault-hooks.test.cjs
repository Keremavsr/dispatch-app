const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const H = require('./vault-hooks.cjs');

const tmp = n => fs.mkdtempSync(path.join(os.tmpdir(), `dispatch-hooks-${n}-`));
const put = (file, text) => { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, text); return file; };
const bin = () => put(path.join(tmp('bin'), 'Dispatch App', process.platform === 'win32' ? 'dispatch.exe' : 'dispatch'), '');

// The user's own settings: other hooks (one in the same event), other keys, CRLF.
const ORIGINAL = { model: 'opus', permissions: { allow: ['Bash(git status)'] }, hooks: { SessionStart: [{ matcher: 'startup', hooks: [{ type: 'command', command: 'node C:/Users/x/.claude/hooks/kendi.js' }] }], PreToolUse: [{ matcher: 'Bash', hooks: [{ type: 'command', command: 'echo pre' }] }] } };

test('install keeps the user\'s settings and hooks, backs up first, is idempotent; uninstall restores them', () => {
  const home = tmp('home'), file = put(path.join(home, '.claude', 'settings.json'), JSON.stringify(ORIGINAL, null, 2).replace(/\n/g, '\r\n'));
  const before = fs.readFileSync(file, 'utf8');
  const h = H.create({ home, env: {}, bin: bin() });
  assert.equal(h.status().claude.installed, false);
  const r = h.install(['claude']);
  assert.equal(r.claude.changed, true);
  assert.equal(fs.readFileSync(r.claude.backup, 'utf8'), before, 'the backup holds the old bytes');
  const now = JSON.parse(fs.readFileSync(file, 'utf8'));
  assert.equal(now.model, 'opus'); assert.deepEqual(now.permissions, ORIGINAL.permissions); assert.deepEqual(now.hooks.PreToolUse, ORIGINAL.hooks.PreToolUse);
  assert.deepEqual(now.hooks.SessionStart[0], ORIGINAL.hooks.SessionStart[0], 'the user\'s own SessionStart hook is first and unchanged');
  assert.match(now.hooks.SessionStart[1].hooks[0].command, /^".*\/dispatch(\.exe)?" beyin hook session-start --client claude$/);
  assert.ok(!now.hooks.SessionStart[1].hooks[0].command.includes('\\'), 'forward slashes only');
  assert.deepEqual(h.status().claude.events.sort(), ['SessionEnd', 'SessionStart', 'Stop']);
  assert.ok(fs.readFileSync(file, 'utf8').includes('\r\n'), 'CRLF kept');
  // a second install changes nothing and adds no duplicate
  const again = h.install(['claude']);
  assert.equal(again.claude.changed, false);
  assert.equal(JSON.parse(fs.readFileSync(file, 'utf8')).hooks.SessionStart.length, 2);
  // uninstall gives back exactly the user's settings
  const u = h.uninstall(['claude']);
  assert.equal(u.claude.changed, true); assert.ok(fs.existsSync(u.claude.backup));
  assert.deepEqual(JSON.parse(fs.readFileSync(file, 'utf8')), ORIGINAL);
  assert.equal(h.status().claude.installed, false);
});

test('a settings file that does not parse is left alone; no CLI, no install', () => {
  const home = tmp('home'), file = put(path.join(home, '.claude', 'settings.json'), '{ "model": "opus", }');
  const h = H.create({ home, env: {}, bin: bin() });
  assert.throws(() => h.install(['claude']), /not valid JSON/);
  assert.equal(fs.readFileSync(file, 'utf8'), '{ "model": "opus", }');
  assert.equal(fs.readdirSync(path.dirname(file)).length, 1, 'no backup, no temp file left');
  assert.throws(() => H.create({ home: tmp('h2'), env: {}, bin: null }).install(['claude']), /not found/);
});

test('Codex: hooks.json is created, config.toml is only read; CLAUDE_CONFIG_DIR and CODEX_HOME are followed', () => {
  const home = tmp('home'), claudeDir = tmp('claude'), codexDir = tmp('codex');
  const toml = put(path.join(codexDir, 'config.toml'), 'model = "gpt"\n\n[mcp_servers.x]\ncommand = "y"\n');
  const h = H.create({ home, env: { CLAUDE_CONFIG_DIR: claudeDir, CODEX_HOME: codexDir }, bin: bin() });
  const r = h.install();
  assert.equal(r.claude.file, path.join(claudeDir, 'settings.json')); assert.equal(r.claude.backup, null, 'nothing to back up');
  const codex = JSON.parse(fs.readFileSync(path.join(codexDir, 'hooks.json'), 'utf8'));
  assert.deepEqual(Object.keys(codex.hooks), ['SessionStart', 'Stop']);
  assert.equal(r.status.codex.hooksFeature, false, 'Codex hooks are not switched on yet');
  assert.equal(fs.readFileSync(toml, 'utf8'), 'model = "gpt"\n\n[mcp_servers.x]\ncommand = "y"\n', 'config.toml untouched');
  fs.appendFileSync(toml, '\n[features]\nhooks = true\n');
  assert.equal(h.status().codex.hooksFeature, true);
  h.uninstall();
  assert.deepEqual(JSON.parse(fs.readFileSync(path.join(codexDir, 'hooks.json'), 'utf8')), {});
  assert.ok(!fs.existsSync(path.join(home, '.claude')), 'the default folder is not touched when CLAUDE_CONFIG_DIR is set');
});

test('our entries are recognized whatever the CLI path was', () => {
  for (const c of ['"C:/Program Files/Dispatch/resources/bin/dispatch.exe" beyin hook stop --client claude', '/Applications/Dispatch.app/Contents/Resources/bin/dispatch beyin hook session-start', 'dispatch beyin hook session-end']) assert.ok(H.OURS.test(c), c);
  for (const c of ['node hooks/kendi.js', 'echo dispatch beyin', 'mydispatch beyin hook stop']) assert.ok(!H.OURS.test(c), c);
});
