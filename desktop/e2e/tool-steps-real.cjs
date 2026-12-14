// Real Claude, hidden window: the chat shows each tool call as its own row while the agent works (a spinner while it
// runs), then its result; a click opens the diff of an edit and the output of a command.
// Works with the English and the Turkish interface (the rows translate themselves).
// Needs a signed-in Claude Code and a build (npm run build). Run: node e2e/tool-steps-real.cjs [shots folder]
const { _electron: electron } = require('playwright');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const root = path.resolve(__dirname, '..');
const wait = ms => new Promise(r => setTimeout(r, ms));
const shots = path.resolve(process.argv[2] || path.join(root, 'test-results')); fs.mkdirSync(shots, { recursive: true });
const RAN = '(Ran|Çalıştırdı)', EDITED = '(Edited|Düzenledi)';
const log = (ok, text) => { console.log(`${ok ? 'PASS' : 'FAIL'} ${text}`); if (!ok) process.exitCode = 1; };
async function until(fn, ms, step = 400) { const end = Date.now() + ms; let v; while (Date.now() < end) { v = await fn().catch(() => null); if (v) return v; await wait(step); } return v; }
(async () => {
  const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-steps-'));
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-steps-home-'));
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^CLAUDE_?CODE|^CLAUDECODE|^CLAUDE_PID/.test(k)));
  const app = await electron.launch({ args: [path.join(root, 'electron/main.cjs')], cwd: workspace, env: { ...env, DISPATCH_HOME: home, DISPATCH_TEST_HIDDEN: '1', VITE_DEV_SERVER_URL: '' } });
  try {
    const page = await app.firstWindow();
    await page.waitForFunction(() => !!window.army);
    await page.getByLabel(/^(Provider|Sağlayıcı)$/).selectOption('claude', { timeout: 30000 });
    const models = await page.getByLabel(/^Model$/).locator('option').allTextContents();
    await page.getByLabel(/^Model$/).selectOption(models.find(m => /haiku/i.test(m)) || models[0]);
    await page.getByRole('button', { name: /^(Start operation|Operasyonu başlat)$/ }).click();
    // A folder Claude has never seen asks for trust first (the chat shows it as a dialog).
    await until(async () => (await page.evaluate(() => window.army.attention.list())).boss === 'Trust folder', 30000);
    // The first answer can come before the whole menu is on the screen; ask again until it is gone, as a user would.
    const trusted = await until(async () => { const a = await page.evaluate(() => window.army.attention.list()); if (!a.boss) return true; if (a.boss === 'Trust folder') await page.evaluate(() => window.army.attention.trust()); return false; }, 45000, 2500);
    if (!trusted) throw new Error('the trust question did not go away');
    await wait(3000);
    const replies = () => { try { return fs.readFileSync(path.join(workspace, '.dispatch', 'log.jsonl'), 'utf8').split('\n').filter(Boolean).map(l => JSON.parse(l)).filter(m => m.from === 'boss' && m.to === 'you'); } catch { return []; } };
    const tail = () => page.evaluate(() => window.army.output('boss')).then(o => o.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, '').slice(-1500)).catch(() => '');
    const t0 = Date.now(), at = () => `${((Date.now() - t0) / 1000).toFixed(0)} s`;
    const prompt = [
      'Test of tool calls. Do exactly these steps in order, one tool call per step, then reply with one line: DONE.',
      '1) Write tool: create notes.txt with three lines: alpha, beta, gamma.',
      '2) Edit tool: in notes.txt change beta to BETA.',
      '3) Read tool: read notes.txt.',
      '4) Grep tool: search for gamma in this folder.',
      '5) Bash tool: node -e "setTimeout(()=>console.log(\'slow done\'),9000)"',
      '6) Bash tool: node -e "console.error(\'boom\'); process.exit(3)"   (it fails on purpose; go on)',
    ].join('\n');
    // Approvals would stop the tools: run it with Claude's auto or bypass mode as the default.
    await page.evaluate(text => window.army.send('boss', text), prompt);
    // While the slow command runs: its row is in the chat with a spinner, the earlier rows are done.
    const running = await until(() => page.evaluate(ran => [...document.querySelectorAll('.tstep[data-state="running"] .tstep-row')].map(b => b.textContent).find(t => new RegExp('^' + ran).test(t || '')) || null, RAN), 150000, 250);
    log(!!running, `a running command row shows live (${at()}): ${running}`);
    if (!running) console.log('terminal tail:', await tail(), '\ntrail:', await page.evaluate(() => document.querySelector('.trail')?.outerHTML.slice(0, 3000)));
    const before = await page.evaluate(() => [...document.querySelectorAll('.trail .tstep > .tstep-row')].map(b => `${b.closest('.tstep').dataset.state}: ${b.textContent}`));
    console.log('… rows while running:\n   ' + before.join('\n   '));
    log(before.some(t => new RegExp('^done: ' + EDITED + '\\s*notes\\.txt').test(t)), 'the edit row is done before the command ends');
    await page.screenshot({ path: path.join(shots, 'steps-live.png') });
    // The turn ends: the trail folds to one line; opened, the rows are there with their results.
    const reply = await until(async () => replies().find(m => /DONE/.test(m.text)), 150000);
    log(!!reply, `the agent replied DONE (${at()})`);
    await until(() => page.evaluate(() => !document.querySelector('.trail.is-live')), 15000);
    const head = page.locator('.trail-head').first();
    await head.click();
    const rows = await page.evaluate(() => [...document.querySelectorAll('.trail .trail-steps > .tstep > .tstep-row')].map(b => `${b.closest('.tstep').dataset.state}: ${b.textContent}`));
    console.log('… rows after the turn:\n   ' + rows.join('\n   '));
    log(rows.some(t => new RegExp('^error: ' + RAN).test(t)), 'the failing command is marked Failed');
    log(!rows.some(t => /^running/.test(t)), 'nothing shows as running after the turn');
    await page.locator('.tstep-row', { hasText: new RegExp('^' + EDITED) }).first().click();
    await page.locator('.tstep-row', { hasText: /slow done|setTimeout/ }).first().click();
    await page.locator('.tstep-row', { hasText: /process\.exit/ }).first().click();
    await wait(600);
    const diff = await page.locator('.tstep-diff').first().textContent();
    log(/BETA/.test(diff || '') && /beta/.test(diff || ''), 'the edit opens to its diff');
    const outs = await page.locator('.tstep-out').allTextContents();
    log(outs.some(o => /slow done/.test(o)), 'the command opens to its output');
    // The office scene takes the top of the chat: hide it so the opened rows fit in the picture.
    await page.locator('button[aria-pressed="true"][title^="Office view"]').click().catch(() => {});
    await wait(800);
    await page.evaluate(() => { const l = document.querySelector('.message-list'); const t = document.querySelector('.trail'); if (l && t) l.scrollTop = t.getBoundingClientRect().top - l.getBoundingClientRect().top + l.scrollTop - 40; });
    await wait(300);
    await page.screenshot({ path: path.join(shots, 'steps-open.png') });
  } catch (e) { log(false, e.stack); }
  finally {
    await app.close().catch(() => {}); await wait(1500);
    for (const d of [workspace, home]) try { fs.rmSync(d, { recursive: true, force: true, maxRetries: 8, retryDelay: 500 }); } catch {}
    console.log('workspace was', workspace);
  }
})();
