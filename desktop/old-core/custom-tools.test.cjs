const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { create, strip } = require('./custom-tools.cjs');

function fakeSpawn(calls) {
  return (file, args, opts) => {
    const t = { pid: 0, file, args, opts, data: [], exit: [], written: [], onData(fn) { this.data.push(fn); }, onExit(fn) { this.exit.push(fn); }, write(d) { this.written.push(d); }, resize() {}, kill() { for (const fn of this.exit) fn({ exitCode: 0 }); } };
    calls.push(t); return t;
  };
}
const setup = () => { const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-ctools-')); const calls = []; return { dir, calls, tools: create({ dir: () => dir, spawn: fakeSpawn(calls), platform: 'linux' }) }; };

test('custom tools: saved with an id from the name, a command or a note is needed', () => {
  const { tools, dir } = setup();
  assert.throws(() => tools.save({ name: '' }), /name/);
  assert.throws(() => tools.save({ name: 'Empty' }), /command to run, a note/);
  const a = tools.save({ name: 'Image API', command: 'npm start', note: 'Read /help', autostart: true });
  const b = tools.save({ name: 'Image API', note: 'second one' });
  assert.equal(a.id, 'image-api'); assert.equal(b.id, 'image-api-2');
  assert.equal(tools.save({ name: 'Note only', note: 'x', autostart: true }).autostart, false, 'nothing to start');
  tools.save({ ...a, note: 'Read GET /help first' });
  assert.equal(tools.list().find(t => t.id === 'image-api').note, 'Read GET /help first');
  tools.remove('image-api-2');
  assert.deepEqual(tools.list().map(t => t.id), ['image-api', 'note-only']);
  fs.rmSync(dir, { recursive: true, force: true });
});

test('custom tools: the command runs in a terminal, its text goes to the log agents read, and the prompt names it', async () => {
  const { tools, dir, calls } = setup();
  const t = tools.save({ name: 'Bridge', command: 'node server.js', cwd: dir, note: 'API at http://127.0.0.1:3210' });
  tools.save({ name: 'Hidden', note: 'secret', agents: false });
  assert.equal(tools.start(t.id), 'ctool-bridge');
  assert.equal(calls.length, 1); assert.deepEqual(calls[0].args, ['-lc', 'node server.js']); assert.equal(calls[0].opts.cwd, dir);
  assert.equal(tools.start(t.id), 'ctool-bridge'); assert.equal(calls.length, 1, 'already running: not started twice');
  for (const fn of calls[0].data) fn('\x1b[32mSign in to ChatGPT in the window\x1b[0m\r\n');
  assert.match(tools.output('ctool-bridge'), /Sign in/);
  assert.equal(tools.input('ctool-bridge', 'y\r'), true); assert.deepEqual(calls[0].written, ['y\r']);
  await new Promise(r => setTimeout(r, 600));
  assert.match(fs.readFileSync(path.join(dir, 'tools', 'bridge.log'), 'utf8'), /Sign in to ChatGPT in the window/);
  const p = tools.prompt();
  assert.match(p, /Bridge \[id bridge\] \(Dispatch runs it for the user; its terminal output is in .*bridge\.log/); assert.match(p, /API at http:\/\/127\.0\.0\.1:3210/);
  assert.doesNotMatch(p, /secret/);
  assert.equal(tools.list().find(x => x.id === 'bridge').running, true);
  tools.stop(t.id);
  assert.equal(tools.list().find(x => x.id === 'bridge').running, false);
  fs.rmSync(dir, { recursive: true, force: true });
});

test('custom tools: a tool stopped by hand stays off at the next launch until started again; quitting does not count', () => {
  const { tools, dir, calls } = setup();
  const a = tools.save({ name: 'Bridge', command: 'node a.js', autostart: true });
  const b = tools.save({ name: 'Other', command: 'node b.js', autostart: true });
  tools.autostart(); assert.equal(calls.length, 2);
  tools.stop(a.id);
  assert.equal(tools.list().find(t => t.id === a.id).stopped, true);
  tools.stopAll();
  assert.equal(tools.list().find(t => t.id === b.id).stopped, undefined, 'quitting is not a manual stop');
  const next = create({ dir: () => dir, spawn: fakeSpawn(calls), platform: 'linux' });
  next.autostart(); assert.deepEqual(calls.slice(2).map(c => c.args[1]), ['node b.js'], 'only the tool not stopped by hand starts');
  next.save({ ...next.list().find(t => t.id === a.id), note: 'edited' });
  assert.equal(next.list().find(t => t.id === a.id).stopped, true, 'editing keeps it off');
  next.start(a.id); assert.equal(next.list().find(t => t.id === a.id).stopped, undefined, 'starting by hand turns autostart back on');
  next.stopAll(); try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch {}
});

test('custom tools: windows runs the command line through cmd as typed; ANSI is stripped from the log', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-ctools-')); const calls = [];
  const tools = create({ dir: () => dir, spawn: fakeSpawn(calls), platform: 'win32' });
  const bat = path.join(dir, 'start api.bat'); fs.writeFileSync(bat, '@echo off');
  const t = tools.save({ name: 'x', command: `"${bat}" --port 1` });
  tools.start(t.id);
  assert.equal(calls[0].args, `/d /s /c ""${bat}" --port 1"`);
  assert.equal(calls[0].opts.cwd, dir, 'a command given by its path runs in that folder');
  assert.equal(strip('\x1b[1mbold\x1b[0m\x1b]0;title\x07 ok\x1b[2Cx'), 'bold ok x');
  tools.stopAll(); try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch {} // the stopped process may still hold its log for a moment on Windows
});

test('custom tools: the boss is told how to restart and read logs; log tail returns the last lines', () => {
  const { tools, dir, calls } = setup();
  tools.save({ name: 'Grab', command: 'node server.js', note: 'Downloads media' });
  assert.match(tools.prompt(true), /\[id grab\]/);
  assert.match(tools.prompt(true), /dispatch tool restart <id>/);
  assert.doesNotMatch(tools.prompt(false), /dispatch tool/);
  assert.match(tools.prompt(false), /tell your lead/);
  tools.start('grab');
  for (const fn of calls[0].data) fn('one\ntwo\nthree\n');
  assert.equal(tools.tail('grab', 2).trim().split('\n').pop(), 'three');
  assert.ok(tools.tail('grab', 1000).split('\n').length <= 200);
  tools.stopAll();
  // The log is flushed on a timer; a write landing during cleanup must not fail the test (Windows: ENOTEMPTY/EBUSY).
  try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5 }); } catch {}
});

