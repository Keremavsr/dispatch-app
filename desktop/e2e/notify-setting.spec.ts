import { test, expect, _electron as electron } from '@playwright/test';
import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path';

test('boss-done notification setting is on by default and persists', async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-notify-'));
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: home, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home } });
  try {
    const page = await app.firstWindow();
    await page.getByRole('button', { name: 'Settings' }).first().click();
    const box = page.getByLabel('Notify when the boss finishes');
    await expect(box).toBeChecked({ timeout: 20000 });
    await page.screenshot({ path: '/Users/fatih/Desktop/GitHub/dispatch-app/.dispatch/outputs/boss/shots/notify-setting.png' });
    await box.uncheck();
    await expect.poll(() => { try { return JSON.parse(fs.readFileSync(path.join(home, '.dispatch', 'ui.json'), 'utf8')).notifyBossDone; } catch { return undefined; } }).toBe(false);
    expect(await app.evaluate(({ Notification }) => Notification.isSupported())).toBe(true);
  } finally { await app.close(); fs.rmSync(home, { recursive: true, force: true }); }
});
