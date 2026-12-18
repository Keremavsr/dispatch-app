const { test, assert, fs, path, old, rust, js, same, temp, files, put, pair } = require('./common.cjs'), { execFileSync } = require('node:child_process');
const git = (d, ...a) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'init.defaultBranch=main', ...a], { cwd: d, stdio: 'pipe' });

test('zip: each reads what the other wrote; damaged and unsafe packs are refused', async () => {
  const z = old('zip.cjs'), f = path.join(temp(), 'a.zip'), shown = v => v.map(e => [e.name, e.data.toString('base64')]);
  const raw = [['a.txt', Buffer.from('merhaba '.repeat(500))], ['klasör\\ğ.bin', Buffer.from([0, 1, 2, 255])], ['boş', Buffer.alloc(0)], ['büyük', Buffer.alloc(3 << 20, 7)]], list = raw.map(([n, d]) => [n, d.toString('base64')]);
  assert.equal((await rust('zip.write', f, list)).error, undefined);
  assert.deepEqual(shown(z.read(fs.readFileSync(f))), list.map(([n, d]) => [n.replaceAll('\\', '/'), d]));
  assert.match(String(execFileSync(path.join(process.env.SystemRoot, 'System32/tar.exe'), ['-tf', f])), /a\.txt/);
  const good = z.write(raw.map(([name, data]) => ({ name, data }))); fs.writeFileSync(f, good); await same('zip.read', [f], () => shown(z.read(good)));
  for (const n of ['a', 'a/b', '../a', 'a/../b', '/a', '\\a', 'C:a', 'a//b', 'a:b', 'a\nb', 'a?', '', 'ğ/ş.txt', 'a/', '..', '...']) await same('zip.safeName', [n], () => !!z.safeName(n));
  const refuse = async (b, ...o) => {
    fs.writeFileSync(f, b); const a = await js(() => shown(z.read(b, o.length ? { maxEntries: o[0], maxBytes: o[1] } : {}))), r = await rust('zip.read', f, ...o);
    assert.ok(a.error && r.error, 'both refuse: ' + JSON.stringify([a, r]).slice(0, 200)); if (/^(The|This) /.test(a.error)) assert.equal(r.error, a.error);
  };
  await refuse(Buffer.from('zip değil')); await refuse(Buffer.alloc(0)); await refuse(good, 2, 1 << 30); await refuse(good, 5000, 100); await refuse(z.write([{ name: '../kaçak', data: 'x' }]));
  const broken = Buffer.from(good); broken[60] ^= 255; await refuse(broken); const crc = z.write([{ name: 'a', data: 'xy' }]); crc[31] ^= 1; await refuse(crc);
});

test('market: only clean entries, the same install script', async () => {
  const { create, clean } = old('market.cjs'), ok = { id: 'wolf', repo: 'https://github.com/a/b', command: 'npm run start' }, g = path.join(temp(), ".dispatch o'x"), m = create({ globalDir: () => g });
  const list = [ok, ok, { ...ok, id: 'Büyük' }, { ...ok, id: 'b', command: 'rm -rf /' }, { ...ok, id: 'c', install: 'npm install && x' }, { ...ok, id: 'd', repo: 'https://evil.com/a/b' }, { ...ok, id: 'e', page: 'http://127.0.0.1:3000' }, { ...ok, id: 'f', page: 'http://x' }, { ...ok, id: 'g', ref: 'a b' },
    { ...ok, id: 'h', name: 'N'.repeat(60), description: 'd'.repeat(400), note: '{dir} ve {dir}', icon: './market/wolf.svg', permissions: ['a', 5, 'p'.repeat(200), 1, 2, 3, 4, 5, 6, 7], keepAlive: 1, install: 'npm ci' }, { ...ok, id: 'i', icon: 'http://x/a.svg', command: 'npm run a:b.c-d' }, null, 5, {}];
  for (const l of [list, null, {}, 'x']) await same('market.clean', [l], () => clean(l));
  for (const t of clean(list)) { await same('market.script', [g, t], () => m.script(t)); await same('market.entry', [g, t], () => m.entry(t)); }
  for (const d of [path.join(g, 'tools-src/wolf'), path.join(g, 'TOOLS-SRC/wolf'), path.join(g, 'tools-src'), path.join(g, 'tools-src-2/x'), '', 'C:\\x']) await same('market.managed', [g, d], () => m.managed(d));
  await same('market.bundled', [], () => clean(JSON.parse(fs.readFileSync(path.join(__dirname, '../../../desktop/old-core/market-tools.json'), 'utf8')).tools));
});