// Auto-detection of a tool's own screen (GET /dispatch.json, else HTML at /).
const reply = (body, type) => ({ ok: true, headers: { get: () => type }, text: async () => body, body: { cancel: async () => {} } });
const withFetch = routes => { const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-ctools-')); const asked = []; const fetchImpl = async url => { asked.push(url); const r = routes[url]; if (!r) throw new Error('down'); return r; }; return { dir, asked, tools: create({ dir: () => dir, spawn: fakeSpawn([]), platform: 'linux', fetchImpl, retryMs: [] }) }; };

test('detect: /dispatch.json gives the page and icon, cached apart from a manual page', async () => {
  const { tools, dir } = withFetch({ 'http://127.0.0.1:3210/dispatch.json': reply(JSON.stringify({ name: 'Bridge', page: '/', icon: 'cube' }), 'application/json') });
  const t = tools.save({ name: 'Bridge', note: 'API at http://127.0.0.1:3210' });
  await tools.detect(t.id);
  const x = tools.list()[0];
  assert.equal(x.detectedPage, 'http://127.0.0.1:3210/'); assert.equal(x.pageUrl, 'http://127.0.0.1:3210/'); assert.equal(x.pageIcon, 'cube'); assert.equal(x.page, undefined);
  tools.save({ ...x, hidden: true }); assert.equal(tools.list()[0].pageUrl, '', 'hidden: no button'); assert.equal(tools.list()[0].detectedPage, 'http://127.0.0.1:3210/', 'cache kept');
  fs.rmSync(dir, { recursive: true, force: true });
});

test('detect: no manifest falls back to an HTML page at /', async () => {
  const { tools, dir } = withFetch({ 'http://127.0.0.1:3300/': reply('<html>', 'text/html; charset=utf-8') });
  const t = tools.save({ name: 'Web', command: 'node s.js --url http://localhost:3300' });
  await tools.detect(t.id);
  assert.equal(tools.list()[0].pageUrl, 'http://127.0.0.1:3300/');
  fs.rmSync(dir, { recursive: true, force: true });
});

test('detect: JSON at / is not a page, and a non-local manifest page is rejected', async () => {
  const a = withFetch({ 'http://127.0.0.1:3400/': reply('{}', 'application/json') });
  await a.tools.detect(a.tools.save({ name: 'Api', note: 'http://127.0.0.1:3400' }).id); assert.equal(a.tools.list()[0].pageUrl, '');
  const b = withFetch({ 'http://127.0.0.1:3500/dispatch.json': reply(JSON.stringify({ page: 'https://evil.example/x', icon: 'https://evil.example/i.svg' }), 'application/json'), 'http://127.0.0.1:3500/': reply('x', 'application/json') });
  await b.tools.detect(b.tools.save({ name: 'Evil', note: 'http://127.0.0.1:3500' }).id); assert.equal(b.tools.list()[0].pageUrl, '');
  const c = withFetch({ 'http://127.0.0.1:3600/dispatch.json': reply(JSON.stringify({ page: '/ui', icon: 'https://evil.example/i.svg' }), 'application/json') });
  await c.tools.detect(c.tools.save({ name: 'Ok', note: 'http://127.0.0.1:3600' }).id); assert.equal(c.tools.list()[0].pageUrl, 'http://127.0.0.1:3600/ui'); assert.equal(c.tools.list()[0].pageIcon, '');
  for (const x of [a, b, c]) fs.rmSync(x.dir, { recursive: true, force: true });
  assert.throws(() => a.tools.save({ name: 'Bad', note: 'x', page: 'https://example.com' }), /local address/);
});

test('detect: a manual page wins and nothing is asked', async () => {
  const { tools, dir, asked } = withFetch({ 'http://127.0.0.1:3210/dispatch.json': reply(JSON.stringify({ page: '/other' }), 'application/json') });
  const t = tools.save({ name: 'Manual', note: 'http://127.0.0.1:3210', page: 'http://127.0.0.1:3999' });
  assert.equal(await tools.detect(t.id), null); assert.equal(asked.length, 0);
  assert.equal(tools.list()[0].pageUrl, 'http://127.0.0.1:3999');
  fs.rmSync(dir, { recursive: true, force: true });
});

test('detect: stale cache is dropped when port changes on save or disappears on detect', async () => {
  const { tools, dir } = withFetch({
    'http://127.0.0.1:3210/dispatch.json': reply(JSON.stringify({ page: '/app', icon: 'cube' }), 'application/json'),
  });
  const t = tools.save({ name: 'Bridge', note: 'http://127.0.0.1:3210' });
  await tools.detect(t.id);
  assert.equal(tools.list()[0].detectedPage, 'http://127.0.0.1:3210/app');
  assert.equal(tools.list()[0].detectedIcon, 'cube');
  // Editing note with same port keeps cache
  tools.save({ ...tools.list()[0], note: 'http://127.0.0.1:3210 (v2)' });
  assert.equal(tools.list()[0].detectedPage, 'http://127.0.0.1:3210/app');
  // Changing port drops cache immediately on save
  tools.save({ ...tools.list()[0], note: 'http://127.0.0.1:3220' });
  assert.equal(tools.list()[0].detectedPage, undefined);
  assert.equal(tools.list()[0].detectedIcon, undefined);
  // Seed cache again, then clear via detect() when no port is found
  const dir2 = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-ctools-'));
  const t2 = create({ dir: () => dir2, spawn: fakeSpawn([]), platform: 'linux', fetchImpl: async () => reply(JSON.stringify({ page: '/' }), 'application/json'), retryMs: [] });
  const item = t2.save({ name: 'X', note: 'http://127.0.0.1:3210' });
  await t2.detect(item.id);
  assert.equal(t2.list()[0].detectedPage, 'http://127.0.0.1:3210/');
  fs.writeFileSync(path.join(dir2, 'custom-tools.json'), JSON.stringify([{ ...t2.list()[0], note: 'no port' }]));
  await t2.detect(item.id);
  assert.equal(t2.list()[0].detectedPage, undefined);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.rmSync(dir2, { recursive: true, force: true });
});

test('detect: manifest page/icon must match probed port and local host', async () => {
  const wrongPort = withFetch({
    'http://127.0.0.1:3500/dispatch.json': reply(JSON.stringify({ page: 'http://127.0.0.1:9999/ui', icon: 'http://127.0.0.1:9999/i.png' }), 'application/json'),
    'http://127.0.0.1:3500/': reply('{}', 'application/json'),
  });
  await wrongPort.tools.detect(wrongPort.tools.save({ name: 'BadPort', note: 'http://127.0.0.1:3500' }).id);
  assert.equal(wrongPort.tools.list()[0].pageUrl, '');

  const wrongIconPort = withFetch({
    'http://127.0.0.1:3501/dispatch.json': reply(JSON.stringify({ page: 'http://localhost:3501/ui', icon: 'http://localhost:8080/i.png' }), 'application/json'),
  });
  await wrongIconPort.tools.detect(wrongIconPort.tools.save({ name: 'LocalhostSamePort', note: 'http://127.0.0.1:3501' }).id);
  assert.equal(wrongIconPort.tools.list()[0].pageUrl, 'http://localhost:3501/ui');
  assert.equal(wrongIconPort.tools.list()[0].pageIcon, '');

  fs.rmSync(wrongPort.dir, { recursive: true, force: true });
  fs.rmSync(wrongIconPort.dir, { recursive: true, force: true });
});

test('detect: prefers command port over note, tries multiple ports, and falls back to localhost/::1', async () => {
  // Command port (3301) is tried before note port (3302)
  const cmdFirst = withFetch({
    'http://127.0.0.1:3301/': reply('<html>', 'text/html'),
    'http://127.0.0.1:3302/': reply('<html>', 'text/html'),
  });
  await cmdFirst.tools.detect(cmdFirst.tools.save({ name: 'CmdFirst', command: 'node s.js --port 3301', note: 'http://127.0.0.1:3302' }).id);
  assert.equal(cmdFirst.tools.list()[0].pageUrl, 'http://127.0.0.1:3301/');

  // First port down, second port answers
  const multiPort = withFetch({
    'http://127.0.0.1:3311/': reply('<html>', 'text/html'),
  });
  await multiPort.tools.detect(multiPort.tools.save({ name: 'Multi', command: 'node s.js --port 3310', note: 'http://127.0.0.1:3311' }).id);
  assert.equal(multiPort.tools.list()[0].pageUrl, 'http://127.0.0.1:3311/');

  // 127.0.0.1 refuses, localhost or [::1] answers
  const ipv6 = withFetch({
    'http://[::1]:3320/dispatch.json': reply(JSON.stringify({ page: '/v6' }), 'application/json'),
  });
  await ipv6.tools.detect(ipv6.tools.save({ name: 'V6', note: 'http://127.0.0.1:3320' }).id);
  assert.equal(ipv6.tools.list()[0].pageUrl, 'http://[::1]:3320/v6');

  for (const x of [cmdFirst, multiPort, ipv6]) fs.rmSync(x.dir, { recursive: true, force: true });
});

test('detect: continues slow retries while running and retries on save when running', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-ctools-'));
  let attempts = 0;
  const tools = create({
    dir: () => dir,
    spawn: fakeSpawn([]),
    platform: 'linux',
    retryMs: [5],
    slowRetryMs: 10,
    maxRetryMs: 500,
    fetchImpl: async url => {
      if (url.endsWith('/dispatch.json') && url.includes('127.0.0.1')) attempts++;
      if (attempts >= 3 && url.startsWith('http://127.0.0.1:') && url.endsWith('/')) return reply('<html>', 'text/html');
      throw new Error('booting');
    },
  });
  const t = tools.save({ name: 'SlowBoot', command: 'node s.js --port 3399' });
  tools.start(t.id);
  await new Promise(r => setTimeout(r, 80));
  assert.equal(tools.list()[0].pageUrl, 'http://127.0.0.1:3399/');
  // Now edit while running (port change triggers detect with retry)
  attempts = 0;
  tools.save({ ...tools.list()[0], command: 'node s.js --port 3400' });
  await new Promise(r => setTimeout(r, 80));
  assert.equal(tools.list()[0].pageUrl, 'http://127.0.0.1:3400/');
  tools.stopAll();
  try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5 }); } catch {}
});

