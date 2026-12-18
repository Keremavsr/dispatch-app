const { test, assert, fs, path, old, rust, js, same, temp, files, put, pair } = require('./common.cjs'), net = require('node:net'), { execFileSync } = require('node:child_process');
const git = (d, ...a) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'init.defaultBranch=main', ...a], { cwd: d, stdio: 'pipe' });
const value = async (fn, ...a) => { const r = await rust(fn, ...a); assert.equal(r.error, undefined, `${fn}: ${r.error}`); return r.value; };

test('accounts: the list, adding, switching, renaming, removing', async () => {
  for (const k of ['CLAUDE_CONFIG_DIR', 'CODEX_HOME']) delete process.env[k];
  const acc = old('accounts.cjs'), { A, B } = pair(), home = d => path.join(d, 'ev'), glob = d => path.join(d, '.dispatch');
  const make = d => acc.create(glob(d), { userHome: home(d) }), jwt = o => `x.${Buffer.from(JSON.stringify(o)).toString('base64url')}.y`;
  for (const d of [A, B]) {
    put(d, 'ev/.claude/settings.json', '{"a":1}'); put(d, 'ev/.claude/CLAUDE.md', 'ğ'); put(d, 'ev/.claude/skills/bir/SKILL.md', 's'); put(d, 'ev/.claude/.credentials.json', '{"claudeAiOauth":{"accessToken":"gizli","subscriptionType":"max"}}'); put(d, 'ev/.claude/.claude.json', '{"oauthAccount":{"emailAddress":"a@b.c"}}');
    put(d, 'ev/.codex/config.toml', 'x=1'); put(d, 'ev/.codex/auth.json', JSON.stringify({ tokens: { id_token: jwt({ email: 'ş@b.c', 'https://api.openai.com/auth': { chatgpt_plan_type: 'pro' } }) } }));
  }
  // Ids are made by chance: they are compared by their place.
  const tidy = v => { let t = JSON.stringify(v); for (const d of [A, B]) t = t.replaceAll(JSON.stringify(d).slice(1, -1), '@'); const ids = []; return JSON.parse(t.replace(/acc-[0-9a-f]{8}/g, i => { if (!ids.includes(i)) ids.push(i); return 'acc-' + ids.indexOf(i); })); };
  const ids = { [A]: [], [B]: [] }; const both = async (fn, arg, call) => { const b = await rust('accounts.' + fn, glob(B), home(B), ...arg(B)), a = await js(() => call(make(A), ...arg(A))); assert.deepEqual(tidy(b), tidy(a), fn + ' ' + JSON.stringify(arg(A))); assert.deepEqual(tidy(JSON.parse(files(glob(B))['accounts.json'] || '[]')), tidy(JSON.parse(files(glob(A))['accounts.json'] || '[]')), 'file after ' + fn); return [a, b]; };
  await both('list', () => [], s => s.list());
  for (const [p, n] of [['claude', ' İş '], ['claude', ''], ['codex', 'x'.repeat(60)], ['qoder', null], ['gemini', 'x']]) { const [a, b] = await both('add', () => [p, n], (s, ...x) => s.add(...x)); if (a.value) { ids[A].push(a.value); ids[B].push(b.value); } }
  const shown = d => Object.keys(files(path.join(glob(d), 'accounts'))).map(f => f.replace(/acc-[0-9a-f]{8}/, 'acc')).sort(); assert.deepEqual(shown(B), shown(A)); assert.ok(shown(B).length > 3);
  const id = i => d => ids[d][i].id;
  await both('activate', d => ['claude', id(0)(d)], (s, ...x) => s.activate(...x)); await both('activate', () => ['claude', 'yok'], (s, ...x) => s.activate(...x));
  for (const d of [A, B]) put(ids[d][0].dir, '.credentials.json', '{"claudeAiOauth":{"accessToken":"g","subscriptionType":"pro"}}');
  await both('activate', d => ['claude', id(0)(d)], (s, ...x) => s.activate(...x)); await both('active', () => ['claude'], (s, p) => s.active(p)); await both('active', () => ['gemini'], (s, p) => s.active(p));
  for (const n of ['Yeni', '  ', null]) await both('rename', d => ['claude', id(1)(d), n], (s, ...x) => s.rename(...x));
  await both('updateMeta', d => ['claude', id(1)(d), { email: 'q@w.e', plan: 5 }], (s, ...x) => s.updateMeta(...x)); await both('get', d => ['claude', id(1)(d)], (s, ...x) => s.get(...x));
  await both('remove', () => ['claude', 'default'], (s, ...x) => s.remove(...x)); await both('remove', d => ['claude', id(0)(d)], (s, ...x) => s.remove(...x)); await both('list', () => ['claude'], (s, p) => s.list(p));
  for (const d of [A, B]) { assert.ok(!fs.existsSync(ids[d][0].dir)); assert.equal(fs.readFileSync(path.join(d, 'ev/.claude/skills/bir/SKILL.md'), 'utf8'), 's', 'the shared skills stay'); }
  for (const a of [{ id: 'x', dir: 'C:\\d' }, { id: 'default', dir: 'C:\\d' }, { id: 'x', dir: 'C:\\d', isDefault: true }, { id: 'x' }]) for (const p of ['claude', 'codex', 'qoder', 'gemini']) { await same('accounts.envFor', [p, a], () => acc.envFor(p, a)); await same('accounts.argsFor', [p, a], () => acc.argsFor(p, a)); }
  for (const p of ['claude', 'codex', 'qoder']) for (const d of ['', path.join(A, 'ev/.claude'), path.join(A, 'ev/.codex'), path.join(A, 'yok')]) await same('accounts.hasLogin', [p, d], () => acc.hasLogin(p, d));
});

