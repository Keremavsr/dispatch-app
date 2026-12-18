// Outside-session hooks: the pure parts, then install and uninstall on copies of the same settings files, old core and new.
const { test, assert, fs, path, old, rust: raw, temp, files, put } = require('./common.cjs');
const H = old('vault-hooks.cjs');
const rust = async (f, ...a) => { const r = await raw(f, ...a); if (r.error !== undefined) throw new Error(r.error); return r.value; };
const tried = async p => { try { return { ok: await p() }; } catch (e) { return { error: String(e?.message || e) }; } };
function tidy(x, dirs) { let t = JSON.stringify(x ?? null); for (const [k, d] of Object.entries(dirs)) for (const f of [JSON.stringify(JSON.stringify(d).slice(1, -1)).slice(1, -1), JSON.stringify(d).slice(1, -1), d.replaceAll('\\', '/'), d]) t = t.replaceAll(f, '@' + k); return JSON.parse(t.replace(/dispatch-yedek-\d{8}-\d{6}(-\d+)?/g, 'dispatch-yedek-T')); }

const ours = { hooks: [{ type: 'command', command: '"C:/x/dispatch.exe" beyin hook stop --client claude' }] };
const datas = [{}, { hooks: {} }, { model: 'x', hooks: { Stop: [ours, { matcher: '', hooks: [{ type: 'command', command: 'echo hi' }, ours.hooks[0]] }, 'garip'], SessionStart: [], PreToolUse: [{ hooks: [{ command: 'lint' }] }] } }, { hooks: { Stop: [ours] } }, { hooks: { Stop: 5 } }, { hooks: null }];

test('pure parts', async () => {
  for (const d of datas) for (const keep of [null, { hooks: true, events: ['Stop'] }, { hooks: false, events: [] }]) assert.deepEqual(await rust('hooks.without', d, keep), H.without(d, keep), JSON.stringify([d, keep]));
  for (const d of datas.slice(0, 4)) for (const c of ['claude', 'codex']) assert.deepEqual(await rust('hooks.withOurs', d, c, 'C:\\Program Files\\D\\dispatch.exe'), H.withOurs(d, c, 'C:\\Program Files\\D\\dispatch.exe'));
  for (const d of datas) assert.deepEqual(await rust('hooks.installed', d), H.installedEvents(d));
  for (const b of ['C:\\a b\\dispatch.exe', 'x"y', '/usr/bin/dispatch']) assert.deepEqual(await tried(() => rust('hooks.command', b, 'stop', 'codex')), await tried(async () => H.command(b, 'stop', 'codex')));
  const d = temp(); for (const [i, t] of ['[features]\nhooks = true', '[features]\ncodex_hooks = true # x', 'features.hooks = true', '[other]\nhooks = true', '[ "features" ]\r\nhooks=true', 'hooks = true', '[features]\nhooks = false'].entries()) { const f = put(d, `c${i}.toml`, t); assert.equal(await rust('hooks.feature', f), H.codexFeature(f), t); }
  assert.equal(await rust('hooks.feature', path.join(d, 'yok')), false);
  const home = temp(); for (const env of [{}, { CLAUDE_CONFIG_DIR: 'D:\\c', CODEX_HOME: 'D:\\x' }, { CLAUDE_CONFIG_DIR: '' }]) assert.deepEqual(await rust('hooks.paths', home, env), H.paths({ home, env }));
});

test('install and uninstall leave the same files', async () => {
  const sides = {}; for (const s of ['js', 'rs']) { const home = temp(), state = temp(), bin = put(temp(), 'dispatch.exe', 'x'); sides[s] = { home, state, bin }; }
  const dirs = { HOME_JS: sides.js.home, HOME_RS: sides.rs.home, ST_JS: sides.js.state, ST_RS: sides.rs.state, BIN_JS: path.dirname(sides.js.bin), BIN_RS: path.dirname(sides.rs.bin) };
  const norm = x => tidy(x, dirs), unify = x => JSON.parse(JSON.stringify(norm(x)).replace(/@(HOME|ST|BIN)_(JS|RS)/g, '@$1'));
  const js = H.create({ home: sides.js.home, env: {}, bin: sides.js.bin, stateDir: sides.js.state });
  const call = (f, c) => rust('hooks.' + f, sides.rs.home, {}, sides.rs.bin, sides.rs.state, c);
  const look = s => unify(Object.fromEntries(Object.entries({ ...files(s.home), ...Object.fromEntries(Object.entries(files(s.state)).map(([k, v]) => ['state/' + k, v])) }).map(([k, v]) => [k.replace(/dispatch-yedek-\d{8}-\d{6}(-\d+)?/, 'dispatch-yedek-T'), v])));
  const both = async (what, c, fn) => { const a = await tried(async () => fn()), b = await tried(() => call(what, c)); assert.deepEqual(unify(b), unify(a), `${what} ${JSON.stringify(c)}`); assert.deepEqual(look(sides.rs), look(sides.js), `files after ${what} ${JSON.stringify(c)}`); };
  await both('status', null, () => js.status());
  await both('install', [], () => js.install([])); await both('install', 'claude', () => js.install('claude'));
  await both('install', 'claude', () => js.install('claude')); await both('uninstall', 'claude', () => js.uninstall('claude'));
  for (const s of Object.values(sides)) { put(s.home, '.claude/settings.json', '{\r\n  "model": "opus",\r\n  "hooks": {\r\n    "Stop": [{ "hooks": [{ "type": "command", "command": "echo bitti" }] }]\r\n  }\r\n}\r\n'); put(s.home, '.codex/config.toml', '[features]\nhooks = true\n'); }
  await both('install', null, () => js.install()); await both('status', null, () => js.status());
  for (const s of Object.values(sides)) { const f = path.join(s.home, '.claude', 'settings.json'); const d = JSON.parse(fs.readFileSync(f, 'utf8')); d.theme = 'dark'; fs.writeFileSync(f, JSON.stringify(d, null, 2)); }
  await both('install', 'claude', () => js.install('claude')); await both('uninstall', null, () => js.uninstall());
  for (const s of Object.values(sides)) put(s.home, '.codex/hooks.json', '{ bozuk');
  await both('install', ['codex', 'claude'], () => js.install(['codex', 'claude'])); await both('status', null, () => js.status()); await both('uninstall', 'codex', () => js.uninstall('codex'));
  for (const s of Object.values(sides)) put(s.home, '.codex/hooks.json', '{"hooks":{"Stop":[{"hooks":[{"command":"\\"D:/eski/dispatch\\" beyin hook stop"}]}]}}');
  await both('install', 'codex', () => js.install('codex')); await both('uninstall', 'codex', () => js.uninstall('codex'));
  // a pending record from a run that stopped halfway: the file still has the old bytes, so the record goes
  for (const s of Object.values(sides)) put(s.state, 'vault-hooks-state.json', JSON.stringify({ claude: { file: path.join(s.home, '.claude', 'settings.json'), existed: true, before: fs.readFileSync(path.join(s.home, '.claude', 'settings.json'), 'utf8'), after: 'x', pending: true } }));
  await both('status', null, () => js.status()); await both('install', 'claude', () => js.install('claude'));
  const nobin = H.create({ home: sides.js.home, env: {}, bin: 'rel/dispatch', stateDir: sides.js.state });
  assert.deepEqual(await tried(() => rust('hooks.install', sides.rs.home, {}, 'rel/dispatch', sides.rs.state, null)), await tried(async () => nobin.install()));
});