test('repositories: addresses, finding, scanning, cloning', async () => {
  const r = old('repos.cjs');
  const urls = ['', 'https://u:p@GitHub.com/Org/App.git/', 'https://github.com/a/b', 'http://x@h/a', 'git@github.com:Org/App.git', 'ssh://git@github.com:22/Org/App/', 'github.com:/a/b.git', 'https://host', 'https://[bad/a', 'https://u:p@', 'D:\\Kod\\a.git\\', 'D:/Kod/A', '\\\\srv\\pay\\x', 'file:///C:/Kod/a%20b.git', 'FILE:///D:/x/', ' git@h:a ', 'a@b@c:d', 'https://h:8443/a/b.GIT', 'h:x/y'];
  for (const u of urls) { await same('repos.stripCreds', [u], () => r.stripCreds(u)); await same('repos.repoKey', [u], () => r.repoKey(u)); }
  await same('repos.sameUrl', [urls[1], urls[4]], () => r.sameUrl(urls[1], urls[4]));
  const list = [{ path: 'a\\b//c', url: urls[1], branch: 'main', dirty: 1 }, { path: '../x' }, { path: 'a/./b' }, { path: 'C:/x' }, { path: 'a', url: '--evil' }, { path: 'a', branch: '-x' }, { path: '' }, { path: 5 }, null, { path: 'a\u0001' }, { path: 'yalnız' }];
  for (const l of [list, null]) await same('repos.clean', [l], () => r.clean(l));
  const D = temp(), make = n => { const d = path.join(D, n); put(d, 'a.txt', 'x'); git(d, 'init', '-q'); git(d, 'add', '-A'); git(d, 'commit', '-qm', 'i'); return d; };
  const one = make('bir'), two = make('grup/iki'), three = make('grup/alt/üç'); for (const n of ['a/b/c/derin', 'node_modules/x', '.gizli']) make(n); fs.mkdirSync(path.join(D, 'boş'));
  git(two, 'remote', 'add', 'origin', one); put(two, 'kirli', 'x'); git(three, 'remote', 'add', 'origin', 'https://u:p@h.com/a/b.git');
  await same('repos.find', [D], () => r.find(D)); await same('repos.scan', [D], () => r.scan(D)); await same('repos.existing', [D], async () => [...await r.existing(D)]);
  for (const w of [[one, two, path.join(D, 'x')], ['C:\\a'], [], ['C:\\k\\a', 'D:\\m\\a']]) await same('repos.commonRoot', [w], () => r.commonRoot(w));
  const { A, B, tidy } = pair(); for (const d of [A, B]) { fs.mkdirSync(path.join(d, 'hazır')); put(d, 'dolu/x', 'x'); }
  for (const x of [{ path: 'p/kopya', url: one, branch: 'main' }, { path: 'p/kopya', url: one }, { path: 'hazır', url: one, branch: '' }, { path: 'dolu', url: one }, { path: 'yok', url: path.join(D, 'olmayan') }, { path: 'dalsız', url: one, branch: 'yok' }])
    assert.deepEqual(tidy(await rust('repos.clone', x, B)), tidy(await js(() => r.clone(x, A))), JSON.stringify(x));
  assert.deepEqual(fs.readdirSync(B).sort(), fs.readdirSync(A).sort());
});