test('accounts: a conversation follows its agent to another account', async () => {
  const acc = old('accounts.cjs'), { A, B, both } = pair(), cwd = 'D:\\Kod\\Bir Proje ğ_1', slug = path.resolve(cwd).replace(/[^a-zA-Z0-9]/g, '-');
  const fill = d => { put(d, `bir/projects/${slug}/s1.jsonl`, 'bir'); put(d, `bir/projects/${slug}/s1/subagents/x.jsonl`, 'alt'); put(d, `iki/projects/${slug}/s1.jsonl`, 'eski'); fs.utimesSync(path.join(d, `iki/projects/${slug}/s1.jsonl`), 1000, 1000); put(d, 'bir/sessions/2026/12/01/rollout-2026-c1.jsonl', 'c'); fs.mkdirSync(path.join(d, 'hedef'), { recursive: true }); };
  fill(A); fill(B);
  for (const [p, s] of [['claude', 's1'], ['claude', 's1'], ['claude', 'yok'], ['codex', 'c1'], ['codex', 'c1'], ['codex', 'yok'], ['qoder', 's1'], ['claude', '']])
    await both('accounts.carry', d => [p, s, cwd, path.join(d, 'hedef'), [path.join(d, 'iki'), path.join(d, 'bir'), path.join(d, 'hedef'), '']], d => acc.carrySession(p, { session: s, cwd, targetDir: path.join(d, 'hedef'), sourceDirs: [path.join(d, 'iki'), path.join(d, 'bir'), path.join(d, 'hedef'), ''] }));
});