test('icon: kept while the tool is stopped (saved copy, else the favicon in its folder); only local images', async () => {
  const svg = '<svg xmlns="http://www.w3.org/2000/svg"/>';
  const img = { ok: true, headers: { get: () => 'image/svg+xml' }, arrayBuffer: async () => new TextEncoder().encode(svg).buffer, body: { cancel: async () => {} } };
  const { tools, dir } = withFetch({ 'http://127.0.0.1:3240/favicon.svg': img, 'http://127.0.0.1:3240/page': reply('<html>', 'text/html') });
  const t = tools.save({ name: 'Grab', note: 'x', page: 'http://127.0.0.1:3240' });
  assert.equal(tools.list()[0].iconData, '');
  assert.equal(await tools.rememberIcon(t.id, 'https://evil.example/favicon.svg'), false);
  assert.equal(await tools.rememberIcon(t.id, 'http://127.0.0.1:9999/favicon.svg'), false, 'other port');
  assert.equal(await tools.rememberIcon(t.id, 'http://127.0.0.1:3240/page'), false, 'not an image');
  assert.equal(await tools.rememberIcon(t.id, 'http://127.0.0.1:3240/favicon.svg'), true);
  const data = 'data:image/svg+xml;base64,' + Buffer.from(svg).toString('base64');
  assert.equal(tools.list()[0].iconData, data);
  tools.save({ ...tools.list()[0], note: 'edited' });
  assert.equal(tools.list()[0].iconData, data, 'kept on edit');
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-ctools-cwd-'));
  fs.mkdirSync(path.join(folder, 'public')); fs.writeFileSync(path.join(folder, 'public', 'favicon.svg'), svg);
  const u = tools.save({ name: 'Social', note: 'x', cwd: folder, page: 'http://127.0.0.1:3220' });
  assert.equal(tools.list().find(x => x.id === u.id).iconData, data, 'favicon from the folder');
  for (const d of [dir, folder]) fs.rmSync(d, { recursive: true, force: true });
});
