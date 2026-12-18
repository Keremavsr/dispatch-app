const { test, assert, fs, path, old, rust, js, same, temp, files, put, pair } = require('./common.cjs');

test('paths and the order of names', async () => {
  for (const [a, b] of [['C:\\a\\b', '..\\c'], ['C:\\a', '..\\..\\..\\x'], ['C:\\a', 'D:\\b\\.\\c\\'], ['C:\\a', '/x/y'], ['C:/a/b/', './c//d'], ['\\\\srv\\pay\\a', '..\\..\\b'], ['C:\\a', '\\\\srv\\pay\\b'], ['C:\\a', ''], ['C:\\', 'a'], ['C:\\a b', 'ğ ş\\..\\ı'], ['C:\\a', '.gizli'], ['C:\\a', 'x.TAR.gz']])
    await same('js.paths', [a, b], () => [path.join(a, b), path.resolve(a, b), path.isAbsolute(b), path.extname(b).toLowerCase()]);
  const n = ['b', 'a', 'B', 'A', 'ç', 'c', 'Ç', 'd', 'ı', 'i', 'I', 'İ', 'j', 'ö', 'o', 'ş', 's', 'z', '10', '2', '_x', '.x', '-x', 'a b', 'ab', 'a-b', 'a10', 'a2', 'é', 'e', '日', 'ß'];
  await same('js.sort', [n], () => [[...n].sort((a, b) => a.localeCompare(b)), [...n].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: 'base', numeric: true }))]);
});

test('templates: every form of the file', async () => {
  const t = old('templates.cjs');
  for (const x of ['', 'düz metin', '\uFEFF---\nname: a\n---\n\nmerhaba', '---\r\nname: "a: b"\r\ndescription: \'x\'\r\nrole: boss\r\n\r\nkötü satır\r\n---\r\n\r\ngövde\r\n', '---\nname: a\n---', '---\nname:\n---\nx', '---\nname: "\nx-y_z:  1 \n---\n\n\niki', '--- \nname: a\n---\nx', '---\na: 1\na: 2\n---\n---\nb: 3\n---\n'])
    await same('templates.parse', [x], () => t.parse(x));
  const all = [{ name: 'a' }, { name: 'Ad: iki', description: '# başlık', provider: 'codex', model: 'x', effort: 'high', permission: 'ask', extra: { name: 'yok', role: 'boss', tools: 'a, b', n: 5, b: true }, body: '\n\n gövde \n\n' }, { name: ' boşluk', description: '"tırnak" ve \\ ters', body: null }, { name: '-x', description: 'a #b' }, { name: 5 }];
  for (const x of all) await same('templates.serialize', [x], () => t.serialize(x));
  const { A, B, both } = pair(), save = x => both('templates.save', d => [d, x(d)], d => t.save(d, x(d)));
  for (const x of all) await save(() => x);
  await save(() => ({ name: ' ' })); await save(() => ({})); await save(() => ({ name: 'Çok Özel/Ad!!', body: 'x' }));
  await save(d => ({ name: 'yeni ad', file: path.join(d, '.dispatch/agents/a.md'), body: 'taşındı' }));
  await save(() => ({ name: 'c', scope: 'claude' })); await save(d => ({ name: 'c2', scope: 'claude', file: path.join(d, '.claude/agents/c.md') }));
  for (const d of [A, B]) { put(d, '.dispatch/agents/elle.md', '---\nmodel: m\n---\nelle yazılmış'); put(d, '.dispatch/agents/not.txt', 'x'); }
  await both('templates.list', d => [d], d => t.list(d));
  await both('templates.remove', d => [path.join(d, '.dispatch/agents/elle.md')], d => t.remove(path.join(d, '.dispatch/agents/elle.md')));
  await both('templates.remove', () => ['C:\\x\\builtin-agents\\boss.md'], () => t.remove('C:\\x\\builtin-agents\\boss.md'));
});

test('a template or a team whose name only changes its capitals keeps its file', async () => {
  const tpl = [{ name: 'b', provider: 'claude', extra: { role: 'boss' } }];
  for (const side of ['rust', 'js']) {
    const d = temp();
    const x = { name: 'foo', file: put(d, '.dispatch/agents/Foo.md', '---\nname: Foo\n---\nx'), body: 'kaldı' };
    if (side === 'rust') assert.equal((await rust('templates.save', d, x)).error, undefined); else old('templates.cjs').save(d, x);
    assert.ok(fs.existsSync(path.join(d, '.dispatch/agents/foo.md')), side + ': the template is gone');
    const y = { name: 'ekip', scope: 'project', file: put(d, '.dispatch/teams/Ekip.json', '{}'), boss: { template: 'b' }, members: [] };
    if (side === 'rust') assert.equal((await rust('teams.save', d, y, tpl)).error, undefined); else old('teams.cjs').save(d, y, tpl);
    assert.ok(fs.existsSync(path.join(d, '.dispatch/teams/ekip.json')), side + ': the team is gone');
  }
});