test('saved passwords: each side opens what the other sealed', async () => {
  const seal = require('./seal.cjs');
  for (const first of ['old', 'new']) {
    const d = temp(), s = seal(d), words = ['şifre ğ 🙂', 'x', ' boşluk ', 'u'.repeat(5000)]; if (first === 'new') await value('seal.seal', d, 'x');
    for (const w of words) { assert.equal(await value('seal.open', d, s.encryptString(w).toString('base64')), w); assert.equal(s.decryptString(Buffer.from(await value('seal.seal', d, w), 'base64')), w); }
    const kept = fs.readFileSync(path.join(d, 'Local State'), 'utf8'); await value('seal.seal', d, 'y'); assert.equal(fs.readFileSync(path.join(d, 'Local State'), 'utf8'), kept, 'the key stays');
    const b = s.encryptString('x'); b[b.length - 1] ^= 1; assert.ok((await rust('seal.open', d, b.toString('base64'))).error); assert.ok((await rust('seal.open', d, 'abc')).error);
  }
  const d = temp(); put(d, 'Local State', '{bozuk'); assert.ok((await rust('seal.seal', d, 'x')).error); assert.equal(fs.readFileSync(path.join(d, 'Local State'), 'utf8'), '{bozuk', 'a broken file is left alone');
});

