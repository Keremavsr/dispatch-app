// The core behind the window: who may talk to it, what it answers, and that it never touches the user's own settings in a test.
const test = require('node:test'), assert = require('node:assert'), { spawn } = require('node:child_process'), fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const electron = path.join(__dirname, '../../desktop/node_modules/electron/dist/electron.exe'), host = path.join(__dirname, '../bridge/host.cjs');
const clean = extra => { const e = { ...process.env, ...extra }; for (const k of ['ELECTRON_RUN_AS_NODE', 'DISPATCH_AGENT', 'DISPATCH_CORE_LIVE', ...(extra.DISPATCH_HOME ? [] : ['DISPATCH_HOME'])]) delete e[k]; return e; };
const ended = p => new Promise(r => p.on('exit', r));

test('without a home of its own it does not start', async () => { assert.equal(await ended(spawn(electron, [host], { env: clean({}), stdio: 'ignore' })), 3); });

test('the bridge', async t => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-core-')), port = 20000 + Math.floor(Math.random() * 20000), token = 'secret';
  fs.mkdirSync(path.join(home, 'tmp')); fs.mkdirSync(path.join(home, 'work'));
  const p = spawn(electron, [host, '--demo'], { cwd: path.join(home, 'work'), stdio: 'ignore', env: clean({ DISPATCH_HOME: home, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_TEST_HIDDEN: '1', TEMP: path.join(home, 'tmp'), TMP: path.join(home, 'tmp'), DISPATCH_BRIDGE_PORT: String(port), DISPATCH_BRIDGE_TOKEN: token, VITE_DEV_SERVER_URL: 'http://127.0.0.1:1' }) });
  const url = (at, k = token) => `http://127.0.0.1:${port}${at}?token=${k}`, call = async (channel, ...args) => (await fetch(url('/invoke'), { method: 'POST', body: JSON.stringify({ channel, args }) })).json();
  t.after(async () => { p.kill(); await ended(p); await new Promise(r => setTimeout(r, 800)); try { fs.rmSync(home, { recursive: true, force: true }); } catch {} });
  for (let i = 0; i < 200; i++) { try { if ((await fetch(url('/ping'))).ok) break; } catch {} await new Promise(r => setTimeout(r, 100)); }

  assert.equal((await fetch(url('/ping', 'wrong'))).status, 401);
  assert.equal((await fetch(url('/ping'), { headers: { origin: 'http://evil.example' } })).status, 401);
  const info = (await call('info')).value; assert.ok(info.workspace.startsWith(home), info.workspace);
  assert.match((await call('no:such')).error, /No handler/);
  // Settings that another computer may not use are there for this window.
  assert.equal((await call('remote:status')).value.share, false); assert.equal((await call('remote:state')).value.state, 'local'); assert.ok((await call('mobile:status')).value);
  assert.equal((await call('update:status')).value.notes, '');
  // Events of the tab in front arrive.
  const stop = new AbortController(), ear = await fetch(url('/events'), { signal: stop.signal }); let heard = ''; const reading = (async () => { try { for await (const c of ear.body) heard += Buffer.from(c); } catch {} })();
  await call('send', 'boss', 'hello'); for (let i = 0; i < 80 && !heard.includes('"channel":"message"'); i++) await new Promise(r => setTimeout(r, 100));
  stop.abort(); await reading; assert.match(heard, /"channel":"message"/);
  assert.ok(fs.existsSync(path.join(home, '.dispatch')));
});

