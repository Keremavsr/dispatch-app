// Manual test harness: a --demo desktop in a throwaway HOME, connected to a test Supabase project, that prints a
// pairing link and stays up so a phone (or the simulator) can pair and use it. Never touches the real ~/.dispatch.
// DISPATCH_SUPABASE_URL=... DISPATCH_SUPABASE_KEY=... node e2e/mobile-harness.cjs [link-file]
const { _electron: electron } = require('@playwright/test');
const fs = require('fs'); const os = require('os'); const path = require('path');
(async () => {
  // DISPATCH_HARNESS_HOME keeps the pairing across restarts; by default a fresh throwaway home.
  const keep = process.env.DISPATCH_HARNESS_HOME;
  const home = keep ? (fs.mkdirSync(keep, { recursive: true }), keep) : fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-harness-'));
  const app = await electron.launch({ args: [path.resolve(__dirname, '../electron/main.cjs'), '--demo'], cwd: home, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home, DISPATCH_TEST_HIDDEN: '1' } });
  const page = await app.firstWindow();
  await page.waitForFunction(() => !!window.army?.mobile, null, { timeout: 30000 });
  // A boss to talk to (in --demo no real CLI starts).
  const start = page.getByRole('button', { name: 'Start operation' });
  if (await start.isVisible({ timeout: 15000 }).catch(() => false)) await start.click();
  let st = await page.evaluate(([u, k]) => window.army.mobile.setup(u, k), [process.env.DISPATCH_SUPABASE_URL, process.env.DISPATCH_SUPABASE_KEY]);
  if (st.state !== 'online') throw new Error(st.error || st.state);
  if (!st.devices.length) {
    st = await page.evaluate(() => window.army.mobile.pair());
    if (process.argv[2]) fs.writeFileSync(process.argv[2], st.pairing.link);
    console.log('LINK', st.pairing.link);
  } else console.log('PAIRED', JSON.stringify(st.devices));
  const cleanup = async () => { if (!keep) { try { await page.evaluate(() => window.army.mobile.forget()); } catch {} } await app.close().catch(() => {}); if (!keep) fs.rmSync(home, { recursive: true, force: true }); process.exit(0); };
  process.on('SIGTERM', cleanup); process.on('SIGINT', cleanup);
  setInterval(async () => { try { const s = await page.evaluate(() => window.army.mobile.status()); console.log('STATUS', s.state, JSON.stringify(s.devices)); } catch {} }, 5000);
})().catch(e => { console.error('HARNESS FAILED', e); process.exit(1); });
