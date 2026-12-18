const { test, assert, fs, os, path, old, rust, js, same, temp, files, put, pair, HOME } = require('./common.cjs');
const value = async (fn, ...a) => { const r = await rust(fn, ...a); assert.equal(r.error, undefined, `${fn}: ${r.error}`); return r.value; };

// ---- screen ----
const L = s => s.split('\n'), R = '─'.repeat(60);
const box = (text, footer, above = '') => L(`${above}\n${R}\n> ${text}\n${R}\n${footer}          auto · Gemini 4 Hydrogen · low`);
const strip = (text, footer, above = '') => [...box(text, '', above).slice(0, -1), '  ● [14:29:05] node server.js running', '  ● [14:30:11] npm run dev running', R, footer + '   auto · Gemini 4 Hydrogen · low · 2 task(s) · /tasks'];
const SCREENS = {
  file: L(`● Explored 2 files\n○ Running (Get-ChildItem)\n\nFile access\n${R}\n\nRead: D:/Work/dispatch-social/DISPATCH.md\nReason: outside workspace\n\nAllow access to this file?\n> 1. Yes, allow access\n  2. Yes, and always allow non-workspace access\n  3. No, deny access\n\n  ↑/↓ Navigate\nesc to cancel`),
  tool: L(`Allow calling this tool?\n> 1. Yes, allow tool call\n  2. Yes, and always allow tool 'dispatch-mcp_dispatch_memory/memory_open' in\nthis conversation\n  3. Yes, and always allow tool 'dispatch-mcp_dispatch_memory/memory_open'\n(Persist to settings.json)\n  4. No, deny tool call\n  5. No, and always deny tool 'x' in\nthis conversation\n  6. No, and always deny tool 'x'\n(Persist to settings.json)\n\n  ↑/↓ Navigate\nesc to cancel`),
  trust: L(`Accessing workspace:\n\nD:\\x\\proj\n\nDo you trust the contents of this project?\n\nAntigravity CLI requires permission to read, edit, and execute files here.\n\n> Yes, I trust this folder\n  No, exit\n\n  ↑/↓ Navigate · enter Confirm\n                         auto · Gemini 4 Hydrogen · low`),
  claude: L(`${R}\n Bash command\n\n   npm test\n   Run tests\n\n Do you want to proceed?\n   1. Yes\n ❯ 2. Yes, and don't ask again for npm test\n   3. No\n\n Esc to cancel · Tab to amend`),
  thin: L(`● Bash(rm)\n${R}\n Bash command\n Run shell command\n${'╌'.repeat(60)}\n │ rm -f /d/x.txt; cd y\n${'╌'.repeat(60)}\n Dangerous rm operation on critical path: /d/x.txt\n\n\n Do you want to proceed?\n > 1. Yes\n   2. No\n\n Esc to cancel · Tab to amend`),
  boxed: L(`╭──────────────────────────╮\n│ Allow execution of: 'npm'? │\n│                          │\n│ ● 1. Yes, allow once     │\n│   2. No (esc)            │\n╰──────────────────────────╯`),
  prose: box('', '? for shortcuts', 'Do you want to proceed?\n> 1. Yes\n  2. No'), list: L('Which one?\n1. Yes\n2. No'), ready: L('Ready for orders.\n> '),
  idle: box('', '? for shortcuts'), busy: box('', 'esc to cancel', '⣷  Generating...'), typing: box('hello there', ''), loading: L('Signing in...\n⣷ '),
  stripBusy: strip('', 'esc to cancel', '⢿  Running command... 5s'), stripIdle: strip('', '? for shortcuts'), stripTyping: strip('half a message', ''),
  codex: L(`  needle="$('#crop').src=..."\n  if needle not in s: raise SystemExit('needle missing')\n  [… 41 lines] ⌃a view all\n› 1. Yes, proceed (y)\n  2. No, and tell Codex what to do differently (esc)`),
  codexList: L(`some text\n› 1. first thing\n  2. second thing`),
  account: L(`● Done.\n\n${'▔'.repeat(60)}\n  This session belongs to another account\n\n  Started as    another account\n  Logged in as  a@b.co\n\n  > Exit Claude Code\n    Change login\n    Copy to a@b.co and continue\n\n  enter to confirm · esc to exit`),
  copy: L(`● one\n\n${'▔'.repeat(60)}\n  Copy this session to a@b.co?\n\n  Continuing this conversation in a new account shares its history, including the files that\n  Claude read, with that account.\n\n    Continue\n  ❯ Go Back\n\n  enter to confirm · esc to cancel`),
  limit: ['What do you want to do?', '', '❯ 1. Stop and wait for limit to reset', '  2. Upgrade your plan', '', 'Enter to confirm · Esc to cancel'], notLimit: ['Do it?', '', '❯ 1. Yes', '  2. No', '', 'Enter to confirm'],
  turkish: L(`Bu klasöre güveniyor musunuz?\n\n> Evet, bu klasöre güveniyorum\n  Hayır, çık\n\n  ↑/↓ Navigate · enter Confirm`), crlf: ['Allow it?\r', '> 1. Yes\r', '  2. No\r', '\r', 'esc to cancel\r'], tabs: ['\tAllow?', '\t> 1. Yes', '\t  2. No', 'Esc to cancel'],
  wrapped: L('Run this?\n> 1. Yes, and also this very long label that wraps\nover to the next line\n  2. No\nenter to confirm'), twelve: L(`Pick?\n  9. nine\n> 10. ten\n  11. eleven\nenter to select`), gap: L('Allow?\n> 1. Yes\n\n\n  2. No\nesc to cancel'), starts2: L('Allow?\n> 2. Yes\n  3. No\nesc to cancel'), many: [...Array(40).fill('line'), 'Go on?', '> 1. Yes', '  2. No', 'enter to confirm'],
  quit: L('Leave?\n> Exit now\n  Stay here\nesc to cancel'), dont: L("Run?\n> 1. Yes\n  2. Don't allow\nesc to cancel"), empty: [], one: ['> 1. a'], blank: ['', '', ''],
};
test('screen: every menu and screen state reads the same', async () => {
  const s = old('screen.cjs');
  for (const [name, lines] of Object.entries(SCREENS)) {
    await same('screen.parseMenu', [lines], () => s.parseMenu(lines));
    await same('screen.menuKind', [lines], () => s.menuKind(s.parseMenu(lines)));
    await same('screen.isLimitMenu', [lines], () => s.isLimitMenu(s.parseMenu(lines)));
    await same('screen.isAccountMenu', [lines], () => s.isAccountMenu(s.parseMenu(lines)));
    await same('screen.agyState', [lines], () => s.agyState(lines));
    for (const to of [0, 1, 2, 5]) if (s.parseMenu(lines)) await same('screen.menuKeys', [lines, to], () => s.menuKeys(s.parseMenu(lines), to));
    for (const p of ['antigravity', 'claude', 'codex']) await same('screen.shownMode', [p, lines], () => s.shownMode(p, lines));
  }
  // Cut at every point, as a half-drawn screen would be: head and tail slices of each one.
  for (const lines of Object.values(SCREENS)) for (let i = 1; i < lines.length; i++) for (const part of [lines.slice(0, i), lines.slice(i)]) { await same('screen.parseMenu', [part], () => s.parseMenu(part)); await same('screen.agyState', [part], () => s.agyState(part)); }
  const modes = [['x', 'accept edits on (shift+tab to cycle)'], ['auto · Gemini', ''], ['plan  ·  x'], ['bypass permissions on'], ['PLAN MODE ON'], ['auto mode on'], ['accept-edits · x'], ['', '', ''], []];
  for (const lines of modes) for (const p of ['antigravity', 'claude', 'copilot']) await same('screen.shownMode', [p, lines], () => s.shownMode(p, lines));
});
test('screen: the headless terminal puts partial redraws together', async () => {
  const s = old('screen.cjs'), writes = ['\x1b[2;1HAllow\x1b[2;7Haccess?\x1b[4;1H  2. No\x1b[3;1H> 1. Yes', 'second\nline\x1b[1;1H\x1b[K', 'ğüşiçö 日本語 ✓\x1b[3;3H\x1b[2J', 'a\nb\nc\nd\nd\nd\nd\nd\nd'];
  for (const [cols, rows, eol] of [[40, 6, false], [30, 5, true], [100, 30, false]]) {
    const t = s.create(cols, rows, eol), out = [];
    for (const w of writes) { await new Promise(r => t.write(w, r)); out.push({ lines: t.lines(), size: [t.size().cols, t.size().rows] }); }
    const seen = () => out.push({ lines: t.lines(), size: [t.size().cols, t.size().rows] }); t.resize(50, 8); seen(); await new Promise(r => t.write('x', r)); seen(); t.resize(1, 1); out.push({ lines: t.lines(), size: [t.size().cols, t.size().rows] }); t.dispose();
    assert.deepEqual(await value('screen.play', cols, rows, eol, [...writes, [50, 8], 'x', [1, 1]]), out);
  }
});