test('teams: saving, reading, starting', async () => {
  const t = old('teams.cjs'), { A, B, both } = pair(), boss = { template: 'lead' }, P = { scope: 'project' };
  const tpl = [{ name: 'lead', description: 'Boss', provider: 'claude', model: 'm', extra: { role: 'boss', x: 1 }, body: 'Yönet' }, { name: 'coder', provider: 'codex', model: 'gpt', extra: {}, body: 'Yaz' }, { name: 'çıplak', provider: 'qoder' }];
  const bad = members => ({ name: 'a', boss, members });
  for (const x of [{}, { name: 'a' }, { name: 'a', boss: {} }, bad([{ name: 'boss', template: 'coder' }]), bad([{ template: 'coder' }]), bad([{ name: '1a', template: 'coder' }]), bad([{ name: 'x', template: 'coder' }, { name: 'X ', template: 'coder' }]), bad([{ name: 'x', template: 'yok' }]), bad([{ name: 'x', template: 'lead' }]),
    { ...P, name: 'Alfa Ekip', description: 'ana', boss: { ...boss, notes: 'Kısa yaz', provider: 'codex' }, members: [{ name: 'Dev-1', template: 'coder' }, { name: 'iki', template: 'çıplak' }, { name: 'eski', template: 'silinmiş', snapshot: { name: 'silinmiş', provider: 'claude', description: 'd' } }] },
    { ...P, name: 'b', boss: { template: 'silinmiş', model: 'k', snapshot: { name: 's', provider: 'claude', model: 'z', body: 'g' } }, members: [] },
    { ...P, name: 'c', boss: { template: 'silinmiş' } }]) await both('teams.save', d => [d, x, tpl], d => t.save(d, x, tpl));
  for (const d of [A, B]) { put(d, '.dispatch/teams/bozuk.json', '{'); put(d, '.dispatch/teams/not.txt', ''); }
  const a = await both('teams.list', d => [d], d => t.list(d));
  for (const x of a.value) for (const l of [tpl, []]) await same('teams.resolve', [x, l], () => t.resolve(x, l));
  const q = { name: 'q', boss: { template: 'lead', provider: 'codex', model: 'gpt' }, members: [] }; await same('teams.resolve', [q, tpl], () => t.resolve(q, tpl));
  for (const f of ['x.json', '.dispatch/teams/../x.json', '.dispatch/teams/b.json']) await both('teams.remove', d => [d, path.join(d, f)], d => t.remove(d, path.join(d, f)));
});

test('task board: a whole story, card by card', async () => {
  const t = old('tasks.cjs');
  for (const x of ['', '\n\n# Başlık\nx', '- * > madde', 'x'.repeat(91), 'x'.repeat(90), 'a b '.repeat(40), '\r\n  iki \r\nüç', '###']) await same('tasks.titleOf', [x], () => t.titleOf(x));
  const leads = { coder: 'boss', tester: 'coder' }, m = (from, to, text, e = {}) => ['message', { id: `${from}${to}${text}`, from, to, text, kind: 'send', ...e }];
  const C = 'coder', T = 'tester', ask = r => ['attention', C, 0, r]; let now = Date.UTC(2027, 0, 5);
  const story = [m('boss', C, '## Giriş sayfası\nayrıntı'), m('you', C, 'x'), m('dispatch', C, 'x'), m(C, T, 'dene'), m('boss', C, 'soru', { kind: 'ask' }), m('boss', C, 'cevap', { reply_to: 'q' }),
    ask('Approve command'), ask('Approve command'), ask('Trust folder'), ['due'], ['wait'], ['due'], ['due'], ask('Question'), ['wait'], ['due'], ask(''), ['stalled', C], ['stalled', C], ['progress', C], ['progress', C],
    m(C, 'boss', 'hangi dal?', { kind: 'ask-wait' }), m('boss', C, 'ikinci iş', { id: undefined, time: '2027-01-05T10:00:00.000Z' }), m(C, 'boss', 'bitti', { kind: 'reply' }), m(C, 'boss', 'yine'), ['stopped', T], ['stopped', T], m('boss', C, 'üç', { id: undefined }), ask('Exited'),
    m(C, T, 'dört'), ['reconcile', T], ['reconcile', T], ['list'], ...Array.from({ length: 206 }, (_, i) => m('boss', C, 'iş ' + i)), ['list']];
  const steps = story.map(x => { now += x[0] === 'wait' ? 200000 : 1000; const y = [...x]; y[2] = now; return y; }).filter(x => x[0] !== 'wait');
  const A = temp(), B = temp(); let at = 0;
  const b = t.createTaskBoard({ file: () => path.join(A, 'op/tasks.json'), leadOf: k => leads[k] || null, now: () => at, mirror: () => path.join(A, 'tasks.json') }); b.list();
  const a = steps.map(([k, x, time, r]) => { at = time; return k === 'message' ? b.message(x) : k === 'attention' ? b.attention(x, r) : k === 'due' ? b.dueNotices() : k === 'reconcile' ? b.reconcile(q => q === x) : k === 'list' ? JSON.parse(JSON.stringify(b.list())) : b[k](x); });
  const r = await rust('tasks.play', path.join(B, 'op/tasks.json'), path.join(B, 'tasks.json'), leads, steps);
  assert.equal(r.value.length, a.length);
  a.forEach((x, i) => assert.deepEqual(r.value[i], x, `step ${i}: ${JSON.stringify(steps[i]).slice(0, 120)}`));
  assert.deepEqual(files(B), files(A));
});