test('which folders are left out', async () => {
  const s = old('skip-dirs.cjs'), D = temp();
  for (const x of [null, {}, { skip: ['  apps\\web\\build/ ', 'apps/web/build', 'Apps/Web/Build', '', 5, 'a'.repeat(250), ...Array.from({ length: 250 }, (_, i) => 'd' + i)], keep: ['/dist/', 'dist'] }]) await same('skip.normalize', [x], () => s.normalizeIndexing(x));
  for (const f of ['package.json', 'node_modules/p/dist/x', 'dist/x', 'Build/x', 'lib/x', 'out/x', 'tmp/x', 'venv/pyvenv.cfg', 'a/venv/x', 'rs/Cargo.toml', 'rs/target/x', 'rs/src/target/x', 'cs/Uygulama.CSPROJ', 'cs/bin/x', 'cs/obj/x', 'ex/mix.exs', 'ex/deps/x', 'deps/x', 'go/go.mod', 'go/vendor/x', 'vendor/x', '.git/x', '.dispatch/x', '.next/x', 'Pods/x', 'özel/çıktı/x', 'özel/output/x', 'özel/lib/x', 'a/b/c/node_modules/x', 'apps/web/generated/x', 'release/tut.txt']) put(D, f);
  put(D, '.gitignore', '# yorum\ntmp/\n/lib\n!lib/kal\n*.log\nÇIKTI\n'); put(D, 'özel/.gitignore', 'output/\n!lib\n');
  const ask = ['', 'package.json', 'node_modules', 'Node_Modules/p', 'dist', 'dist/x', 'Build', 'lib', 'lib/kal', 'out', 'tmp', 'tmp/x', 'venv', 'a/venv', 'a/venv/x', 'rs/target', 'rs/src/target', 'cs/bin', 'cs/obj/x', 'ex/deps', 'deps', 'go/vendor', 'vendor', '.git', '.git/config', '.dispatch', 'Pods', 'özel/çıktı', 'özel/output', 'özel/lib', 'a.log', 'x/y.LOG', 'apps/web/generated/x', 'release', 'yok/dist'];
  for (const o of [{}, { skip: ['generated', 'apps/web'], keep: ['dist', 'node_modules', '.git', 'rs/target'] }, { skip: ['dist'], keep: ['DIST'] }]) {
    await same('skip.explain', [D, o], () => s.explain(D, o));
    await same('skip.ask', [D, o, ask], () => { const k = s.createSkipper(D, o); return ask.map(p => [k.dirReason(p), k.skipPath(p), k.isKept(p), k.pathKept(p), !!p && k.gitignored(p)]); });
  }
});

test('@imports and the vault block: every byte around them stays', async () => {
  const c = old('claude-imports.cjs'), v = old('vault-instructions.cjs'), h = 'C:\\Users\\a b', f = 'D:\\proje\\CLAUDE.md';
  const texts = ['', '@~/x.md', 'a @b.md, @c.txt (@d/e.md).\r\n@C:\\eski\\x.md;\n', '```\n@x.md\n```\n@y.MD', '  ~~~\n@x.md', '@a\\ b/eski\\ c.md son', 'posta@x.md @../eski/k.md `@z.md`', '🎬 ğ @eski.md\n\n@/kök/a', '@~/klasör/ @\\\\srv\\p\\eski.md', '@', 'x\u00a0@q.md\ufeff@r.md'];
  for (const t of texts) { await same('imports.list', [t, f, h], () => c.imports(t, f, h)); await same('imports.rewrite', [t, f, h], () => c.rewrite(t, f, h, p => p.toLowerCase().includes('eski') ? `D:\\yeni yer\\${p.length}` : null)); }
  await same('vaultBlock.block', ['D:\\Vault $1 x', 'p', 'Ana'], () => v.block({ root: 'D:\\Vault $1 x', project: 'p', companionDir: 'Ana' }));
  const b = v.block({ root: 'D:\\V $& x', project: 'p' }), A = temp(), B = temp(), a = path.join(A, 'CLAUDE.md'), r = path.join(B, 'CLAUDE.md');
  for (const t of [null, '', ' \n', 'bir', 'bir\n', 'bir\r\n\r\n\r\n', 'bir\r\r\n', `bir\n\n${v.START}\neski\n${v.END}\nson`, `bir\r\n\r\n${v.START}eski${v.END}\r\n`, `${v.START}${v.END}`, `x ${v.START}a${v.END} y ${v.START}b${v.END}`, `bir\n${v.START}a${v.END}`, `${v.START} yarım`, '\ufeffbir\n']) {
    await same('vaultBlock.with', [t, b], () => v.withBlock(t, b));
    for (const x of [a, r]) t === null ? fs.rmSync(x, { force: true }) : fs.writeFileSync(x, t);
    // The same file again and again: refreshed once, taken out once, then left alone.
    for (const go of ['remove', 'write', 'write', 'remove', 'remove']) {
      assert.deepEqual(await rust('vaultBlock.' + go, r, ...(go === 'write' ? [b] : [])), await js(() => go === 'write' ? v.writeBlock(a, b) : v.removeBlock(a)), go + JSON.stringify(t));
      assert.deepEqual(files(B), files(A), go + JSON.stringify(t));
    }
  }
});