test('servers: the list and its passwords', async () => {
  const lib = old('servers.cjs'), seal = require('./seal.cjs'), { A, B } = pair(), s = seal(A); await value('seal.seal', B, 'x');
  const vault = { seal: t => s.encryptString(t).toString('base64'), open: t => s.decryptString(Buffer.from(t, 'base64')) }, store = lib.create(path.join(A, 'servers.json'), vault), full = d => JSON.parse(fs.readFileSync(path.join(d, 'servers.json'), 'utf8')), hide = v => JSON.parse(JSON.stringify(v ?? null, (k, x) => (k === 'secret' || k === 'passSecret') && x ? 'sealed' : x));
  const both = async (fn, args, call) => { const b = await rust('servers.' + fn, B, ...args), a = await js(() => call(...args)); assert.deepEqual(hide(b), hide(a), fn + ' ' + JSON.stringify(args).slice(0, 200)); if (fs.existsSync(path.join(A, 'servers.json'))) assert.deepEqual(hide(full(B)), hide(full(A))); };
  const one = { id: 'a', name: ' Üretim ', host: '10.0.0.1', port: '2222', user: 'deploy', key: 'C:\\k', note: 'n', access: 'ask', vpnId: 'v1' }, save = x => both('save', [x], v => store.save(v));
  await both('list', [], () => store.list());
  for (const x of [{ ...one, password: 'gizli', passphrase: 'ikinci' }, one, { ...one, password: '' }, { id: 'b', name: 'İki', host: 'h', password: 'x', icon: 'data:image/png;base64,AA', access: 'herkes' }, { id: 'c', name: 'c', host: 'h', port: 0, icon: 'http://x', vpnId: 'v1', note: 'n'.repeat(600) },
    { id: 'd', name: '', host: 'h' }, { id: 'd', name: 'd', host: 'a b' }, { id: 'd', name: 'd', host: 'a;b' }, { id: 'd', name: 'd', host: 'h', user: 'a@b' }, { id: 'd', name: 'd', host: 'h', port: 70000 }, { id: 'd', name: 'd', host: 'h', port: -1 }, { id: 'd', name: 5, host: 'h', port: 'x' }]) await save(x);
  for (const i of ['a', 'üretim', 'B', 'yok']) await both('get', [i], x => store.get(x)); for (const i of ['a', 'b']) await both('secrets', [i], x => store.secrets(store.get(x))); await both('list', [], () => store.list());
  await both('order', [['c', 'yok', 'a']], x => store.order(x)); await both('clearVpn', ['v1'], x => store.clearVpn(x)); await both('clearVpn', ['v1'], x => store.clearVpn(x)); await both('remove', ['b'], x => store.remove(x));
  assert.match((await value('servers.save', B, { name: 'yeni', host: 'h' })).id, /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
});

const servers = [{ host: '10.0.0.1', port: 2222, user: 'deploy', key: 'C:\\a b\\k' }, { host: 'h' }], ways = [{}, { vpn: { type: 'wireguard' }, tunnel: { host: '127.0.0.1', port: 45123 } }, { vpn: { type: 'wireguard' } }, { vpn: { type: 'proxy' }, proxy: '"C:\\D.exe" "t"' }, { vpn: { type: 'jump', host: 'j', port: 2200, user: 'u' } }, { vpn: { type: 'jump', host: 'j', port: 22 } }, { vpn: { type: 'jump' } }];
const asked = w => ({ ...w, proxyScript: w.proxy ? 't' : '', nodeExe: 'C:\\D.exe' });
test('servers: the same ssh and scp commands', async () => {
  const lib = old('servers.cjs');
  for (const s of servers) for (const w of ways) for (const p of [true, false]) { for (const b of [true, false]) await same('servers.sshArgs', [s, b, p, w], () => lib.sshArgs(s, { batch: b, password: p, ...asked(w) })); await same('servers.scpArgs', [s, p, w], () => lib.scpArgs(s, p, asked(w))); await same('servers.remoteSpec', [s, '/a b', w], () => lib.remoteSpec(s, '/a b', asked(w))); }
  const talk = (secret, said) => { let r; const a = lib.answerer(secret, t => { r = t; }, () => { r = false; }); return said.map(d => { r = null; a(d); return r; }); };
  for (const said of [["deploy@h's password: ", "Permission denied, please try again.\r\ndeploy@h's password: "], ["Enter passphrase for key 'x': ", "a@b's pass", 'word:  '], ['password: yanlış satır\n', 'merhaba'], ['x'.repeat(500), 'PASSWORD:']]) for (const [a, b] of [['p', 'q'], ['p', ''], ['', 'q'], ['', '']]) await same('servers.answer', [a, b, said], () => talk({ password: a, passphrase: b }, said));
});

test('servers: commands really run, the password is typed, the wrong one stops it', async () => {
  // A stand-in for ssh.exe: asks like it, says what it was given.
  const lib = old('servers.cjs'), d = temp(), src = put(d, 'ssh.rs', `use std::io::{self, Write, BufRead}; fn main() { let a: Vec<String> = std::env::args().collect(); let cmd = a.last().unwrap().clone();
    if a.iter().any(|x| x == "NumberOfPasswordPrompts=1") { if cmd != "at once" { std::thread::sleep(std::time::Duration::from_millis(600)); } for _ in 0..3 { print!("deploy@h's password: "); io::stdout().flush().unwrap(); let mut l = String::new(); io::stdin().lock().read_line(&mut l).unwrap(); println!(); if l.trim() == "right" { println!("in: {}", cmd); std::process::exit(3) } println!("Permission denied, please try again."); } std::process::exit(255) }
    if cmd == "long" { for i in 0..9000 { println!("line {}", i); } } if cmd == "wait" { println!("started"); std::thread::sleep(std::time::Duration::from_secs(20)); } eprintln!("err ğ"); println!("env {}", std::env::var("DENEME").unwrap_or_default()); println!("ran {}", cmd); std::process::exit(if cmd == "bad" { 7 } else { 0 }) }`);
  execFileSync('rustc', ['-o', path.join(d, 'ssh.exe'), src], { stdio: 'pipe' }); const was = process.env.PATH, s = { host: 'h', user: 'deploy' };
  const say = (fn, args) => new Promise((ok, no) => { const p = require('node:child_process').spawn(require('./common.cjs').exe, ['--core'], { env: { ...process.env, PATH: d + ';' + was } }); let t = ''; p.stdout.setEncoding('utf8').on('data', x => { t += x; }); p.on('error', no); p.on('close', () => { try { ok(JSON.parse(t)); } catch (e) { no(new Error('no answer: ' + t)); } }); p.stdin.end(JSON.stringify({ fn, args }) + '\n'); });
  // The two pipes come in any order, and a terminal paints its lines its own way.
  const words = r => ({ code: r.code, output: r.output.split(/\s+/).filter(Boolean).sort().join(' ') }), tidy = r => ({ code: r.code, output: r.output.replace(/\x1b\][^\x07]*\x07/g, '').replace(/\s+/g, ' ').trim() });
  process.env.PATH = d + ';' + was;
  try {
    for (const c of ['echo x', 'bad']) assert.deepEqual(words((await say('servers.exec', [s, c, 20000, '', '', {}])).value), words(await lib.exec(s, c, 20000, '')), c);
    const a = (await say('servers.exec', [s, 'long', 20000, '', '', {}])).value, b = await lib.exec(s, 'long', 20000, ''); assert.equal(a.output.length, b.output.length); assert.ok(a.output.startsWith('[earlier output cut]\n'));
    const stopped = (await say('servers.exec', [s, 'wait', 1500, '', '', {}])).value; assert.match(stopped.output, /^started\s+\[stopped after 2 s\]$/); assert.match((await lib.exec(s, 'wait', 1500, '')).output, /^started\s+\[stopped after 2 s\]$/);
    const right = tidy((await say('servers.exec', [s, 'hello', 20000, 'right', '', {}])).value); assert.equal(right.code, 3); assert.match(right.output, /in: hello/);
    // The old core missed a question that came with the terminal's first paint (it never answers this stand-in), so only ours is asked.
    assert.equal((await say('servers.exec', [s, 'at once', 20000, 'right', '', {}])).value.code, 3);
    const wrong = tidy((await say('servers.exec', [s, 'hello', 20000, 'wrong', '', {}])).value); assert.equal(wrong.code, 255); assert.match(wrong.output, /\[the saved password was rejected\]$/); assert.doesNotMatch(wrong.output, /in: hello/);
  } finally { process.env.PATH = was; }
});

