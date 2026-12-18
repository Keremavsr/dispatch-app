const { test, assert, fs, os, path, old, rust, js, same, temp, files, put, pair, HOME } = require('./common.cjs'), http = require('node:http'), { execFileSync } = require('node:child_process');
const value = async (fn, ...a) => { const r = await rust(fn, ...a); assert.equal(r.error, undefined, `${fn}: ${r.error}`); return r.value; };

test('roster: stopped agents stay stopped, a missing CLI parks one agent only', async () => {
  const { restartRoster } = old('roster.cjs'), fail = new Set(['gone', 'ğ 🙂']);
  for (const roster of [[], [{ name: 'boss' }, { name: 'fixer', stopped: true }, { name: 'coder' }, { name: 'gone' }, { name: 'scout' }], [{ name: 'ğ 🙂' }, { name: 'gone', stopped: true }, { name: 'gone', stopped: 0 }, { stopped: 1 }, { name: 'x', stopped: '' }]]) {
    const started = [], parked = [], failed = restartRoster(roster, { start: m => { if (fail.has(m.name)) throw new Error('"gemini" was not found. Install it or set its path in Settings.'); started.push(m.name); }, park: m => parked.push(m.name) });
    assert.deepEqual(await value('roster.restart', roster, [...fail]), JSON.parse(JSON.stringify({ started, parked, failed })));
  }
});

test('storage: the old data folder moves, both at once stops', async () => {
  const { migrate } = old('storage.cjs'), { A, B, both } = pair();
  const go = () => both('storage.migrate', d => [d], d => migrate(d));
  assert.equal((await go()).value, path.join(A, '.dispatch'));
  for (const d of [A, B]) { put(d, '.myarmy/ğ ş/keep.txt', 'veri'); put(d, '.myarmy/b', '2'); }
  await go(); assert.equal(fs.readFileSync(path.join(B, '.dispatch/ğ ş/keep.txt'), 'utf8'), 'veri'); assert.ok(!fs.existsSync(path.join(B, '.myarmy')));
  for (const d of [A, B]) put(d, '.myarmy/c', '3');
  assert.match((await go()).error, /^Both .* and .* exist; resolve them before starting Dispatch\.$/);
});

test('bus: only a whole message is one', async () => {
  const { parseMessage } = old('bus.cjs'), ok = { id: 'a', from: 'boss', to: 'ğ', text: 'merhaba 🙂', extra: [1, { b: 2 }], n: null };
  for (const t of [JSON.stringify(ok), JSON.stringify({ ...ok, id: 5 }), JSON.stringify({ ...ok, text: null }), JSON.stringify({ id: 'a', from: 'b', to: 'c' }), '[]', 'null', '5', '"x"', '', '{bozuk', ' ' + JSON.stringify(ok) + '\n', '{"id":"a","id":"b","from":"f","to":"t","text":""}', '{"text":"","to":"t","from":"f","id":"1","z":1,"a":2}'])
    await same('bus.parse', [t], () => parseMessage(t));
});