test('pictures, videos, ranges and diagrams of the chat', async () => {
  const c = old('chat-image.cjs'), D = temp(), O = temp(), T = temp();
  for (const f of ['a.png', 'B.JPG', 'v.mp4', 's.mp3', 'x.txt', 'd.svg', 'e.html', 'k.mkv', 'boş ad.webp']) put(D, f, 'içerik');
  put(O, 'dış.png', 'x'); fs.mkdirSync(path.join(D, 'klasör.png')); fs.writeFileSync(path.join(D, 'iri.png'), Buffer.alloc((15 << 20) + 1)); fs.symlinkSync(O, path.join(D, 'bağ'), 'junction');
  const asked = ['a.png', 'b.jpg', 'v.mp4', 's.mp3', 'x.txt', 'd.svg', 'e.html', 'k.mkv', 'boş ad.webp', 'yok.png', 'klasör.png', 'iri.png', 'bağ/dış.png', '../x.png', 'alt/../a.png'].map(f => path.join(D, f));
  for (const f of [...asked, '', ' ', 'a.png', ' ' + path.join(D, 'a.png') + ' ', 'x'.repeat(2001)]) {
    for (const roots of [[D], [O, D], [], [T], [D + '\\'], ['', null, D]]) await same('media.info', [f, roots], () => c.mediaInfo(f, roots));
    await same('media.workspace', [f, D], () => c.workspaceMedia(f, D)); await same('media.diagram', [f, [D]], () => c.diagramData(f, [D])); await same('media.data', [f, [D]], () => c.imageData(f, [D]));
  }
  for (const h of ['bytes=0-', 'bytes=0-99', 'bytes=5-2', 'bytes=-5', 'bytes=-0', 'bytes=-999', 'bytes=-', 'bytes=10-', 'bytes=9-9', 'BYTES=1-3', ' bytes=1-3 ', 'bytes=1-3,5-6', 'bytes=a-b', 'items=0-1', '', 'bytes=99999999999999999999-', 'bytes=0-99999999999999999999']) for (const n of [10, 0, 1]) await same('media.range', [h, n], () => c.parseRange(h, n));
});

test('Python problems from Ruff', async () => {
  const { parseRuff } = old('lint.cjs'), l = { row: 3, column: 5 };
  const full = JSON.stringify([{ code: 'F401', message: 'm', location: l, end_location: { row: 3, column: 9 } }, { code: null, message: 'söz dizimi', location: l }, { code: 'invalid-syntax', message: 'x' }, { code: 'E902', message: 'x', location: l }, { code: 'F821', message: 'x', location: l }, { code: 'F841', message: 'x', location: l }, { code: 'F632', message: 'x' }]);
  for (const t of ['', '{}', 'x', '[]', full]) await same('lint.parse', [t], () => parseRuff(t));
});