// ---- mcp presets ----
test('mcp: which tool lists and apps each CLI is given', async () => {
  const m = old('mcp.cjs'), EXE = 'EXE', execPath = process.execPath;
  const progs = { rustxng: { file: '/bin/rustxng', args: [] }, ddgs: { file: 'C:\\tools\\ddgs.exe', args: ['--x'] }, npx: { file: '/bin/npx', args: [] }, bellyflop: { file: 'BF', args: [] }, 'uvx': { file: 'C:\\Program Files\\uv\\uvx.exe', args: ['--quiet'] } };
  const resolve = c => { if (/bellyflop(\.exe)?$/.test(c)) return progs.bellyflop; if (!progs[c]) throw new Error('missing'); return progs[c]; };
  const connectors = [{ id: 'notion', name: 'Notion', desc: 'Pages ğ.', url: 'http://127.0.0.1:5/x/notion' }, { id: 'playwright', name: 'Playwright', command: 'npx', args: ['-y', '@playwright/mcp@latest'] }, { id: 'sıra', name: 'Sıra Ç', command: 'uvx', args: ['a b'], env: { K: 'ğ' } }, { id: 'gone', name: 'Gone', command: 'nope', args: [] }, { id: 'noargs', name: 'No', command: 'npx' }, { id: 'a-b_c', name: 'ABC', url: 'http://x/' }];
  const catalog = [{ name: 'Notion', desc: 'x'.repeat(100) }, { name: 'Çiçek', desc: undefined }, { name: 'Z', desc: 'ğ'.repeat(91) }];
  const id = n => ({ comfy: 'comfyui', voice: 'voicestudio' }[n] || n);
  const tidy = v => { // the old core ran its own lists with Node; the new one serves them itself
    if (typeof v === 'string') { const t = v.trim(); if (/^[{\[]/.test(t)) try { return JSON.stringify(tidy(JSON.parse(v))); } catch {} return v.replace(/ELECTRON_RUN_AS_NODE="1",?/g, '').replace(/,env=\{\}/g, '').replace(/command=("(?:[^"\\]|\\.)*"),args=\["(?:[^"\\]|\\.)*?mcp-([a-z]+)\.cjs"\]/g, (all, c, n) => JSON.parse(c) === execPath ? `command="EXE",args=["--mcp","${id(n)}"]` : all).replace(/env=\{\}/g, ''); }
    if (Array.isArray(v)) return v.map(tidy);
    if (v && typeof v === 'object') { const o = {}; for (const [k, x] of Object.entries(v)) o[k] = tidy(x); if (o.command === execPath) { o.command = EXE; if (Array.isArray(o.args) && /\.cjs$/.test(o.args[0] || '')) o.args = ['--mcp', id(/mcp-([a-z]+)\.cjs$/.exec(o.args[0])[1])]; if (o.env) { delete o.env.ELECTRON_RUN_AS_NODE; if (!Object.keys(o.env).length) delete o.env; } } if (Array.isArray(o.command) && o.command[0] === execPath) { o.command = [EXE, '--mcp', id(/mcp-([a-z]+)\.cjs$/.exec(o.command[1])[1])]; if (o.environment) { delete o.environment.ELECTRON_RUN_AS_NODE; if (!Object.keys(o.environment).length) delete o.environment; } } return o; }
    return v;
  };
  const cases = [], providers = ['claude', 'codex', 'opencode', 'local', 'antigravity', 'gemini', 'copilot', 'qoder'];
  const templates = [{ extra: {} }, { extra: { dispatch_mcp: 'rustxng' } }, { extra: { dispatch_mcp: 'ddgs, unreal ,ddgs' } }, { extra: { dispatch_mcp: 'bellyflop,comfyui,voicestudio,blender' } }, { extra: { dispatch_mcp: 'unexpected' } }, { extra: { dispatch_mcp: 'memory' } }, { extra: { dispatch_mcp: 'servers' } }, { extra: { dispatch_mcp: ',,' } }, { extra: { dispatch_mcp: 'ddgs', dispatch_apps: 'Notion, sıra' } }, { extra: { dispatch_apps: 'none' } }, { extra: { dispatch_apps: 'all' } }, { extra: { dispatch_apps: '  notion  ' } }, { extra: { dispatch_apps: ',,' } }, {}, { extra: { dispatch_mcp: 'ddgs', dispatch_apps: 'a-b_c' } }];
  for (const p of providers) for (const t of templates) for (const options of [{}, { memory: true }, { servers: true, memory: true }, { connectors, catalog }, { connectors, catalog, memory: true, servers: true }, { connectors: [] }]) cases.push([p, t, options]);
  let n = 0, errors = 0;
  for (const [p, t, options] of cases) {
    const dir = temp(), agent = n++ % 3 ? 'Agent ç/1' : undefined;
    const jsOpts = { ...options, appsDir: dir, agent, builtinEnv: id => ({ memory: { M: '1' }, servers: { S: 'ş' } }[id] || {}) }; let want, wantErr;
    try { want = m.configure(p, t, resolve, null, jsOpts); } catch (e) { wantErr = e.message; } const filesJs = files(dir); fs.rmSync(dir, { recursive: true, force: true });
    const r = await rust('mcp.configure', p, t, progs, null, { ...options, appsDir: dir, agent, exe: EXE, bellyflop: 'bellyflop', env: { memory: { M: '1' }, servers: { S: 'ş' } } });
    if (wantErr) { errors++; if (/^Unknown Dispatch MCP: (constructor|toString)/.test(wantErr)) continue; assert.equal(r.error, wantErr, JSON.stringify([p, t, options])); continue; }
    assert.equal(r.error, undefined, JSON.stringify([p, t, options]) + r.error);
    const norm = x => JSON.parse(JSON.stringify(tidy(x)).replaceAll(JSON.stringify(dir).slice(1, -1), '@'));
    assert.deepEqual(norm(r.value), norm(want), JSON.stringify([p, t, options]));
    assert.deepEqual(files(dir), filesJs, 'the app list file'); fs.rmSync(dir, { recursive: true, force: true });
  }
  assert.ok(errors > 20);
  for (const [lc, p] of [['{"provider":{"existing":{}}}', 'local'], ['{"provider":{"existing":{}}}', 'codex'], ['{}', 'opencode'], ['[]', 'opencode'], ['{bad', 'opencode'], ['null', 'claude'], ['5', 'opencode'], ['', 'opencode']]) {
    const t = { extra: { dispatch_mcp: 'ddgs' } }; let want, wantErr; try { want = m.configure(p, t, resolve, lc); } catch (e) { wantErr = e; }
    const r = await rust('mcp.configure', p, t, progs, lc, {}); if (wantErr) assert.ok(r.error, 'both fail for ' + lc); else assert.deepEqual(JSON.parse(JSON.stringify(r.value)), JSON.parse(JSON.stringify(want)), lc);
  }
  const bad = await rust('mcp.selected', { extra: { dispatch_mcp: 'constructor' } }); assert.match(bad.error, /^Unknown Dispatch MCP: constructor/); // the old core let this one through and then failed on it
});

// ---- whisper ----
const { execFileSync } = require('node:child_process');
const spawnRust = (env, fn, args) => new Promise((ok, no) => { const p = require('node:child_process').spawn(require('./common.cjs').exe, ['--core'], { env: { ...process.env, ...env } }); let t = ''; p.stdout.setEncoding('utf8').on('data', x => { t += x; }); p.on('error', no); p.on('close', () => { try { ok(JSON.parse(t)); } catch { no(new Error('no answer: ' + t)); } }); p.stdin.end(JSON.stringify({ fn, args }) + '\n'); });
test('whisper: the words it invents are dropped, and the install script is the same', async () => {
  const w = old('whisper.cjs');
  const texts = ['Altyaz\u0131 M.K.', 'ALTYAZI M.K.', 'Kerem e selam yaz. Altyaz\u0131 M.K.', '\u0130zledi\u011finiz i\u00e7in te\u015fekk\u00fcrler.', 'Bunu kaydet. \u0130zledi\u011finiz i\u00e7in te\u015fekk\u00fcr ederim!', '[M\u00fczik]', 'Not defterini a\u00e7', 'izlediğiniz için teşekkürler', 'Lütfen abone olun. Sonra devam', 'abone olmayı unutmayın!', 'Bir sonraki videoda görüşmek üzere, hoşça kalın. Peki.', 'Thanks for watching! Bye.', 'THANK YOU FOR WATCHING', 'Subtitles by the Amara community', 'subtitle by x', '(gülüyor) evet', '\u266a\u266a la la \u266a', '', '   ', '...', ' . , ! ? - ', '-', 'a', 'Gül  \t\n Şarkı \u00a0 İş', 'tab\u2003and\u3000wide', 'x\u0085y', '\ufeffgüzel\ufeff', 'İzlediğiniz için teşekkürler', 'iZLEDİĞİNİZ İÇİN TEŞEKKÜRLER', 'altyazı', 'Altyazi', 'AltyazI', 'ALTYAZİ', '😀 emoji [x] (y) ok', 'a [b [c] d] e', 'a\nb\nThank you for watching\nc', 'Subtitles by\nsomeone', 'Merhaba. Abone ol. Güle güle.'];
  for (const t of texts) await same('whisper.clean', [t], () => w.clean(t));
  assert.equal(await value('whisper.clean', 'Altyaz\u0131 M.K.'), '');
  // The script names the install folder and the Vulkan build folder; the old one finds that folder by itself (here: none).
  const saved = process.env.LOCALAPPDATA;
  try { for (const home of ['C:\\Users\\x\\AppData\\Local', "C:\\Users\\o'b\\Local", 'D:\\ğ ş\\L']) {
    process.env.LOCALAPPDATA = home; const want = w.installScript(); const at = /\$vk='((?:[^']|'')*)'; /.exec(want)[1];
    for (const v of [at.replace(/''/g, "'"), '', 'C:\\Program Files\\Dispatch\\whisper-vulkan', "C:\\it's\\vk"]) assert.equal((await spawnRust({ LOCALAPPDATA: home }, 'whisper.installScript', [v])).value, want.replace(`$vk='${at}'; `, `$vk='${v.replace(/'/g, "''")}'; `));
  } } finally { if (saved === undefined) delete process.env.LOCALAPPDATA; else process.env.LOCALAPPDATA = saved; }
});