test('workflows: steps, the file, the prompts', async () => {
  const w = old('workflows.cjs');
  for (const b of ['', 'Giriş\n\n1. [reviewer] İncele\n   ikinci satır\n2) Yayınla\n\nson not\n3. [] boş etiket\n4.   \n  5. girintili\n\n    kod gibi\n10. [a]b', '1. [tester] Run tests\r\n\r\n2) Publish\r\n', 'not\n1.x\n1.\u00a0nbsp [t] x\n 99) [ç ğ] 🙂 emoji\n   \n\tdevam', '[x] önce\n1. [a b] c [d]\n   - madde', '1. [unclosed text\n 2. [ok] x', '\ufeff1. bom\n1.\u2028x']) await same('workflows.parseSteps', [b], () => w.parseSteps(b));
  const steps = [{ template: 'reviewer', instruction: 'Review the diff' }, { template: '', instruction: 'Do it\nsecond\r\n  third\n\n fourth' }, { template: '  ', instruction: '  ' }, { template: ' ç ', instruction: '' }, { template: '', instruction: '' }, { instruction: 'only text' }];
  for (const [s, n] of [[steps, 'Intro'], [steps, ' \n Not  \n'], [[], ''], [null, 'x'], [undefined, undefined], [steps.slice(2, 5), null]]) await same('workflows.serializeSteps', [s ?? null, n ?? null], () => w.serializeSteps(s, n));
  for (const x of [{ name: 'Release', description: 'Ship it: carefully', steps, notes: 'n' }, { name: 'İş #1', description: '# x', steps: [] }, { name: ' boşluk ', description: ' x', steps }, { name: '-x', description: 'a #b' }, { name: 5, description: 0 }, { name: 'q"t', description: "it's" }, {}, { name: 'ç', description: '\u00a0nb' }]) await same('workflows.serialize', [x], () => w.serialize(x));
  const all = [{ name: 'Release', description: 'Ship', steps: [{ template: 'tester', instruction: 'Run tests' }], notes: '' }, { name: 'Other', description: '', steps: [], notes: 'ğ' }, { name: 'Ç', steps }, {}];
  for (const t of [{ extra: { workflows: 'Release, Other ,,Ç, yok' } }, { extra: { workflows: 'Release' } }, { extra: {} }, {}, { extra: { workflows: 5 } }, { extra: { workflows: ' ' } }]) { await same('workflows.promptFor', [t, all], () => w.promptFor(t, all)); await same('workflows.mountedNames', [t], () => w.mountedNames(t)); }
  await same('workflows.catalogueFor', [all], () => w.catalogueFor(all)); await same('workflows.catalogueFor', [[]], () => w.catalogueFor([])); for (const x of all) await same('workflows.text', [x], () => w.text(x));
});

/** Both sides on the one home folder, one after the other: what each leaves under ~/.dispatch is compared. */
async function homeBoth(fn, args, call, prep = () => {}) {
  const dir = path.join(HOME, '.dispatch'), clear = () => fs.rmSync(dir, { recursive: true, force: true }); clear(); prep(); const r = await rust(fn, ...args), rf = files(dir); clear(); prep(); const j = await js(call), jf = files(dir); clear();
  const tidy = v => JSON.parse(JSON.stringify(v).replaceAll(JSON.stringify(HOME).slice(1, -1), '@')); assert.deepEqual(tidy(r), tidy(j), fn); assert.deepEqual(rf, jf, 'files after ' + fn); return j;
}
test('workflows: save, list, rename, remove in both scopes', async () => {
  const w = old('workflows.cjs'), { A, B, both } = pair(), steps = [{ template: 'reviewer', instruction: 'İncele\nikinci' }, { template: '', instruction: 'Yayınla 🙂' }];
  const save = x => both('workflows.save', d => [d, x(d)], d => w.save(d, x(d)));
  await save(() => ({ name: 'Release', description: 'Ship it: carefully', scope: 'project', steps })); await save(() => ({ name: 'Çok Özel/Ad!!', steps })); await save(() => ({ name: 'x', scope: 'bilinmeyen' })); await save(() => ({ name: '   ' })); await save(() => ({})); await save(() => ({ name: '###' }));
  await save(() => ({ name: 'Release', steps: [] }));
  for (const d of [A, B]) { put(d, '.dispatch/workflows/elle.md', '---\nname: Elle Yazılmış\n---\n\nnot\n1. [t] bir\n'); put(d, '.dispatch/workflows/Büyük.md', 'düz dosya'); put(d, '.dispatch/workflows/x.txt', 'x'); put(d, '.dispatch/workflows/bozuk.md', '---\nname: a\ndescription: b\n---\n\n1. x'); }
  await both('workflows.list', d => [d], d => w.list(d));
  const r = (await both('workflows.list', d => [d], d => w.list(d))).value.find(x => x.name === 'Release');
  await both('workflows.save', d => [d, { ...r, file: path.join(d, '.dispatch/workflows/release.md'), name: 'Ship' }], d => w.save(d, { ...r, file: path.join(d, '.dispatch/workflows/release.md'), name: 'Ship' }));
  await both('workflows.save', d => [d, { name: 'ship', file: path.join(d, '.dispatch/workflows/elle.md') }], d => w.save(d, { name: 'ship', file: path.join(d, '.dispatch/workflows/elle.md') }));
  await both('workflows.remove', d => [path.join(d, '.dispatch/workflows/ship.md')], d => w.remove(path.join(d, '.dispatch/workflows/ship.md')));
  for (const f of ['x.md', 'workflows/x.txt', 'C:\\a\\workflows\\', '']) await same('workflows.remove', [f], () => w.remove(f));
  assert.match((await rust('workflows.remove', path.join(B, '.dispatch/workflows/yok.md'))).error, /yok\.md/);
  // The global folder is the one of this computer's user.
  await homeBoth('workflows.save', [A, { name: 'Daily ğ', scope: 'global', steps, description: 'x' }], () => w.save(A, { name: 'Daily ğ', scope: 'global', steps, description: 'x' }));
  await homeBoth('workflows.list', [A], () => w.list(A), () => { put(HOME, '.dispatch/workflows/g.md', '---\nname: G\n---\n\n1. [t] x'); put(HOME, '.dispatch/workflows/İ.md', 'düz'); });
});
test('workflows: a hand-made file with capitals can be saved again (the old core said it already exists)', async () => {
  const d = temp(), f = put(d, '.dispatch/workflows/Release.md', '---\nname: Release\n---\n\n1. [t] bir\n'), x = (await value('workflows.list', d))[0];
  assert.equal(x.file, f); assert.equal(await value('workflows.save', d, { ...x, steps: [{ template: '', instruction: 'iki' }] }), path.join(d, '.dispatch/workflows/release.md'));
  assert.match(fs.readFileSync(f, 'utf8'), /1\. iki/); assert.equal(fs.readdirSync(path.join(d, '.dispatch/workflows')).length, 1);
});

