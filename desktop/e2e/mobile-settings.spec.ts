import { test, expect, _electron as electron } from '@playwright/test';
import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';

// Needs a test Supabase project with electron/mobile/setup.sql applied (skipped otherwise).
const URL_ = process.env.DISPATCH_SUPABASE_URL, KEY = process.env.DISPATCH_SUPABASE_KEY;
const SHOTS = process.env.DISPATCH_SHOTS;

test('Settings > Mobile: connect your own Supabase and show a pairing QR', async () => {
  test.skip(!URL_ || !KEY, 'set DISPATCH_SUPABASE_URL and DISPATCH_SUPABASE_KEY');
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-mobile-ui-'));
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: home, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home } });
  try {
    const page = await app.firstWindow();
    await page.getByRole('button', { name: 'Settings' }).first().click();
    await page.getByLabel('Project URL').fill(URL_!);
    await page.getByLabel('Anon key').fill(KEY!);
    await page.getByLabel('Project URL').scrollIntoViewIfNeeded();
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'mobile-setup.png') });
    await page.getByRole('button', { name: 'Connect Supabase' }).click();
    await expect(page.getByText('Connected', { exact: true })).toBeVisible({ timeout: 30000 });
    await page.getByRole('button', { name: 'Pair a phone' }).click();
    const qr = page.getByAltText('Pairing QR code');
    await expect(qr).toBeVisible({ timeout: 15000 });
    await qr.scrollIntoViewIfNeeded();
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, 'mobile-pair.png') });
    expect(fs.statSync(path.join(home, '.dispatch', 'mobile.json')).mode & 0o777).toBe(0o600);
    await page.getByRole('button', { name: 'Cancel' }).click();
    await expect(qr).toBeHidden();
    const st = await page.evaluate(() => (window as any).army.mobile.forget());
    expect(st.state).toBe('off');
  } finally { await app.close(); fs.rmSync(home, { recursive: true, force: true }); }
});
