const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const V = require('./vault.cjs');
const C = require('./vault-capture.cjs');

const tmp = n => fs.mkdtempSync(path.join(os.tmpdir(), `dispatch-capture-${n}-`));
const put = (root, rel, text) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };
const read = (root, rel) => fs.readFileSync(path.join(root, ...rel.split('/')), 'utf8');
const openVault = () => { const root = tmp('v'), state = tmp('s'); return { root, state, vault: V.openVault({ root, stateDir: state, store: 'memory' }) }; };
const AT = '2026-12-12T14:03:00';

test('quick capture: an unticked line in the day file, once per id, CRLF and receipts kept', async () => {
  const { root, vault } = openVault();
  put(root, 'daily/2026-12-12.md', '---\r\n{"kind": "daily"}\r\n---\r\n# 2026-12-12\r\n\r\n## 09:00 · demo\r\n<!-- receipt:aa:bb -->\r\nİş bitti.\r\n');
  const r1 = await C.capture(vault, { text: 'Mac için sertifika işini sor', project: 'demo', at: AT, id: 'n1' });
  assert.equal(r1.path, 'daily/2026-12-12.md');
  const r2 = await C.capture(vault, { text: 'İkinci not\nikinci satır', at: AT, id: 'n2' });
  assert.equal(r2.status, 'written');
  assert.equal((await C.capture(vault, { text: 'Mac için sertifika işini sor', project: 'demo', at: AT, id: 'n1' })).status, 'unchanged', 'the same request writes once');
  const text = read(root, 'daily/2026-12-12.md');
  assert.ok(text.startsWith('---\r\n{"kind": "daily"}'), 'the receipt part is untouched');
  assert.ok(!/[^\r]\n/.test(text), 'CRLF stays CRLF');
  assert.match(text, /## Gelen kutusu\r\n\r\n- \[ \] 14:03 · demo · Mac için sertifika işini sor <!-- yakala:n1 -->\r\n- \[ \] 14:03 · İkinci not <!-- yakala:n2 -->\r\n {6}ikinci satır\r\n$/);
  const open = C.pending(vault, { days: 400 });
  assert.deepEqual(open.map(x => [x.id, x.project, x.text]), [['n1', 'demo', 'Mac için sertifika işini sor'], ['n2', '', 'İkinci not\nikinci satır']]);
  await C.settle(vault, { path: 'daily/2026-12-12.md', id: 'n1' });
  assert.deepEqual(C.pending(vault, { days: 400 }).map(x => x.id), ['n2']);
  assert.match(read(root, 'daily/2026-12-12.md'), /- \[x\] 14:03 · demo · Mac/);
  await assert.rejects(C.capture(vault, { text: 'anahtar sk-proj-abcdefghijklmnopqrstuvwx1234', at: AT }), /Refused/);
  await assert.rejects(C.capture(vault, { text: '   ' }), /empty/);
});

test('a new day file gets a daily frontmatter and the inbox section', async () => {
  const { root, vault } = openVault();
  await C.capture(vault, { text: 'ilk not', at: '2026-12-13T08:05:00', id: 'x' });
  assert.equal(read(root, 'daily/2026-12-13.md'), '---\n{\n  "kind": "daily",\n  "date": "2026-12-13"\n}\n---\n# 2026-12-13\n\n## Gelen kutusu\n\n- [ ] 08:05 · ilk not <!-- yakala:x -->\n');
});

const claudeLog = (...lines) => lines.map(l => JSON.stringify(l)).join('\n') + '\n';
test('session trace from a Claude Code transcript: rewritten in place, secrets masked', async () => {
  const { root, vault } = openVault(), dir = tmp('t'), file = path.join(dir, 's.jsonl'), cwd = path.join(dir, 'proje');
  const turns = [
    { type: 'user', timestamp: '2026-12-12T10:00:00Z', message: { role: 'user', content: '<command-name>/clear</command-name>' } },
    { type: 'user', timestamp: '2026-12-12T10:01:00Z', message: { role: 'user', content: 'Giriş sayfasını düzelt, token: abcdefgh12345678' } },
    { type: 'assistant', timestamp: '2026-12-12T10:02:00Z', message: { role: 'assistant', content: [{ type: 'tool_use', name: 'Edit', input: { file_path: path.join(cwd, 'src', 'giris.tsx') } }] } },
    { type: 'user', timestamp: '2026-12-12T10:02:01Z', message: { role: 'user', content: [{ type: 'tool_result', content: 'ok' }] } },
  ];
  fs.writeFileSync(file, claudeLog(...turns));
  const r = await C.trace(vault, { client: 'claude', session: 'sess-1', transcript: file, cwd, project: 'demo' });
  assert.equal(r.status, 'created');
  let day = read(root, r.path);
  assert.match(day, /· demo · Claude Code oturumu\n<!-- oturum:claude:[0-9a-f]{12} -->\n/);
  assert.match(day, /1 istem/); assert.match(day, /`src\/giris.tsx`/);
  assert.ok(!day.includes('abcdefgh12345678'), 'a secret in the prompt is masked');
  // the next event of the same session replaces its block; another session gets its own
  fs.writeFileSync(file, claudeLog(...turns, { type: 'user', timestamp: '2026-12-12T10:30:00Z', message: { role: 'user', content: [{ type: 'text', text: 'Testleri de çalıştır' }] } }));
  await C.trace(vault, { client: 'claude', session: 'sess-1', transcript: file, cwd, project: 'demo' });
  await C.capture(vault, { text: 'arada bir not', at: r.day + 'T11:00:00', id: 'arada' });
  day = read(root, r.path);
  assert.equal(day.match(/oturum:claude:/g).length, 1); assert.match(day, /2 istem/);
  assert.match(day, /yakala:arada/);
  assert.equal((await C.trace(vault, { client: 'claude', session: 'bos', transcript: path.join(dir, 'yok.jsonl') })).status, 'skipped');
});

test('Codex transcript: prompts and patched files; exec runs are skipped', () => {
  const dir = tmp('c'), f = path.join(dir, 'rollout.jsonl');
  fs.writeFileSync(f, claudeLog(
    { timestamp: '2026-12-12T09:00:00Z', type: 'session_meta', payload: { id: 'x', originator: 'codex_cli_rs', source: 'cli' } },
    { timestamp: '2026-12-12T09:00:05Z', type: 'event_msg', payload: { type: 'user_message', message: 'README düzelt' } },
    { timestamp: '2026-12-12T09:01:00Z', type: 'response_item', payload: { type: 'custom_tool_call', name: 'apply_patch', input: '*** Begin Patch\n*** Update File: README.md\n@@\n-a\n+b\n*** End Patch' } },
  ));
  const s = C.summarize('codex', f);
  assert.deepEqual([s.prompts, s.first, s.files, s.skip], [1, 'README düzelt', ['README.md'], false]);
  fs.writeFileSync(f, claudeLog({ type: 'session_meta', payload: { originator: 'codex_exec' } }, { type: 'event_msg', payload: { type: 'user_message', message: 'x' } }));
  assert.equal(C.summarize('codex', f).skip, true);
});

test('inbox: CLI and hook requests are applied, refused ones kept with the reason, nothing while vault mode is off', async () => {
  const { root, vault } = openVault(), g = tmp('g');
  C.enqueue(g, { id: 'ok1', kind: 'capture', text: 'CLI notu', project: 'demo', at: AT, wait: true });
  C.enqueue(g, { id: 'bad1', kind: 'capture', text: 'parola: SuperGizli123', at: AT, wait: true });
  C.enqueue(g, { id: 'bad2', kind: 'nope' });
  assert.deepEqual(await C.drain({ globalDir: g, openVault: () => null }), { done: 0, rejected: 0, waiting: 3 }, 'vault mode off: requests wait');
  const r = await C.drain({ globalDir: g, openVault: () => vault });
  assert.deepEqual(r, { done: 1, rejected: 2, waiting: 0 });
  assert.match(read(root, 'daily/2026-12-12.md'), /- \[ \] 14:03 · demo · CLI notu <!-- yakala:ok1 -->/);
  const dir = C.inboxDir(g);
  assert.equal(JSON.parse(fs.readFileSync(path.join(dir, 'ok1.result.json'), 'utf8')).ok, true);
  assert.match(JSON.parse(fs.readFileSync(path.join(dir, 'bad1.result.json'), 'utf8')).error, /Refused/);
  const box = C.inbox(g);
  assert.equal(box.waiting, 0); assert.equal(box.rejected.length, 2);
  assert.ok(!JSON.stringify(box).includes('SuperGizli123'), 'a refused secret is not kept in clear text');
  C.dismiss(g, box.rejected[0].file);
  assert.equal(C.inbox(g).rejected.length, 1);
  assert.throws(() => C.dismiss(g, '../../x.txt'), /Not a request/);
});

test('inbox: a refused older version never removes a newer one written meanwhile', async () => {
  const { vault } = openVault(), g = tmp('g'), dir = C.inboxDir(g);
  const name = 'trace-claude-abc';
  C.enqueue(g, { id: name, kind: 'trace', session: 's', transcript: 'eski', at: AT });
  let calls = 0;
  const apply = async (_v, req) => {
    calls++;
    if (req.transcript === 'eski') { C.enqueue(g, { id: name, kind: 'trace', session: 's', transcript: 'yeni', at: AT }); throw new Error('bozuk istek'); }
    return { status: 'written' };
  };
  assert.deepEqual(await C.drain({ globalDir: g, openVault: () => vault, apply }), { done: 0, rejected: 1, waiting: 0 });
  assert.equal(JSON.parse(fs.readFileSync(path.join(dir, name + '.json'), 'utf8')).transcript, 'yeni', 'the newer version is still waiting');
  const box = C.inbox(g);
  assert.equal(box.waiting, 1); assert.equal(box.rejected.length, 1);
  assert.deepEqual(await C.drain({ globalDir: g, openVault: () => vault, apply }), { done: 1, rejected: 0, waiting: 0 });
  assert.equal(calls, 2);
  assert.deepEqual(fs.readdirSync(dir).filter(f => !fs.statSync(path.join(dir, f)).isDirectory()), []);
  // a passing failure puts the version back, unless a newer one arrived
  // a passing failure gives the version back under its own name; a newer version written meanwhile is never overwritten
  C.enqueue(g, { id: name, kind: 'trace', session: 's', transcript: 'v1', at: AT });
  await C.drain({ globalDir: g, openVault: () => vault, apply: async (_v, req) => { if (req.transcript === 'v1') { C.enqueue(g, { id: name, kind: 'trace', session: 's', transcript: 'v2', at: AT }); throw new Error('EBUSY: lock'); } return {}; } });
  assert.equal(JSON.parse(fs.readFileSync(path.join(dir, name + '.json'), 'utf8')).transcript, 'v2');
  const back = fs.readdirSync(dir).filter(f => /\.claimed$/.test(f));
  assert.equal(back.length, 1); assert.equal(C.claimInfo(back[0]).pid, 0, 'given back, free for the next run');
  const order = [];
  await C.drain({ globalDir: g, openVault: () => vault, apply: async (_v, req) => { order.push(req.transcript); return {}; } });
  assert.deepEqual(order, ['v1', 'v2'], 'the older version first, then the newer one');
  assert.equal(fs.readdirSync(dir).filter(f => !fs.statSync(path.join(dir, f)).isDirectory()).length, 0);
});

test('inbox: a claim held by a running owner is never taken, however old its file; a dead owner\'s claim is', async () => {
  const { vault } = openVault(), g = tmp('g'), dir = C.inboxDir(g);
  C.enqueue(g, { id: 'uzun', kind: 'capture', text: 'x', at: AT });
  let release, calls = 0;
  const first = C.drain({ globalDir: g, openVault: () => vault, apply: () => { calls++; return new Promise(r => { release = r; }); } });
  await new Promise(r => setTimeout(r, 50));
  // the claim's file looks three minutes old (a rename keeps the old mtime); the owner (this process) still runs
  const held = fs.readdirSync(dir).find(f => /\.claimed$/.test(f));
  const old = new Date(Date.now() - 3 * 60000); fs.utimesSync(path.join(dir, held), old, old);
  assert.deepEqual(await C.drain({ globalDir: g, openVault: () => vault, apply: async () => { calls++; return {}; } }), { done: 0, rejected: 0, waiting: 0 });
  release({}); assert.equal((await first).done, 1);
  assert.equal(calls, 1, 'applied once');
  // a claim whose owner process has exited is taken over
  const { execFileSync } = require('node:child_process');
  const dead = Number(execFileSync(process.execPath, ['-e', 'process.stdout.write(String(process.pid))']));
  fs.writeFileSync(path.join(dir, C.claimName('yetim', Date.now(), dead)), JSON.stringify({ id: 'yetim', kind: 'capture', text: 'yetim not', at: AT }));
  const got = [];
  assert.equal((await C.drain({ globalDir: g, openVault: () => vault, apply: async (_v, req) => { got.push(req.text); return {}; } })).done, 1);
  assert.deepEqual(got, ['yetim not']);
});

test('inbox: a claim taken over after an hour gets a fresh owner time and is not taken again meanwhile', async () => {
  const { vault } = openVault(), g = tmp('g'), dir = C.inboxDir(g);
  fs.mkdirSync(dir, { recursive: true });
  const hourAgo = Date.now() - 2 * 3600000;
  // owner looks alive (this process id) but took it two hours ago: a reused process id
  fs.writeFileSync(path.join(dir, C.claimName('eski', hourAgo, process.pid, hourAgo)), JSON.stringify({ id: 'eski', kind: 'capture', text: 'x', at: AT }));
  let calls = 0, release;
  const first = C.drain({ globalDir: g, openVault: () => vault, apply: () => { calls++; return new Promise(r => { release = r; }); } });
  await new Promise(r => setTimeout(r, 50));
  const held = fs.readdirSync(dir).find(f => /\.claimed$/.test(f));
  const info = C.claimInfo(held);
  assert.equal(info.start, hourAgo, 'the request keeps its age for ordering');
  assert.ok(Date.now() - info.taken < 60000, 'the new owner time is fresh');
  assert.deepEqual(await C.drain({ globalDir: g, openVault: () => vault, apply: async () => { calls++; return {}; } }), { done: 0, rejected: 0, waiting: 0 });
  release({}); await first;
  assert.equal(calls, 1, 'applied once');
});

test('inbox: claims left in the formats of earlier versions are taken over and applied', async () => {
  const { vault } = openVault(), g = tmp('g'), dir = C.inboxDir(g);
  fs.mkdirSync(dir, { recursive: true });
  const t = Date.now() - 600000;
  const { execFileSync } = require('node:child_process');
  const dead = Number(execFileSync(process.execPath, ['-e', 'process.stdout.write(String(process.pid))']));
  fs.writeFileSync(path.join(dir, `v1not.${t.toString(36)}0a1b2c3d.claimed`), JSON.stringify({ id: 'v1not', kind: 'capture', text: 'birinci biçim', at: AT }));
  fs.writeFileSync(path.join(dir, `v2not.${(t + 1).toString(36)}-0a1b2c3d.${dead}.claimed`), JSON.stringify({ id: 'v2not', kind: 'capture', text: 'ikinci biçim', at: AT }));
  assert.deepEqual([C.claimInfo(`v1not.${t.toString(36)}0a1b2c3d.claimed`).start, C.claimInfo(`v2not.${(t + 1).toString(36)}-0a1b2c3d.${dead}.claimed`).pid], [t, dead]);
  const got = [];
  assert.equal((await C.drain({ globalDir: g, openVault: () => vault, apply: async (_v, req) => { got.push(req.text); return {}; } })).done, 2);
  assert.deepEqual(got, ['birinci biçim', 'ikinci biçim'], 'oldest first');
  assert.equal(fs.readdirSync(dir).filter(f => /\.claimed$/.test(f)).length, 0);
});
