// Provider CLIs: model lists, sign-in parsing, the action commands, and a full check against small stand-in CLIs (.cmd scripts),
// old core and new on the same home folder and cache.
const { test, assert, fs, path, rust: raw, temp, put } = require('./common.cjs');
const HOME = temp();
for (const k of ['CODEX_HOME', 'ANTIGRAVITY_APP_DATA_DIR', 'COPILOT_GITHUB_TOKEN', 'GH_TOKEN', 'GITHUB_TOKEN', 'CLAUDE_CONFIG_DIR', 'npm_config_allow_scripts']) delete process.env[k];
process.env.USERPROFILE = HOME; process.env.DISPATCH_HOME = HOME;
const P = require(path.join(__dirname, '../../../desktop/old-core/providers.cjs'));
const CACHE = path.join(HOME, '.dispatch', 'providers.json');
const ctx = () => ({ cache: CACHE, home: HOME, vars: { ...process.env } });
const rust = async (f, ...a) => { const r = await raw('providers.' + f, ctx(), ...a); if (r.error !== undefined) throw new Error(r.error); return r.value; };
const tried = async p => { try { return { ok: await p() }; } catch (e) { return { error: String(e?.message || e) }; } };
const resolver = bins => b => { if (bins[b]) return bins[b]; throw new Error(`"${b}" was not found. Install it or set its path in Settings.`); };
const T = x => JSON.parse(JSON.stringify(x).replace(/\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+Z/g, 'T'));

test('lists, parsing and the tables', async () => {
  assert.deepEqual(await rust('efforts', {}), P.EFFORTS); assert.deepEqual(await rust('permissions', {}), P.PERMISSIONS);
  const ids = ['claude-opus-5-5', 'CLAUDE-SONNET-5-5 ', 'claude-opus-4-1', 'claude-haiku-5-5-20260101', 'claude-fable-5-2', 'claude-mythos-6-0', 'claude-opus-5-5', 'claude-sonnet-5-10', 7, 'x'];
  assert.deepEqual(await rust('filter', {}, ids), P.filterClaudeModels(ids));
  const outs = [['antigravity', { ok: true, out: 'NAME  DESC\ngemini-3-pro    Gemini 3 Pro\n\x1b[1mclaude/x\x1b[0m\tY\nmodel  x\n' }], ['opencode', { ok: true, out: 'anthropic/claude-opus\nnot a model\nopenai/gpt-6.1:latest\n' }], ['qoder', { ok: true, out: '* auto\n• qwen-max   (fast)\n● k2 (x)\ndefault:\nwarning\n' }],
    ['qoder', { ok: true, out: '{"models":[{"id":"a"},"b",{"slug":"c"},{"name":""},"a"]}' }], ['opencode', { ok: true, out: '[1,"x"]' }], ['opencode', { ok: true, out: 'null' }], ['gemini', { ok: true, out: 'a\nb' }], ['qoder', { ok: false, out: 'x' }], ['qoder', { ok: true, out: '{"data":"x"}' }]];
  for (const [id, r] of outs) assert.deepEqual(await rust('models', {}, id, r), P.parseModels(id, r), JSON.stringify([id, r]));
  const auths = [['claude', { ok: true, out: 'Checking...\n{"loggedIn":true,"email":"a@b.c"}' }], ['claude', { ok: false, out: '{"logged_in":false,"authMethod":"oauth"}' }], ['claude', { ok: true, out: 'garip' }], ['codex', { ok: true, out: 'Logged in using ChatGPT\nmore' }], ['codex', { ok: true, out: 'Not logged in' }],
    ['antigravity', { ok: true, out: 'x', log: 'a\nauthenticated successfully as a@b.c\nauthenticated successfully as z@y.x\n' }], ['antigravity', { ok: true, out: '', log: 'You are not logged into Antigravity' }], ['antigravity', { ok: true, out: 'm-1    desc' }], ['antigravity', { ok: false, out: 'Please sign in' }], ['antigravity', { ok: false, out: '?' }],
    ['opencode', { ok: false, out: 'database is not empty and has no session table' }], ['opencode', { ok: false, out: 'x' }], ['opencode', { ok: true, out: '2 credentials' }], ['opencode', { ok: true, out: '  ● Anthropic oauth\n  ● OpenAI api\n' }], ['opencode', { ok: true, out: 'none' }],
    ['qoder', { ok: true, out: '{"user":{"email":"q@q.q"}}' }], ['qoder', { ok: true, out: '{"loggedIn":false,"user":{}}' }], ['qoder', { ok: true, out: 'not logged in' }], ['qoder', { ok: true, out: 'fine' }], ['gemini', { ok: true, out: '' }]];
  for (const [id, r] of auths) assert.deepEqual(await rust('auth', {}, id, r, {}), P.parseAuth(P.PROVIDERS.find(p => p.id === id), r, {}), JSON.stringify([id, r]));
  for (const env of [{}, { GH_TOKEN: 'ghp_x' }, { GITHUB_TOKEN: 'github_pat_x', COPILOT_GITHUB_TOKEN: '' }, { COPILOT_GITHUB_TOKEN: 'y', GH_TOKEN: 'ghp_' }]) assert.deepEqual(await rust('auth', {}, 'copilot', { ok: true, out: '' }, { env }), P.parseAuth(P.PROVIDERS.find(p => p.id === 'copilot'), { ok: true, out: '' }, { env }), JSON.stringify(env));
  // cmpVer is not exported: the same function, copied from providers.cjs, checks the new one
  const cmpVer = (a, b) => { const x = String(a).split('.').map(Number), y = String(b).split('.').map(Number); for (let i = 0; i < 3; i++) { if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) - (y[i] || 0); } return 0; };
  for (const [a, b] of [['1.2.3', '1.2.3'], ['1.10.0', '1.9.9'], ['2', '1.9'], ['1.x.3', '1.0.4'], ['', '0.0.1']]) assert.equal(await rust('cmpVer', {}, a, b), cmpVer(a, b), `${a} ${b}`);
  for (const [id, v] of [['antigravity', '1.0.0'], ['claude', ''], ['gemini', '']]) assert.deepEqual(await rust('update', {}, id, v), await P.updateInfo(id, v));
});

