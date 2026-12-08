import { test, expect, _electron as electron } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';
// Ask aside: its model list opens inside the window, and picking another provider changes the side chat's model.
test('ask aside: the model picker opens on screen and switches provider', async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-side-'));
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs')], cwd: home, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home, VITE_DEV_SERVER_URL: '' } });
  try {
    const page = await app.firstWindow(); await page.waitForFunction(() => !!(window as any).army);
    await page.locator('.side-trigger').first().click();
    await expect(page.locator('.side-chat.open')).toBeVisible();
    await page.locator('.sc-model button').first().click();
    const pop = page.locator('.sc-model .mp-pop');
    await expect(pop).toBeVisible();
    const box = await pop.boundingBox(); const width = await page.evaluate(() => innerWidth);
    expect(box && box.x >= 0 && box.x + box.width <= width).toBe(true);
    await pop.getByText('Codex', { exact: true }).click();
    await pop.locator('.mp-model').first().click();
    await expect.poll(() => page.evaluate(() => (window as any).army.side.state().then((s: any) => s.provider))).toBe('codex');
  } finally { await app.close(); fs.rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); }
});