test('whisper: the engine is started once, restarted for another language, and asked (a stand-in server)', async () => {
  const w = old('whisper.cjs'), bin = fs.mkdtempSync(path.join(os.tmpdir(), 'whisperbin-')), src = path.join(bin, 'fake.rs');
  fs.writeFileSync(src, `use std::{env, fs, io::{Read, Write}, net::TcpListener};
fn main() { let a: Vec<String> = env::args().collect(); let me = env::current_exe().unwrap(); let cfg: String = fs::read_to_string(me.with_file_name("fake.cfg")).unwrap_or_default(); let mut c = cfg.lines(); let mode = c.next().unwrap_or("").to_string(); let text = c.next().unwrap_or("").to_string(); let log = c.next().unwrap_or("").to_string();
  let at = |k: &str| a.iter().position(|x| x == k).map(|i| a[i + 1].clone()).unwrap_or_default(); let say = |s: String| { if !log.is_empty() { let mut f = fs::OpenOptions::new().create(true).append(true).open(&log).unwrap(); writeln!(f, "{s}").unwrap(); } };
  let mut shown = a[1..].to_vec(); for i in 0..shown.len() { if i > 0 && a[i] == "--port" { shown[i] = "PORT".into(); } } say(format!("start {} cwd={}", shown.join("|"), env::current_dir().unwrap().display()));
  if mode == "crash" { eprintln!("first\\nsecond\\nthird\\nfourth boom"); std::process::exit(1) }
  let l = TcpListener::bind(("127.0.0.1", at("--port").parse::<u16>().unwrap())).unwrap();
  for s in l.incoming() { let mut s = s.unwrap(); let mut buf = vec![]; let mut one = [0u8; 4096]; let (mut head, mut need) = (0usize, 0usize);
    loop { let n = s.read(&mut one).unwrap_or(0); if n == 0 { break } buf.extend(&one[..n]); if head == 0 { if let Some(p) = buf.windows(4).position(|w| w == b"\\r\\n\\r\\n") { head = p + 4; let h = String::from_utf8_lossy(&buf[..head]).to_lowercase(); need = h.split("content-length:").nth(1).and_then(|x| x.split("\\r\\n").next()).and_then(|x| x.trim().parse().ok()).unwrap_or(0); } } if head > 0 && buf.len() >= head + need { break } }
    let req = String::from_utf8_lossy(&buf).into_owned(); let (code, body) = if req.starts_with("POST /inference") { let names: Vec<String> = req.split("name=\\"").skip(1).map(|x| x.split('"').next().unwrap().to_string()).collect(); let vals: Vec<String> = req.split("\\r\\n\\r\\n").skip(2).map(|x| x.split("\\r\\n").next().unwrap().to_string()).take(2).collect(); say(format!("form {} | {} | wavlen={}", names.join(","), vals.join(","), need)); if mode == "500" { (500, "no".to_string()) } else if mode == "badjson" { (200, "{oops".into()) } else { (200, format!("{{\\"text\\": {}}}", serde(&text))) } } else { (200, "ok".to_string()) };
    let _ = write!(s, "HTTP/1.1 {code} X\\r\\ncontent-type: application/json\\r\\ncontent-length: {}\\r\\nconnection: close\\r\\n\\r\\n{body}", body.len()); } }
fn serde(s: &str) -> String { let mut o = String::from("\\""); for ch in s.chars() { match ch { '"' => o.push_str("\\\\\\""), '\\\\' => o.push_str("\\\\\\\\"), '\\n' => o.push_str("\\\\n"), c => o.push(c) } } o.push('"'); o }
`);
  execFileSync('rustc', ['-o', path.join(bin, 'fake.exe'), src], { stdio: 'pipe' });
  const wav = Buffer.from('RIFF\x24\x00\x00\x00WAVEfmt ' + 'ğ'.repeat(20)), b64 = wav.toString('base64'), saved = process.env.LOCALAPPDATA, logs = temp(), at = (mode, text, log) => fs.writeFileSync(path.join(bin, 'fake.cfg'), [mode, text, log].join('\n'));
  const scenarios = [
    { name: 'nothing installed', prep: () => {}, steps: [['status'], ['transcribe', b64, 'tr'], ['ensure', 'tr']] },
    { name: 'installed (cpu)', files: h => { fs.mkdirSync(path.join(h, 'bin/sub'), { recursive: true }); fs.copyFileSync(path.join(bin, 'fake.exe'), path.join(h, 'bin/sub/whisper-server.exe')); fs.writeFileSync(path.join(h, 'flavor.txt'), 'cpu\r\n'); fs.writeFileSync(path.join(h, 'ggml-small-q5_1.bin'), 'm'); }, mode: ['ok', 'Merhaba dünya. Altyaz\u0131 M.K.'],
      steps: [['status'], ['transcribe', b64, 'tr'], ['transcribe', b64, 'tr'], ['status'], ['transcribe', b64, 'en'], ['transcribe', b64, ''], ['transcribe', b64, undefined], ['stop'], ['status'], ['ensure', 'tr'], ['status'], ['stop']] },
    { name: 'a model of the other flavor is missing', files: h => { fs.mkdirSync(path.join(h, 'bin'), { recursive: true }); fs.copyFileSync(path.join(bin, 'fake.exe'), path.join(h, 'bin/whisper-server.exe')); fs.writeFileSync(path.join(h, 'flavor.txt'), 'cuda'); fs.writeFileSync(path.join(h, 'ggml-small-q5_1.bin'), 'm'); }, mode: ['ok', 'x'], steps: [['status'], ['transcribe', b64, 'tr']] },
    { name: 'vulkan flavor, a text of only an invention', files: h => { fs.mkdirSync(path.join(h, 'bin'), { recursive: true }); fs.copyFileSync(path.join(bin, 'fake.exe'), path.join(h, 'bin/whisper-server.exe')); fs.writeFileSync(path.join(h, 'flavor.txt'), 'vulkan'); fs.writeFileSync(path.join(h, 'ggml-large-v3-turbo-q5_0.bin'), 'm'); }, mode: ['ok', '[Müzik]'], steps: [['status'], ['transcribe', b64, 'tr'], ['stop']] },
    { name: 'the engine dies while loading', files: h => { fs.mkdirSync(path.join(h, 'bin'), { recursive: true }); fs.copyFileSync(path.join(bin, 'fake.exe'), path.join(h, 'bin/whisper-server.exe')); fs.writeFileSync(path.join(h, 'ggml-large-v3-turbo-q5_0.bin'), 'm'); }, mode: ['crash', ''], steps: [['transcribe', b64, 'tr'], ['status']] },
    { name: 'the engine answers with an error, then with rubbish', files: h => { fs.mkdirSync(path.join(h, 'bin'), { recursive: true }); fs.copyFileSync(path.join(bin, 'fake.exe'), path.join(h, 'bin/whisper-server.exe')); fs.writeFileSync(path.join(h, 'ggml-large-v3-turbo-q5_0.bin'), 'm'); }, mode: ['500', ''], steps: [['transcribe', b64, 'tr'], ['stop']] },
  ];
  try { for (const sc of scenarios) {
    const run = async side => { const h = temp(), dir = path.join(h, 'Dispatch', 'whisper'), log = path.join(logs, side + sc.name.replace(/\W/g, '') + '.log'); sc.files?.(dir); at(...(sc.mode || ['ok', '']), log); fs.rmSync(log, { force: true });
      let out; if (side === 'rust') out = (await spawnRust({ LOCALAPPDATA: h }, 'whisper.play', [600000, sc.steps])).value;
      else { process.env.LOCALAPPDATA = h; out = []; for (const [op, a, b] of sc.steps) { try { out.push({ value: op === 'status' ? w.status() : op === 'ensure' ? (await w.ensure(a), null) : op === 'stop' ? (w.stop(), null) : await w.transcribe(Buffer.from(a, 'base64'), b) }); } catch (e) { out.push({ error: e.message }); } } w.stop(); }
      await new Promise(r => setTimeout(r, 300)); const text = JSON.stringify({ out, log: fs.existsSync(log) ? fs.readFileSync(log, 'utf8') : '' }).replaceAll(JSON.stringify(h).slice(1, -1), '@'); return JSON.parse(text); };
    const r = await run('rust'), j = await run('js'); assert.deepEqual(r, j, sc.name);
  } } finally { if (saved === undefined) delete process.env.LOCALAPPDATA; else process.env.LOCALAPPDATA = saved; w.stop(); }
});