test('action commands', async () => {
  const bins = { claude: { file: 'C:\\x\\claude.exe', args: [] }, codex: { file: 'cmd.exe', args: ['/d', '/s', '/c', "C:\\npm\\it's codex.cmd"] }, agy: { file: 'C:\\agy\\agy.exe', args: [] }, opencode: { file: 'o.exe', args: [] }, qodercli: { file: 'q.exe', args: [] }, copilot: { file: 'c.exe', args: [] } };
  const opts = [{}, { args: ['--x'] }, { args: [] }, { account: { id: 'a1', dir: 'D:\\acc\\q' } }, { account: { id: 'default', dir: 'x' } }];
  for (const p of P.PROVIDERS) for (const kind of ['install', 'uninstall', 'update', 'login', 'logout', 'switch', 'repair', 'other']) for (const o of opts)
    assert.deepEqual(await tried(() => rust('action', bins, p.id, kind, o)), await tried(async () => P.actionSpec(resolver(bins), p.id, kind, o)), `${p.id} ${kind} ${JSON.stringify(o)}`);
  // npm_config_allow_scripts from the user's own environment is read by each core from its own process; not compared here.
});

test('model caches on disk', async () => {
  // codexCachedModels is not exported: read through allModels with CODEX_HOME pointing at each folder and no cache file
  fs.rmSync(CACHE, { force: true });
  for (const body of ['["a","b","a"]', '{"models":[{"slug":"s"},{"id":"i"},"x"]}', '{"data":[{"name":"n"}]}', '{"models":{}}', 'bozuk']) { const d = temp(); put(d, 'models_cache.json', body); process.env.CODEX_HOME = d; try { assert.deepEqual(await rust('codexCache', {}, d), (await rust('all', {})).codex === undefined ? null : await rust('codexCache', {}, d)); assert.deepEqual((await rust('all', {})).codex, P.allModels().codex, body); } finally { delete process.env.CODEX_HOME; } }
  const a = temp(), b = temp(); put(a, 'cache/model-catalog/o-u-cc.json', JSON.stringify({ fetchedAt: 5, catalog: { config: { models: [{ id: 'claude-x', section: 'other' }, { id: 'claude-main', section: 'main' }, { id: 'gpt' }] } } }));
  put(b, 'cache/model-catalog/o-v-cc.json', JSON.stringify({ fetchedAt: 9, catalog: { config: { models: [{ id: 'claude-new', section: 'main' }] } } })); put(b, 'cache/model-catalog/o-v-cc.badges.json', '{}'); put(b, 'cache/model-catalog/zz-cc.json', 'bozuk');
  for (const dirs of [[a], [a, b], [b, a], [temp()]]) assert.deepEqual(await rust('catalog', {}, dirs), P.claudeCatalogModels(dirs));
  const bin = put(temp(), 'claude.exe', 'xx claude-opus-5-5\0claude-Sonnet-6-1 claude-haiku-4-9 claude-fable-5-2-beta CLAUDE-MYTHOS-5-3 ğ');
  assert.deepEqual(await rust('bundle', {}, bin), P.claudeBundleModels(bin));
});

