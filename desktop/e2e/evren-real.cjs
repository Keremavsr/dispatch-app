// Real API provider on the Codex route: save the provider (the Responses API is detected), start the boss on it, a reply
// in the chat, a tool call (file + shell), working state, Stop, the same conversation after a restart, and a sub-agent.
// EVREN_API_KEY=... node e2e/evren-real.cjs   (needs npm run build, npm run build:core and the codex CLI)
const { _electron: electron } = require('playwright');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const root = path.resolve(__dirname, '..'), wait = ms => new Promise(r => setTimeout(r, ms));
const key = process.env.EVREN_API_KEY; if (!key) { console.error('Set EVREN_API_KEY'); process.exit(2); }
const MODEL = process.env.EVREN_MODEL || 'deepseek-v4.1-flash', PROVIDER = 'local:' + encodeURIComponent(MODEL);
const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-evren-')), shots = path.resolve(root, '..', '.dispatch', 'outputs', 'boss', 'evren-e2e');
fs.mkdirSync(shots, { recursive: true });
const log = (ok, t) => { console.log(`${ok ? 'PASS' : 'FAIL'} ${t}`); if (!ok) process.exitCode = 1; };
// Codex keeps its own home; sign-in is not needed for a custom provider, so an empty one is enough.
const codexHome = path.join(home, '.codex'); fs.mkdirSync(codexHome, { recursive: true });
const launch = () => electron.launch({ args: [path.join(root, 'electron/main.cjs')], cwd: home, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home, CODEX_HOME: codexHome, XDG_DATA_HOME: path.join(home, 'xdg'), VITE_DEV_SERVER_URL: '' } });
(async () => {
  let app = await launch(), page = await app.firstWindow();
  const until = async (fn, ms, step = 500) => { const end = Date.now() + ms; let v; while (Date.now() < end) { v = await Promise.resolve().then(fn).catch(() => null); if (v) return v; await wait(step); } return v; };
  const lines = () => { try { return fs.readFileSync(path.join(home, '.dispatch', 'log.jsonl'), 'utf8').split('\n').filter(Boolean).map(l => JSON.parse(l)); } catch { return []; } };
  const said = (who, to = 'you') => lines().filter(m => m.from === who && m.to === to).map(m => m.text);
  const working = (n = 'boss') => page.evaluate(n => window.army.isWorking(n), n);
  const tail = (n = 'boss') => page.evaluate(n => window.army.output(n), n).then(o => String(o).slice(-1500));
  const answerAttention = async (n = 'boss') => { const a = await page.evaluate(() => window.army.attention.list()).catch(() => ({})); if (a[n] === 'Trust folder') await page.evaluate(() => window.army.attention.trust()).catch(() => {}); const q = await page.evaluate(() => window.army.questions.list()).catch(() => ({})); if (q[n]?.kind === 'menu') await page.evaluate(([n, l]) => window.army.questions.answer(n, { label: l }), [n, q[n].options[0]]).catch(() => {}); };
  try {
    await page.waitForFunction(() => !!window.army);
    // 1. Save: the API is detected, not chosen.
    const saved = await page.evaluate(([k, m]) => window.army.localAI.save({ baseURL: 'https://evren-llmapi.ssyz.org.tr/v1', name: 'Evren', icon: 'evren', apiKey: k, model: m, models: [m] }), [key, MODEL]);
    const list = await page.evaluate(() => window.army.localAI.list());
    const item = list.find(x => x.model === MODEL);
    log(item?.api === 'responses', `saved, Responses API detected (api=${item?.api}, count=${saved?.count})`);
    log(!JSON.stringify(list).includes(key), 'the key never reaches the renderer');
    const check = await page.evaluate(id => window.army.providers.check(id), PROVIDER).catch(e => ({ error: String(e) }));
    log(check?.installed && check?.auth === 'signed-in', `provider check: ${check?.auth} ${check?.detail || check?.error || ''}`);
    // 2. Start the boss on it.
    await page.evaluate(([p, m]) => window.army.start({ name: 'boss', provider: p, model: m, body: 'You are a test agent. Keep answers to one short sentence.', extra: { role: 'boss', dispatch_approve: 'auto' } }), [PROVIDER, MODEL]);
    const dbg = await until(() => page.evaluate(() => window.army.debugAgent('boss')), 20000);
    console.log('agent:', JSON.stringify(dbg || {}).slice(0, 600));
    const out0 = await until(async () => { await answerAttention(); const t = await tail(); return /codex|OpenAI|›|context left/i.test(t) ? t : null; }, 90000);
    log(!!out0 && !/opencode/i.test(out0), 'the Codex CLI runs, not OpenCode');
    if (!out0) console.log('terminal:', await tail());
    // 3. A plain reply reaches the chat.
    await page.evaluate(() => window.army.send('boss', 'Reply with exactly: ALPHA'));
    log(!!(await until(async () => { await answerAttention(); return said('boss').some(t => /ALPHA/.test(t)); }, 240000, 1500)), 'reply in the chat');
    log(!!(await until(async () => !(await working()), 30000)), 'idle after the reply');
    // 4. Tool calls: file and shell.
    await page.evaluate(() => window.army.send('boss', 'Create a file named evren-check.txt in the current folder containing the word dispatch, then run a shell command that prints its contents, and reply with exactly: FILE-OK'));
    log(!!(await until(async () => { await answerAttention(); return said('boss').some(t => /FILE-OK/.test(t)); }, 300000, 1500)), 'tool turn answered');
    log(fs.existsSync(path.join(home, 'evren-check.txt')) && /dispatch/.test(fs.readFileSync(path.join(home, 'evren-check.txt'), 'utf8')), 'the file was really written');
    await until(async () => !(await working()), 30000);
    // 5. Stop ends a long turn.
    await page.evaluate(() => window.army.send('boss', 'Count from 1 to 300 in words, one per line. Do not use any tool.'));
    log(!!(await until(working, 60000)), 'working while it writes');
    await wait(4000); await page.evaluate(() => window.army.interrupt('boss'));
    log(!!(await until(async () => !(await working()), 20000)), 'Stop ends the turn');
    // 6. The same conversation after a restart.
    await page.evaluate(() => window.army.send('boss', 'Remember the code word KIWI. Reply with exactly: NOTED'));
    await until(async () => { await answerAttention(); return said('boss').some(t => /NOTED/.test(t)); }, 240000, 1500);
    await page.screenshot({ path: path.join(shots, 'chat.png') });
    await app.close(); app = await launch(); page = await app.firstWindow(); await page.waitForFunction(() => !!window.army);
    await wait(8000);
    await page.evaluate(() => window.army.send('boss', 'What was the code word? Reply with just the word.'));
    log(!!(await until(async () => { await answerAttention(); return said('boss').slice(-3).some(t => /KIWI/i.test(t)); }, 240000, 1500)), 'same conversation after a restart');
    // 7. A sub-agent on the same provider, through the dispatch CLI the boss uses.
    await page.evaluate(([p, m]) => window.army.start({ name: 'helper', provider: p, model: m, body: 'You are a helper. When you get a task, do it and report with dispatch send.', extra: { dispatch_approve: 'auto' } }), [PROVIDER, MODEL]);
    await wait(5000);
    await page.evaluate(() => window.army.send('helper', 'Run this shell command and nothing else: dispatch send --to you "HELPER-OK"'));
    log(!!(await until(async () => { await answerAttention('helper'); return lines().some(m => m.from === 'helper' && /HELPER-OK/.test(m.text)); }, 240000, 1500)), 'sub-agent reports back');
    await page.screenshot({ path: path.join(shots, 'team.png') });
  } catch (e) { log(false, 'crashed: ' + (e.stack || e)); try { console.log('terminal:', await tail()); } catch {} }
  finally { await app.close().catch(() => {}); }
})();