test('proxy tunnel: HTTP and SOCKS5, with and without a password, every refusal', async () => {
  const { connectViaProxy } = old('proxy-tunnel.cjs'); const bytes = (...b) => Buffer.from(b);
  // Answers step by step and keeps what it was told.
  const serve = async (steps, run) => { const got = []; const srv = net.createServer(c => { let i = 0; c.on('error', () => {}); c.on('data', d => { got.push(d.toString('latin1')); const r = steps[i++]; if (r === null) c.destroy(); else if (r) c.write(r); }); c.on('end', () => c.end()); }); await new Promise(r => srv.listen(0, '127.0.0.1', r)); try { return { ...(await run(srv.address().port)), got }; } finally { srv.close(); } };
  const ok4 = Buffer.concat([bytes(5, 0, 0, 1, 1, 2, 3, 4, 0, 80), Buffer.from('HELLO')]), cases = [
    ['http', '', 'h.com', ['HTTP/1.1 200 OK\r\nX: y\r\n\r\nHELLO']], ['http', 'u', 'h.com', ['HTTP/1.0 200 OK\r\n\r\nHELLO']], ['http', '', 'h.com', ['HTTP/1.1 407 Proxy Authentication Required\r\n\r\n']], ['http', '', 'h.com', ['garip\r\n\r\n']], ['http', '', 'h.com', ['x'.repeat(17000)]],
    ['socks5', '', 'h.com', [bytes(5, 0), ok4]], ['socks5', '', '10.0.0.5', [bytes(5, 0), ok4]], ['socks5', 'u', 'h.com', [bytes(5, 2), bytes(1, 0), ok4]], ['socks5', 'u', 'h.com', [bytes(5, 2), bytes(1, 1)]], ['socks5', '', 'h.com', [bytes(5, 255)]], ['socks5', '', 'h.com', [bytes(4, 0)]], ['socks5', '', 'h.com', [bytes(5, 9)]],
    ['socks5', '', 'h.com', [bytes(5, 0), Buffer.concat([bytes(5, 0, 0, 3, 2, 97, 98, 0, 80), Buffer.from('HELLO')])]], ['socks5', '', 'h.com', [bytes(5, 0), Buffer.concat([bytes(5, 0, 0, 4), Buffer.alloc(18), Buffer.from('HELLO')])]], ...[1, 5, 8, 42].map(n => ['socks5', '', 'h.com', [bytes(5, 0), bytes(5, n, 0, 1, 0, 0, 0, 0, 0, 0)]]), ['socks5', '', 'ğ'.repeat(200), [bytes(5, 0), ok4]], ['ftp', '', 'h', ['']]];
  for (const [type, user, targetHost, steps] of cases) {
    const p = port => ({ type, host: '127.0.0.1', port, user, pass: user && 'şifre', targetHost, targetPort: 22, timeoutMs: 4000 });
    const a = await serve(steps, async port => { try { const { sock, extra } = await connectViaProxy(p(port)); sock.destroy(); return { value: String(extra) }; } catch (e) { return { error: e.message }; } }), b = await serve(steps, port => rust('proxy.talk', p(port), ''));
    assert.deepEqual([b.value, b.error], [a.value, a.error], JSON.stringify([type, user, targetHost.slice(0, 20), String(steps.at(-1)).slice(0, 40)])); assert.deepEqual(b.got.join(''), a.got.join(''));
  }
  for (const steps of [[null], ['']]) { const b = await serve(steps, port => rust('proxy.talk', { type: 'socks5', host: '127.0.0.1', port, targetHost: 'h', targetPort: 22, timeoutMs: 1000 }, '')); assert.ok(b.error); }
});