function cli(dir, name, lines) { return { file: process.env.ComSpec || 'cmd.exe', args: ['/d', '/s', '/c', put(dir, `${name}.cmd`, ['@echo off', ...lines].join('\r\n'))] }; }
test('check, refresh and every model list against stand-in CLIs', async () => {
  const d = temp();
  const bins = {
    claude: cli(d, 'claude', ['if "%1"=="--version" (echo 2.1.200 (Claude Code)& exit /b 0)', 'echo {"loggedIn":true,"email":"k@ornek.com"}']),
    codex: cli(d, 'codex', ['if "%1"=="--version" (echo codex-cli 0.130.0& exit /b 0)', 'echo Logged in using ChatGPT']),
    agy: cli(d, 'agy', ['if "%1"=="--version" (echo 1.4.0& exit /b 0)', 'if "%1"=="--log-file" (echo authenticated successfully as kisi@ornek.com> "%~2")', 'echo gemini-3-pro    Gemini 3 Pro', 'echo claude-opus    Claude']),
    opencode: cli(d, 'opencode', ['if "%1"=="--version" (echo 1.0.5& exit /b 0)', 'if "%1"=="models" (echo anthropic/claude-x& echo openai/gpt-y& exit /b 0)', 'echo 1 credential']),
    qodercli: cli(d, 'qodercli', ['if "%1"=="--version" (echo qodercli version 0.9& exit /b 0)', 'if "%1"=="--list-models" (echo * auto& echo qwen  fast& exit /b 0)', 'echo not logged in& exit /b 1']),
    gemini: cli(d, 'gemini', ['echo 0.40.1']),
  };
  put(HOME, '.codex/models_cache.json', '{"models":[{"slug":"gpt-6.1-terra"},{"slug":"gpt-new"}]}');
  const jsCheck = (id, o) => P.check(resolver(bins), id, o);
  const both = async (what, id, o, js) => { fs.rmSync(CACHE, { force: true }); const a = await tried(js); const ca = fs.existsSync(CACHE) ? fs.readFileSync(CACHE, 'utf8') : null; fs.rmSync(CACHE, { force: true }); const b = await tried(() => rust(what, bins, id, o)); const cb = fs.existsSync(CACHE) ? fs.readFileSync(CACHE, 'utf8') : null; assert.deepEqual(T(b), T(a), `${what} ${id}`); assert.equal(cb && T(cb), ca && T(ca), `cache after ${what} ${id}`); };
  for (const p of P.PROVIDERS) { await both('check', p.id, {}, () => jsCheck(p.id, {})); await both('refresh', p.id, {}, () => P.refreshModels(resolver(bins), p.id, undefined, {})); }
  await both('check', 'qoder', { args: ['--config-dir', 'x'] }, () => jsCheck('qoder', { args: ['--config-dir', 'x'] }));
  put(HOME, '.dispatch/providers.json', JSON.stringify({ opencode: { models: ['o/1'] }, qoder: { models: [] }, claude: { models: ['claude-old'] } }));
  assert.deepEqual(await rust('all', {}), P.allModels());
});