test('working on another computer: files travel both ways, and its folders are chosen in this window', async t => {
  const start = async (n, remote, update) => {
    const home = fs.mkdtempSync(path.join(os.tmpdir(), `dispatch-${n}-`)), port = 20000 + Math.floor(Math.random() * 20000); for (const d of ['tmp', 'work', '.dispatch']) fs.mkdirSync(path.join(home, d));
    fs.writeFileSync(path.join(home, '.dispatch', 'remote.json'), JSON.stringify(remote));
    const p = spawn(electron, [host, '--demo'], { cwd: path.join(home, 'work'), stdio: 'ignore', env: clean({ DISPATCH_HOME: home, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_TEST_HIDDEN: '1', TEMP: path.join(home, 'tmp'), TMP: path.join(home, 'tmp'), DISPATCH_BRIDGE_PORT: String(port), DISPATCH_BRIDGE_TOKEN: 'secret', DISPATCH_TEST_UPDATE: JSON.stringify(update), VITE_DEV_SERVER_URL: 'http://127.0.0.1:1' }) });
    t.after(async () => { p.kill(); await ended(p); await new Promise(r => setTimeout(r, 800)); try { fs.rmSync(home, { recursive: true, force: true }); } catch {} });
    const url = at => `http://127.0.0.1:${port}${at}?token=secret`, call = async (channel, ...args) => (await fetch(url('/invoke'), { method: 'POST', body: JSON.stringify({ channel, args }) })).json();
    for (let i = 0; i < 200; i++) { try { if ((await fetch(url('/ping'))).ok) break; } catch {} await new Promise(r => setTimeout(r, 100)); }
    return { home, url, call };
  };
  const port = 41000 + Math.floor(Math.random() * 8000), token = 'a'.repeat(36), far = await start('far', { share: true, port, token }, { current: '0.1.54', available: '0.2.0', ready: true }); await far.call('dev:mock');
  const near = await start('near', { target: { hosts: ['127.0.0.1'], port, token, name: 'Far' } }, { current: '0.2.0' });
  const state = async () => (await near.call('remote:state')).value.state; for (let i = 0; i < 50 && await state() !== 'connected'; i++) await new Promise(r => setTimeout(r, 100)); assert.equal(await state(), 'connected'); const w = (await far.call('info')).value.workspace; assert.equal((await near.call('info')).value.workspace, w);
  await near.call('operations:resume', (await near.call('info')).value.operations[0].id);
  // There to here: a picture of the chat, a sound, a picture of the project.
  const out = path.join(w, '.dispatch', 'outputs'); fs.mkdirSync(out, { recursive: true }); for (const f of [path.join(out, 'a.png'), path.join(out, 'b.wav'), path.join(w, 'c.png')]) fs.writeFileSync(f, 'bytes of ' + path.basename(f));
  for (const [kind, file, name] of [['chat', path.join(out, 'a.png'), 'a.png'], ['chat', path.join(out, 'b.wav'), 'b.wav'], ['project', 'c.png', 'c.png']]) { const r = await near.call('core:fetch', kind, file); assert.ok(r.value?.startsWith(near.home), JSON.stringify(r)); assert.equal(fs.readFileSync(r.value, 'utf8'), 'bytes of ' + name); }
  assert.match((await near.call('core:fetch', 'chat', path.join(out, 'gone.png'))).error, /not available/);
  // Here to there: attachments, and a folder dropped on the tree.
  const mine = path.join(near.home, 'mine'); fs.mkdirSync(path.join(mine, 'in'), { recursive: true }); fs.writeFileSync(path.join(mine, 'in', 'x.txt'), 'hello'); fs.writeFileSync(path.join(near.home, 'big.txt'), 'attached');
  const went = await near.call('core:attach', [path.join(near.home, 'big.txt')]), sent = went.value; assert.equal(sent?.length, 1, JSON.stringify(went)); assert.ok(sent[0].startsWith(w), sent[0]); assert.equal(fs.readFileSync(sent[0], 'utf8'), 'attached');
  assert.equal((await near.call('core:drop', '', [mine])).error, undefined); assert.equal(fs.readFileSync(path.join(w, 'mine', 'in', 'x.txt'), 'utf8'), 'hello');
  // The other computer has an older version: it is named, and updated from here.
  const versions = async () => (await near.call('remote:state')).value.versions; for (let i = 0; i < 50 && !await versions(); i++) await new Promise(r => setTimeout(r, 100));
  assert.deepEqual([(await versions()).old, (await versions()).theirs], ['there', '0.1.54']); assert.equal((await near.call('update:status')).value.current, '0.2.0');
  await near.call('core:later'); assert.deepEqual([(await versions()).later, (await versions()).old], [true, 'there']);
  assert.equal((await near.call('core:update', 'there')).value, true); for (let i = 0; i < 50 && (await versions()).old; i++) await new Promise(r => setTimeout(r, 100)); assert.equal((await versions()).theirs, '0.2.0'); assert.equal((await versions()).old, '');
  // Choosing a folder there: the window is asked, and its answer comes back.
  const stop = new AbortController(), ear = await fetch(near.url('/events'), { signal: stop.signal }); let heard = ''; const reading = (async () => { try { for await (const c of ear.body) heard += Buffer.from(c); } catch {} })();
  const pick = near.call('core:pick', { folder: true }); for (let i = 0; i < 50 && !heard.includes('remote:dialog'); i++) await new Promise(r => setTimeout(r, 100));
  const asked = JSON.parse(heard.split('\n').find(l => l.includes('remote:dialog')).slice(6)).value; await near.call('remote:answer', asked.id, { canceled: false, filePaths: [w] }); assert.equal((await pick).value, w); stop.abort(); await reading;
});