test('memory file: every change gives the same file', async () => {
  const { KnowledgeGraphManager } = old('memory-graph.cjs'), A = temp(), B = temp(), start = [
    '{"type":"entity","name":"Eski","entityType":"tool","observations":["bir","iki"],"benim":{"a":[1]},"summary":"öz"}', 'bozuk satır', '', '{"type":"entity","name":5}', '{"type":"başka","x":1}', '[1]', 'null', '{"observations":[],"type":"entity","name":"Sıra","entityType":"x"}', '{"type":"relation","from":"Eski","to":"Sıra","relationType":"r","z":1.5}', '{"type":"relation","from":"Eski"}'].join('\n');
  const when = t => t.replace(/"updatedAt":"\d{4}-\d\d-\d\dT[\d:.]+Z"/g, '"updatedAt":"T"'), shown = d => when(fs.readFileSync(path.join(d, 'm.jsonl'), 'utf8'));
  const run = async (fn, ...a) => { const g = new KnowledgeGraphManager(path.join(A, 'm.jsonl')), b = await rust('graph.' + fn, path.join(B, 'm.jsonl'), ...a), o = await js(() => g[fn](...a)); assert.equal(when(JSON.stringify(b)), when(JSON.stringify(o)), fn + ' ' + JSON.stringify(a)); if (fs.existsSync(path.join(A, 'm.jsonl'))) assert.equal(shown(B), shown(A), 'file after ' + fn); assert.deepEqual(fs.readdirSync(B), fs.readdirSync(A)); };
  await run('readGraph');
  const steps = async () => {
    await run('createEntities', [{ name: 'Yeni', entityType: 'user', observations: ['a', 'a', 'ğ🙂'], summary: 's', pinned: true }, { name: 'Yeni', entityType: 'x', observations: [] }, { name: 'Eski', entityType: 'x', observations: [] }, { name: 'Sıra', entityType: 'x', observations: ['q'], pinned: null }]);
    await run('createRelations', [{ from: 'Yeni', to: 'Sıra', relationType: 'kullanır', fazla: 1 }, { from: 'Yeni', to: 'Sıra', relationType: 'kullanır' }]); await run('createRelations', [{ from: 'Yeni', to: 'Yok', relationType: 'r' }]);
    await run('addObservations', [{ entityName: 'Yeni', contents: ['a', 'b', 'b'] }, { entityName: 'Sıra', contents: [] }]); await run('addObservations', [{ entityName: 'Yeni', contents: ['kalmaz'] }, { entityName: 'Yok', contents: ['x'] }]);
    await run('updateEntity', 'Yeni', { summary: 'yeni öz', pinned: false, entityType: ' tip ' }); await run('updateEntity', 'Yeni', { observations: ['c', '', 'c', 'd'], entityType: '  ' }); await run('updateEntity', 'Yok', {}); await run('readGraph');
    await run('deleteObservations', [{ entityName: 'Yeni', observations: ['c', 'yok'] }, { entityName: 'Yok', observations: ['x'] }, { entityName: 'Sıra', observations: ['yok'] }]);
    await run('deleteRelations', [{ from: 'Yeni', to: 'Sıra', relationType: 'başka' }, { from: 'Yeni', to: 'Sıra', relationType: 'kullanır' }]); await run('deleteEntities', ['Sıra', 'Yok']); await run('readGraph');
  };
  await steps(); for (const d of [A, B]) put(d, 'm.jsonl', start); await run('readGraph'); await steps(); assert.ok(shown(B).includes('bozuk satır') && shown(B).includes('"benim":{"a":[1]}'), 'what it does not know stays');
  for (const d of [A, B]) put(d, 'm.jsonl', start.replaceAll('\n', '\r\n')); await steps();
});