// ---- the apps and Blender tool lists, spoken to over stdin and stdout ----
const http = require('node:http'), net = require('node:net');
const listen = (h, kind = http) => new Promise(ok => { const s = kind.createServer(h); s.listen(0, '127.0.0.1', () => ok(s)); });
/** Starts a tool list and says each request in turn, waiting for its answer (requests without an id get none). */
const talk = (cmd, args, env, requests) => new Promise((ok, no) => {
  const p = require('node:child_process').spawn(cmd, args, { env: { ...process.env, ...env }, stdio: ['pipe', 'pipe', 'ignore'] }), out = []; let buf = '', want = null;
  const next = () => { const m = requests.shift(); if (!m) { setTimeout(() => p.kill(), 200); return; } if (m.id === undefined) { p.stdin.write(JSON.stringify(m) + '\n'); setTimeout(next, 50); return; } want = m.id; p.stdin.write(JSON.stringify(m) + '\n'); };
  p.stdout.setEncoding('utf8').on('data', d => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); if (!l.trim()) continue; const j = JSON.parse(l); out.push(j); if (j.id === want) next(); } });
  p.on('error', no); p.on('close', () => ok(out)); setTimeout(next, 100); setTimeout(() => { p.kill(); no(new Error('no end; got ' + JSON.stringify(out).slice(-300))); }, 20000).unref();
});
const rpc = (id, method, params) => ({ jsonrpc: '2.0', id, method, params });
const callTool = (id, name, args) => rpc(id, 'tools/call', { name, arguments: args });
test('apps gateway: apps, their tools and calls, over stdio and HTTP, the same answers', async () => {
  const dir = temp(), node = process.execPath, appsJs = path.join(__dirname, '../../../desktop/old-core/mcp-apps.cjs'), exe = require('./common.cjs').exe;
  put(dir, 'fake.js', `const rl = require('readline').createInterface({ input: process.stdin }); const send = m => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\\n');
rl.on('line', l => { const m = JSON.parse(l); if (m.method === 'initialize') return send({ id: m.id, result: { protocolVersion: m.params.protocolVersion, capabilities: {}, serverInfo: { name: 'fake' } } }); if (m.method === 'tools/list') return send({ id: m.id, result: m.params.cursor ? { tools: [{ name: 'Delete_Page', description: 'Delete a page. Gone for good.' }, { name: 'list' }] } : { tools: [{ name: 'create_page', description: 'Create a page ğ in the workspace.  Then more words.', inputSchema: { type: 'object', properties: { t: { type: 'string' } } } }, { name: 'search', description: 'Search pages!' }], nextCursor: 'c2' } });
  if (m.method === 'tools/call') { const n = m.params.name; if (n === 'boom') return send({ id: m.id, error: { code: 1, message: 'it broke ş' } }); if (n === 'boom2') return send({ id: m.id, error: { code: 2 } }); if (n === 'nothing') return send({ id: m.id, result: null }); if (n === 'flag') return send({ id: m.id, result: { content: [{ type: 'text', text: 'bad' }], isError: true } }); if (n === 'die') process.exit(7); return send({ id: m.id, result: { content: [{ type: 'text', text: n + ' ' + JSON.stringify(m.params.arguments) }] } }); } });`);
  put(dir, 'quick.js', "process.exit(3)");
  const log = []; const web = await listen((q, r) => { let b = ''; q.on('data', d => b += d); q.on('end', () => { const m = b ? JSON.parse(b) : {}; log.push(q.url + ' ' + (m.method || '') + ' ' + (q.headers['mcp-session-id'] || '-') + ' ' + q.headers['mcp-protocol-version'] + ' ' + q.headers.accept); const j = (o, c = 200, h = {}) => { r.writeHead(c, { 'content-type': 'application/json', ...h }); r.end(JSON.stringify(o)); };
    if (q.url === '/bad') { r.writeHead(500); return r.end(); } if (q.url === '/bad2') { r.writeHead(502); return r.end('gateway'); } if (m.method === 'initialize') return j({ jsonrpc: '2.0', id: m.id, result: {} }, 200, q.url === '/nosession' ? {} : { 'mcp-session-id': 'S1' }); if (m.id === undefined) { r.writeHead(202); return r.end(); }
    if (q.url === '/norsp') return j({ jsonrpc: '2.0', id: 999, result: {} }); if (q.url === '/err') return j({ jsonrpc: '2.0', id: m.id, error: { code: 5 } }); if (q.url === '/rubbish') { r.writeHead(200); return r.end('{no'); }
    if (m.method === 'tools/list') { r.writeHead(200, { 'content-type': 'text/event-stream' }); return r.end(`event: message\r\ndata: ${JSON.stringify({ jsonrpc: '2.0', id: 77, result: {} })}\r\n\r\nevent: message\r\ndata: ${JSON.stringify({ jsonrpc: '2.0', id: m.id, result: { tools: [{ name: 'deploy', description: 'Deploy it. Fast.' }, { name: 'logs', description: 'Read logs' }] } })}\r\n\r\n`); }
    if (m.method === 'tools/call') return j({ jsonrpc: '2.0', id: m.id, result: { content: [{ type: 'text', text: 'web ' + m.params.name + ' ' + JSON.stringify(m.params.arguments) }] } }); j({ jsonrpc: '2.0', id: m.id, error: { message: 'what?' } }); }); });
  const base = `http://127.0.0.1:${web.address().port}`;
  const apps = [{ id: 'notion', name: 'Notion (work)', desc: 'Pages and docs. More text here that is not shown.', command: node, args: [path.join(dir, 'fake.js')], env: { X: 'ğ' } }, { id: 'vercel', name: 'Vercel ğ', desc: 'Deploys!  Logs.', url: base + '/ok' }, { id: 'Notion2', name: 'Notion', command: node, args: [path.join(dir, 'fake.js')] }, { id: 'bad', name: 'Bad500', url: base + '/bad' }, { id: 'bad2', name: 'Bad502', url: base + '/bad2' }, { id: 'norsp', name: 'NoRsp', url: base + '/norsp' }, { id: 'err', name: 'Err', url: base + '/err' }, { id: 'rub', name: 'Rubbish', url: base + '/rubbish' }, { id: 'nos', name: 'NoSession', url: base + '/nosession' },
    { id: 'gone', name: 'Gone', command: 'C:\\no\\such\\prog.exe', args: [] }, { id: 'quick', name: 'Quick', command: node, args: [path.join(dir, 'quick.js')] }, { id: 'long', name: 'A very long name for an app', desc: '   ' }];
  const catalog = [{ name: 'Notion', desc: 'Pages. Wiki' }, { name: 'Çiçek', desc: 'Flowers ç!?  Next.' }, { name: 'VERCEL Ğ', desc: '' }, { name: 'Gone', desc: 'x'.repeat(300) }, { name: 'New', desc: null }];
  const file = path.join(dir, 'apps ğ.json'); fs.writeFileSync(file, JSON.stringify({ apps, catalog }));
  const reqs = () => [rpc(1, 'initialize', { protocolVersion: '2024-11-05' }), { jsonrpc: '2.0', method: 'notifications/initialized' }, rpc(2, 'initialize', {}), rpc(3, 'tools/list'), rpc(4, 'ping'), rpc(5, 'nothing/here'), { jsonrpc: '2.0', method: 'nothing/else' },
    callTool(10, 'apps_list', {}), callTool(11, 'apps_catalog', {}), callTool(12, 'app_tools', { app: 'notion' }), callTool(13, 'app_tools', { app: 'NOTION (work)', query: 'page' }), callTool(14, 'app_tools', { app: 'notion', query: 'zzz' }), callTool(15, 'app_tools', { app: 'notion', tool: 'create_page' }), callTool(16, 'app_tools', { app: 'notion', tool: 'delete_page' }), callTool(17, 'app_tools', { app: 'notion', tool: 'missing' }), callTool(18, 'app_tools', { app: 'notion', query: 'list, SEARCH' }),
    callTool(19, 'app_tools', { app: 'vercel' }), callTool(20, 'app_tools', { app: 'verc', query: 'logs' }), callTool(21, 'app_tools', { app: '' }), callTool(22, 'app_tools', { app: 'nope' }), callTool(23, 'app_tools', {}), callTool(24, 'app_call', { app: 'notion', tool: 'create_page', arguments: { t: 'ğ' } }), callTool(25, 'app_call', { app: 'notion', tool: 'create_page' }), callTool(26, 'app_call', { app: 'notion' }), callTool(27, 'app_call', { app: 'vercel', tool: 'deploy', arguments: { a: 1 } }),
    callTool(28, 'app_call', { app: 'notion', tool: 'boom' }), callTool(29, 'app_call', { app: 'notion', tool: 'boom2' }), callTool(30, 'app_call', { app: 'notion', tool: 'nothing' }), callTool(31, 'app_call', { app: 'notion', tool: 'flag' }), callTool(32, 'app_tools', { app: 'bad' }), callTool(33, 'app_tools', { app: 'bad2' }), callTool(34, 'app_tools', { app: 'norsp' }), callTool(35, 'app_tools', { app: 'err' }), callTool(36, 'app_tools', { app: 'rub' }), callTool(37, 'app_tools', { app: 'gone' }), callTool(38, 'app_tools', { app: 'quick' }), callTool(39, 'app_tools', { app: 'nos' }), callTool(40, 'app_tools', { app: 'long' }),
    callTool(41, 'app_tools', { app: 'Notion2' }), callTool(42, 'nonsense', { app: 'notion' }), callTool(43, 'nonsense', {}), rpc(44, 'tools/call', { name: 'apps_list' }), callTool(46, 'app_call', { app: 'notion', tool: 'die' }), callTool(47, 'app_call', { app: 'notion', tool: 'search' }), callTool(48, 'app_tools', { app: 'notion', tool: 'list' }), callTool(49, 'app_tools', { app: 'notion', query: '   ' })];
  const setups = [{ DISPATCH_APPS_FILE: file }, {}, { DISPATCH_APPS: JSON.stringify(apps.slice(0, 2)), DISPATCH_APPS_CATALOG: JSON.stringify(catalog) }, { DISPATCH_APPS: 'not json', DISPATCH_APPS_FILE: path.join(dir, 'missing.json') }, { DISPATCH_APPS: '0' }];
  for (const env of setups) {
    log.length = 0; const j = await talk(node, [appsJs], env, reqs()), jl = [...log]; log.length = 0; const r = await talk(exe, ['--mcp', 'apps'], env, reqs()), rl = [...log];
    const tidy = v => JSON.parse(JSON.stringify(v).replaceAll(JSON.stringify(dir).slice(1, -1), '@').replace(/exit -?\d+/g, 'exit N'));
    assert.deepEqual(tidy(r), tidy(j), JSON.stringify(Object.keys(env))); assert.deepEqual(rl, jl, 'the same requests reached the HTTP app');
  }
  assert.ok(log.length || true); web.close();
});

