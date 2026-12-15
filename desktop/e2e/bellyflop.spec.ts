import { test, expect, _electron as electron } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';

// Bellyflop's page on the left rail (also reached from its Settings button in Tools): every choice is written to ~/.dispatch/bellyflop.json at once (bellyflop.exe
// rereads that file before each step), and the image model list comes from the custom AI providers.
test('bellyflop settings save live and list custom providers as image models', async () => {
  test.skip(process.platform !== 'win32', 'Bellyflop is Windows only');
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-bellyflop-'));
  fs.mkdirSync(path.join(home, '.dispatch'));
  fs.writeFileSync(path.join(home, '.dispatch', 'local-ai.json'), JSON.stringify([
    { name: 'Evren', model: 'qwen3.8-flash-next', baseURL: 'https://example.invalid/v1', icon: 'default', api: 'chat' },
    { name: 'Evren', model: 'glm-5.3', baseURL: 'https://example.invalid/v1', icon: 'default', api: 'chat' },
  ]));
  const env = { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home, VITE_DEV_SERVER_URL: '' };
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: home, env });
  const saved = () => JSON.parse(fs.readFileSync(path.join(home, '.dispatch', 'bellyflop.json'), 'utf8'));
  try {
    const page = await app.firstWindow();
    await page.getByRole('button', { name: 'Extensions' }).first().click();
    const row = page.locator('.prov-row').filter({ hasText: 'Bellyflop' });
    await expect(row.getByText('Built in')).toBeVisible({ timeout: 15000 });
    await row.getByRole('button', { name: 'Settings' }).click();
    await expect(page.getByRole('heading', { name: 'Bellyflop' })).toBeVisible();
    const railButton = page.locator('nav.rail').getByRole('button', { name: 'Bellyflop' });
    await expect(railButton).toHaveAttribute('aria-current', 'page');
    await page.getByLabel('Who does the steps').selectOption('helper');
    await expect.poll(() => saved().driver).toBe('helper');
    await page.getByLabel('Helper model').selectOption('claude-sonnet-5-5');
    await expect.poll(() => saved().helper).toBe('claude-sonnet-5-5');
    await page.getByLabel('Image provider').selectOption('Evren');
    await expect.poll(() => saved().visionProvider).toBe('Evren');
    await expect(page.getByLabel('Image model').locator('option')).toHaveText(['qwen3.8-flash-next (suggested)', 'glm-5.3']);
    await page.getByLabel('Image model').selectOption('glm-5.3');
    await expect.poll(() => saved().vision).toBe('glm-5.3');
    await page.getByLabel('Image model').selectOption('qwen3.8-flash-next');
    await expect.poll(() => saved().vision).toBe('qwen3.8-flash-next');
    await page.getByLabel('Pointer speed').selectOption('slow');
    await expect.poll(() => saved().speed).toBe('slow');
    await expect(page.getByRole('button', { name: 'Test' })).toBeVisible();
    await page.waitForTimeout(900); // let the entrance animation finish
    await page.screenshot({ path: process.env.BELLYFLOP_SHOT || 'e2e/screens/bellyflop-settings.png' });
    await page.getByRole('button', { name: 'Extensions' }).first().click();
    await expect(row).toBeVisible();
    await railButton.click();
    await expect(page.getByLabel('Pointer speed')).toHaveValue('slow');
  } finally { await app.close(); fs.rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); }
});