test('memory file: both programs write at once and nothing is lost; a leftover lock is cleared', async () => {
  const { KnowledgeGraphManager } = old('memory-graph.cjs'), f = path.join(temp(), 'm.jsonl'), g = new KnowledgeGraphManager(f), os = require('node:os'); const n = 60, all = [];
  for (let i = 0; i < n; i++) { all.push(g.createEntities([{ name: 'js' + i, entityType: 't', observations: ['x'] }])); all.push(value('graph.createEntities', f, [{ name: 'rs' + i, entityType: 't', observations: ['x'] }])); }
  await Promise.all(all); const names = new Set((await g.readGraph()).entities.map(e => e.name)); assert.equal(names.size, n * 2); assert.ok(!fs.existsSync(f + '.lock'));
  // Its owner is gone: taken over at once. Its owner lives: waited for.
  const gone = execFileSync(process.execPath, ['-p', 'process.pid'], { encoding: 'utf8' }).trim(); fs.writeFileSync(f + '.lock', JSON.stringify({ pid: +gone, hostname: os.hostname(), token: 'x' })); let t = Date.now(); await value('graph.deleteEntities', f, ['js0']); assert.ok(Date.now() - t < 5000);
  fs.writeFileSync(f + '.lock', JSON.stringify({ pid: process.pid, hostname: os.hostname(), token: 'x' })); setTimeout(() => fs.unlinkSync(f + '.lock'), 700); t = Date.now(); await value('graph.deleteEntities', f, ['js1']); assert.ok(Date.now() - t >= 600);
});