// ---- skills ----
test('skills: links, folders, the lines on top of a SKILL.md', async () => {
  const s = old('skills.cjs');
  for (const x of ['https://github.com/anthropics/skills', 'https://github.com/anthropics/skills/tree/main/skills/pdf/', 'github.com/a/b/blob/dev/x/SKILL.md', 'a/b.git', 'HTTP://WWW.GitHub.com/A/B/tree/v1.0/x/y?z=1#h', 'https://github.com/a/b/tree/main', 'https://github.com/a/b/tree/main/', 'https://github.com/a/b/blob/main/SKILL.md', 'https://github.com/a/b/blob/main/x/skill.MD', 'a/b/c/d/', 'owner/repo/', 'https://gitlab.com/a/b', '', '   ', './a/b', 'a:b/c', '.a/b', 'a', 'https://github.com/a', 'https://github.com/ğ/b', ' https://github.com/a/b.git ', 'a/b/with space', 'a/b.git/x', null, 5])
    await same('skills.parseSource', [x], () => s.parseSource(x));
  for (const x of ['---\nname: pdf\ndescription: "Read PDFs"\n  and forms\n---\nbody', '\ufeff---\r\nname: \'x\'\r\ndescription: a: b\r\nlong: one\r\n   two\r\n\tthree\r\n---', '---\nname:\ndescription:  \n---', 'yok', '---\nname: a', '---\n---\n', '---\nkötü satır\n  girinti\nad-1_x: ğ 🙂 "\n---', '---\nname: "\nz: ""\ny: \'\n---', '---\nn:\u00a0x\r\nm: a\u2028b\n---']) await same('skills.frontmatter', [x], () => s.frontmatter(x));
});