test('blender tools: commands to the add-on and its answers (a stand-in add-on)', async () => {
  const node = process.execPath, js = path.join(__dirname, '../../../desktop/old-core/mcp-blender.cjs'), exe = require('./common.cjs').exe, log = [];
  const addon = await listen(sock => { let b = ''; sock.on('data', d => { b += d; let c; try { c = JSON.parse(b); } catch { return; } b = ''; const p = c.params || {}; log.push(JSON.stringify({ type: c.type, params: { ...p, filepath: p.filepath ? 'FILE' : undefined } }));
    const say = (o, split) => { const t = JSON.stringify(o); if (split) { sock.write(t.slice(0, 7)); setTimeout(() => { sock.write(t.slice(7)); sock.end(); }, 80); } else sock.end(t); };
    if (c.type === 'get_viewport_screenshot') { if (p.max_size !== 13) fs.writeFileSync(p.filepath, Buffer.from([0x89, 0x50, 0x4e, 0x47, 1, 2, 3])); return say({ status: 'success', result: { ok: true } }); }
    const code = p.code || p.name || '';
    if (code === 'err') return say({ status: 'error', message: 'bad ş' }); if (code === 'errnomsg') return say({ status: 'error' }); if (code === 'split') return say({ status: 'success', result: { result: 'in two ğ' } }, true); if (code === 'null') return say({ status: 'success', result: null }); if (code === 'noresult') return say({ status: 'success' });
    if (code === 'num') return say({ status: 'success', result: 5 }); if (code === 'two') return say({ status: 'success', result: { result: 1, b: 2 } }); if (code === 'arr') return say({ status: 'success', result: [1, { a: 'ğ' }] }); if (code === 'emptyobj') return say({ status: 'success', result: {} }); if (code === 'objres') return say({ status: 'success', result: { result: { a: 1 } } });
    say({ status: 'success', result: c.type === 'get_object_info' ? 'object ' + p.name : { objects: ['Cube', 'Işık'], fps: 24 } }); }); }, net);
  const reqs = () => [rpc(1, 'initialize', {}), rpc(2, 'tools/list'), rpc(3, 'ping'), callTool(10, 'blender_scene_info', {}), callTool(11, 'blender_object_info', { name: 'Cube' }), callTool(12, 'blender_object_info', {}), ...['err', 'errnomsg', 'split', 'null', 'noresult', 'num', 'two', 'arr', 'emptyobj', 'objres', 'print(1)'].map((c, i) => callTool(20 + i, 'blender_execute_python', { code: c })), callTool(40, 'blender_execute_python', {}),
    callTool(41, 'blender_viewport_screenshot', {}), callTool(42, 'blender_viewport_screenshot', { max_size: 300 }), callTool(43, 'blender_viewport_screenshot', { max_size: 0 }), callTool(44, 'blender_viewport_screenshot', { max_size: 13 }), callTool(45, 'blender_nothing', {})];
  const tidy = v => JSON.parse(JSON.stringify(v).replace(/open '[^']*'/g, "open 'F'"));
  const env = { DISPATCH_BLENDER_PORT: String(addon.address().port) }, j = await talk(node, [js], env, reqs()), jl = [...log]; log.length = 0; const r = await talk(exe, ['--mcp', 'blender'], env, reqs()), rl = [...log];
  assert.deepEqual(tidy(r), tidy(j)); assert.deepEqual(rl, jl); assert.ok(r.some(x => x.result?.content?.[0]?.type === 'image'));
  addon.close();
  // Nothing listens and Blender is not known, or its file is not there.
  const dead = await listen(() => {}, net), port = dead.address().port; dead.close();
  for (const e of [{}, { DISPATCH_BLENDER_EXE: path.join(temp(), 'nope.exe') }]) { const env2 = { DISPATCH_BLENDER_PORT: String(port), ...e }; assert.deepEqual(await talk(exe, ['--mcp', 'blender'], env2, [callTool(1, 'blender_scene_info', {})]), await talk(node, [js], env2, [callTool(1, 'blender_scene_info', {})])); }
});