test('files: list, read, write, last commit, quick open, search', async () => {
  const lib = old('files.cjs'), { A, B, both } = pair(f => !/(^|\\)\.git\\/.test(f));
  for (const d of [A, B]) {
    git(d, 'init', '-q'); put(d, '.gitignore', 'gizli/\n*.log\n'); put(d, 'src/Öz.ts', 'const İstanbul = 1;\r\nconst ali = 2;\nALI ali\n'); put(d, 'src/a10.txt', 'ali'); put(d, 'src/a9.txt', '🙂 Ali'); put(d, 'gizli/x', 'ali'); put(d, 'hata.log', 'ali'); put(d, 'node_modules/p/i.js', 'ali'); put(d, 'ikili.bin', 'a\0ali'); put(d, 'boş.txt'); put(d, 'ğ klasör/ç.md', 'x'.repeat(300) + 'ali');
    put(d, 'büyük.txt', 'ali\n'.repeat(400)); git(d, 'add', '-A'); git(d, '-c', 'core.autocrlf=false', 'commit', '-qm', 'i'); put(d, 'src/a9.txt', 'değişti'); put(d, 'yeni.txt', 'ali'); fs.mkdirSync(path.join(d, 'alt')); git(path.join(d, 'alt'), 'init', '-q'); put(d, 'alt/iç.txt', 'ali');
  }
  const ws = (...x) => d => [d, ...x];
  for (const r of ['', 'src', 'src/', '/src', 'src\\..', 'yok', '..', '../..', 'C:\\Windows', 'ğ klasör', './src']) { await both('files.list', ws(r), d => lib.list(d, r)); await both('files.resolve', ws(r), d => lib.resolve(d, r)); }
  for (const f of ['src/Öz.ts', 'ikili.bin', 'boş.txt']) { const a = lib.read(A, f), b = await value('files.read', B, f); delete a.mtime; assert.equal(typeof (b.mtime ?? 0), 'number'); delete b.mtime; assert.deepEqual(b, a); }
  for (const f of ['yok.txt', 'src', '../x']) assert.ok((await rust('files.read', B, f)).error, f);
  const big = put(B, 'src/dev.txt', 'x'.repeat((5 << 20) + 1)); assert.deepEqual(await value('files.read', B, 'src/dev.txt'), { tooLarge: true, size: (5 << 20) + 1 }); fs.rmSync(big);
  for (const [f, t] of [['src/Öz.ts', 'yeni ğ\r\n'], ['derin/bir/iki.txt', ''], ['../kaçak', 'x']]) { const a = await js(() => { lib.write(A, f, t); }), b = await rust('files.write', B, f, t); assert.equal(b.error, a.error); if (!b.error) { assert.equal(b.value, fs.statSync(path.join(B, f)).mtimeMs); assert.equal(fs.readFileSync(path.join(B, f), 'utf8'), t); } }
  for (const f of ['src/Öz.ts', 'src/a9.txt', 'yeni.txt', 'yok', 'alt/iç.txt', '../x']) await both('files.head', ws(f), d => lib.head(d, f));
  const sort = r => ({ ...r, value: r.value?.slice().sort() }); assert.deepEqual(sort(await rust('files.all', B, {})), sort(await js(() => lib.all(A))));
  for (const [q, c] of [['ali', false], ['ali', true], ['ALI', true], ['', false], ['yok böyle', false], ['değiş', false]]) await both('files.search', ws(q, c, {}), d => lib.search(d, q, { caseSensitive: c }));
  const bare = temp(); for (const f of ['a.txt', 'b/c.txt', 'node_modules/x.js', 'b/.git2/y']) put(bare, f, 'ali'); assert.deepEqual(sort(await rust('files.all', bare, {})), sort(await js(() => lib.all(bare))));
});

test('files: watching tells what changed, once per batch, and keeps quiet about skipped folders', async () => {
  const d = temp(), wait = t => new Promise(r => setTimeout(r, t)); put(d, 'var.txt', 'x'); put(d, 'sil.txt', 'x'); fs.mkdirSync(path.join(d, 'node_modules')); fs.mkdirSync(path.join(d, '.dispatch'));
  const w = rust('files.watch', d, 5000, {}); await wait(800); put(d, 'var.txt', 'y'); await wait(400); put(d, 'yeni/ğ.txt', 'x'); await wait(400); fs.rmSync(path.join(d, 'sil.txt')); await wait(400); put(d, 'node_modules/a.js', 'x'); put(d, '.dispatch/x', 'x'); await wait(300); for (let i = 0; i < 700; i++) put(d, `çok/${i}.txt`, 'x');
  const all = (await w).value.flat(), has = (p, k) => assert.ok(all.some(e => e.path === p && k.includes(e.kind)), `${p} ${k} in ${JSON.stringify(all).slice(0, 600)}`);
  has('var.txt', ['change']); has('yeni', ['addDir', 'change']); has('yeni/ğ.txt', ['add', 'change']); has('sil.txt', ['unlink']); has('', ['change']); assert.ok(!all.some(e => /^(node_modules|\.dispatch)\//.test(e.path))); assert.ok(all.length < 1400);
});