function skillTree(d) {
  const sk = (dir, name, extra = '') => { put(d, `src/${dir}/SKILL.md`, `---\nname: ${name}\ndescription: Does ${name}\n---\nSteps ${extra}`); put(d, `src/${dir}/scripts/run.py`, 'print(1)'); put(d, `src/${dir}/ref/a.md`, 'x'); };
  sk('tools/alpha', 'alpha'); sk('tools/beta', 'Beta Skill ğ'); sk('Üst Klasör/gamma', 'gamma'); put(d, 'src/tools/beta/node_modules/x/SKILL.md', '---\nname: nope\n---'); put(d, 'src/tools/beta/.git/config', 'x');
  put(d, 'src/node_modules/x/SKILL.md', '---\nname: nope\n---'); put(d, 'src/lower/skill.md', '---\ndescription: no name\n---'); put(d, 'src/deep/a/b/c/d/e/f/g/h/SKILL.md', '---\nname: too deep\n---'); put(d, 'src/empty/readme.md', 'x'); put(d, 'src/tools/alpha/nested/SKILL.md', '---\nname: inner\n---');
}
test('skills: from a folder: look, install, switch off, remove', async () => {
  const s = old('skills.cjs'), { A, B, tidy } = pair(); skillTree(A); skillTree(B); const hub = { api: 'http://127.0.0.1:1', codeload: 'http://127.0.0.1:1' };
  const steps = d => [['preview', path.join(d, 'src')], ['pluginDirs'], ['install', 0, ['alpha', 'beta-skill', 'yok'], 'global'], ['list'], ['pluginDirs'], ['preview', path.join(d, 'src', 'tools')], ['install', 1, ['alpha'], 'project'], ['install', 0, ['gamma'], 'project'], ['list'], ['setEnabled', 'alpha', 'global', false], ['setEnabled', 'alpha', 'global', false], ['setEnabled', 'yok', 'global', true], ['list'], ['pluginDirs'],
    ['setEnabled', 'alpha', 'global', true], ['install', 0, ['alpha'], 'nope'], ['install', 9, ['alpha'], 'global'], ['discard', 0], ['install', 0, ['alpha'], 'global'], ['preview', path.join(d, 'src', 'empty')], ['preview', path.join(d, 'yok')], ['preview', ''], ['update', 'alpha', 'global'], ['update', 'yok', 'project'],
    ['saveSettings', { claudeAgents: true, ekstra: 'ğ' }], ['settings'], ['roots'], ['ensurePlugin', 'global'], ['ensurePlugin', 'x'], ['remove', 'alpha', 'global'], ['remove', 'yok', 'global'], ['list'], ['remove', 'beta-skill', 'x']];
  const run = (d, steps) => rust('skills.play', path.join(d, 'home'), path.join(d, 'ws'), hub, steps.map(x => [x[0], x[1] ?? null, x[2] ?? null, x[3] ?? null]));
  const playJs = async d => { const sk = s.create({ globalDir: path.join(d, 'home'), projectDir: path.join(d, 'ws') }), ids = [], out = []; for (const [w, p, q, r] of steps(d)) { try { let v; switch (w) { case 'preview': v = await sk.preview(p); ids.push(v.id); v = { ...v, id: 'preview-' + (ids.length - 1) }; break; case 'install': v = await sk.install(ids[p] ?? 'none', q, r); break; case 'discard': sk.discard(ids[p] ?? 'none'); break; case 'update': v = await sk.update(p, q); break; case 'setEnabled': v = sk.setEnabled(p, q, r === true); break; case 'remove': v = sk.remove(p, q); break; case 'list': v = sk.list(); break; case 'roots': v = sk.roots; break; case 'settings': v = sk.settings(); break; case 'saveSettings': v = sk.saveSettings(p); break; case 'pluginDirs': v = sk.pluginDirs(); break; case 'ensurePlugin': v = sk.ensurePlugin(p); break; } out.push({ value: JSON.parse(JSON.stringify(v ?? null)) }); } catch (e) { out.push({ error: e.message }); } } return out; };
  const mask = v => JSON.parse(JSON.stringify(v).replace(/(\\?"installedAt\\?": ?\\?")[^"\\]+/g, '$1T')), fix = (f, d) => Object.fromEntries(Object.entries(f).map(([k, t]) => [k, t.replace(/"installedAt": "[^"]+"/g, '"installedAt": "T"').replaceAll(d.replaceAll('\\', '\\\\'), '@')]));
  const b = (await run(B, steps(B))).value, a = await playJs(A);
  // A failing step is told the way the old core told it, up to the words of the operating system.
  b.forEach((x, i) => { if (x.error && a[i].error) assert.equal(x.error.split(':')[0].slice(0, 20), a[i].error.split(':')[0].slice(0, 20)); if (x.error && a[i].error && x.error !== a[i].error) { x.error = a[i].error = 'os'; } });
  assert.deepEqual(mask(tidy(b)), mask(tidy(a))); assert.deepEqual(fix(files(B), B), fix(files(A), A));
  assert.ok(a.some(x => x.value?.skills?.length === 4), 'four skills are found');
});

function archive(top = 'r-abc123') {
  const d = temp(); const sk = (p, n) => { put(d, `${top}/${p}/SKILL.md`, `---\nname: ${n}\ndescription: ${n} works\n---\nx`); put(d, `${top}/${p}/lib/a.py`, 'a'); put(d, `${top}/${p}/node_modules/y/z.js`, 'z'); };
  sk('skills/pdf', 'pdf'); sk('skills/docx', 'docx'); sk('skills/Bü Yük', 'Büyük Ad'); put(d, `${top}/README.md`, 'r'); put(d, `${top}/evil/exploit.exe`, 'MZ'); put(d, `${top}/node_modules/q/SKILL.md`, '---\nname: no\n---');
  const f = path.join(temp(), 'r.tar.gz'); execFileSync(path.join(process.env.SystemRoot, 'System32', 'tar.exe'), ['-czf', f, '-C', d, top]); return fs.readFileSync(f);
}
test('skills: from GitHub (a small server stands in): the default branch, a folder in it, an update', async () => {
  const s = old('skills.cjs'), tgz = archive(), hits = [];
  const srv = http.createServer((q, r) => { hits.push(q.url); if (q.url === '/api/repos/o/r') { r.setHeader('content-type', 'application/json'); return r.end('{"default_branch":"dev"}'); } if (q.url === '/api/repos/o/nobody') { r.statusCode = 404; return r.end('{}'); } if (q.url === '/api/repos/o/limit') { r.statusCode = 403; return r.end('{}'); }
    if (/^\/code\/o\/r\/tar\.gz\/(dev|v1\.0%2Fx)$/.test(q.url)) return r.end(tgz); if (q.url === '/code/o/empty/tar.gz/main') return r.end(Buffer.alloc(0)); r.statusCode = 404; r.end('no'); });
  await new Promise(ok => srv.listen(0, '127.0.0.1', ok)); const base = `http://127.0.0.1:${srv.address().port}`, realFetch = global.fetch;
  global.fetch = (u, o) => realFetch(String(u).replace('https://api.github.com', base + '/api').replace('https://codeload.github.com', base + '/code'), o);
  try {
    const { A, B, tidy } = pair(), hub = { api: base + '/api', codeload: base + '/code' };
    const steps = [['preview', 'o/r'], ['install', 0, ['pdf', 'docx', 'b-y-k-ad'], 'global'], ['list'], ['preview', 'https://github.com/o/r/tree/v1.0%2Fx/skills/pdf'], ['preview', 'o/r/skills'], ['install', 2, ['docx'], 'project'], ['preview', 'o/nobody'], ['preview', 'o/limit'], ['preview', 'o/empty'], ['preview', 'o/r/yok'], ['preview', 'o/r/evil'], ['update', 'pdf', 'global'], ['setEnabled', 'docx', 'project', false], ['update', 'docx', 'project'], ['list'], ['update', 'b-y-k-ad', 'global'], ['list']];
    const playJs = async d => { const sk = s.create({ globalDir: path.join(d, 'home'), projectDir: path.join(d, 'ws') }), ids = [], out = []; for (const [w, p, q, r] of steps) { try { let v; if (w === 'preview') { v = await sk.preview(p); ids.push(v.id); v = { ...v, id: 'preview-' + (ids.length - 1) }; } else if (w === 'install') v = await sk.install(ids[p], q, r); else if (w === 'update') v = await sk.update(p, q); else if (w === 'setEnabled') v = sk.setEnabled(p, q, r === true); else v = sk.list(); out.push({ value: JSON.parse(JSON.stringify(v ?? null)) }); } catch (e) { out.push({ error: e.message }); } } return out; };
    const a = await playJs(A), b = (await rust('skills.play', path.join(B, 'home'), path.join(B, 'ws'), hub, steps.map(x => [x[0], x[1] ?? null, x[2] ?? null, x[3] ?? null]))).value;
    const mask = v => JSON.parse(JSON.stringify(v).replace(/(\\?"installedAt\\?": ?\\?")[^"\\]+/g, '$1T')), fix = (f, d) => Object.fromEntries(Object.entries(f).map(([k, t]) => [k, t.replace(/"installedAt": "[^"]+"/g, '"installedAt": "T"').replaceAll(d.replaceAll('\\', '\\\\'), '@')]));
    b.forEach((x, i) => { if (x.error && a[i].error) assert.equal(x.error.slice(0, 24), a[i].error.slice(0, 24), 'step ' + i); if (x.error && a[i].error) x.error = a[i].error = 'e'; });
    assert.deepEqual(mask(tidy(b)), mask(tidy(a))); assert.deepEqual(fix(files(B), B), fix(files(A), A)); assert.ok(a[0].value.skills.length === 3, 'three skills'); assert.ok(a[1].value.length === 3);
    assert.ok(!fs.existsSync(path.join(B, 'home/skills/skills/pdf/node_modules')), 'node_modules stay out'); assert.ok(fs.existsSync(path.join(B, 'home/skills/skills/pdf/lib/a.py')));
  } finally { global.fetch = realFetch; srv.close(); }
});

test('skills: those Claude Code and Codex load on their own', async () => {
  const d = temp(), s = old('skills.cjs'), sk = (p, t) => put(d, p + '/SKILL.md', t);
  sk('c/skills/b-user', '---\nname: Bee\ndescription: user one\n---'); sk('c/skills/a-user', '---\ndescription: no name\n---'); sk('c/skills/.hidden', '---\nname: h\n---'); put(d, 'c/skills/plain/readme.md', 'x'); put(d, 'c/skills/file.txt', 'x'); sk('w/.claude/skills/proj', '---\nname: proj\n---'); sk('x/skills/cdx', '---\nname: cdx\n---'); sk('ag/skills/shared', '---\nname: shared\n---'); sk('w/.codex/skills/cp', '---\nname: cp\n---'); sk('w/.agents/skills/ap', '---\nname: ap ğ\n---');
  sk('plug/one/skills/inside', '---\nname: inside\n---'); sk('plug/two/skills/second', '---\nname: second\n---');
  put(d, 'c/plugins/installed_plugins.json', JSON.stringify({ plugins: { 'one@market': [{ installPath: path.join(d, 'plug/one') }], 'two@m': { installPath: path.join(d, 'plug/two') }, 'three@m': [], 'four@m': [{}, null], 'five': null } }));
  for (const t of [1, 2, 3, 4]) for (const o of [{ claudeHome: path.join(d, 'c'), workspace: path.join(d, 'w'), codexHome: path.join(d, 'x'), agentsHome: path.join(d, 'ag') }, { claudeHome: path.join(d, 'c') }, { claudeHome: path.join(d, 'yok'), workspace: path.join(d, 'w') }, { claudeHome: path.join(d, 'c'), workspace: '' }]) {
    await same('skills.claudeSkills', [o], () => s.claudeSkills(o)); if (t === 1) fs.utimesSync(path.join(d, 'c/skills/a-user'), new Date(5e11), new Date(5e11));
  }
  assert.equal((await value('skills.claudeSkills', { claudeHome: path.join(d, 'c') })).length, 4);
});
