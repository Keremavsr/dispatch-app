import { test, expect, _electron as electron } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';
test('simultaneous prompts open the right terminals and hold messages', async () => {
 const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-attention-'));
 const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: workspace, env: { ...process.env, HOME: workspace, DISPATCH_TEST_HOME: workspace, DISPATCH_HOME: workspace, DISPATCH_DEMO_ATTENTION: '1', VITE_DEV_SERVER_URL: '' } });
 try {
  const page = await app.firstWindow();
  await page.getByRole('button', { name: 'Start operation' }).click();
  const trustDialog = page.getByRole('dialog', { name: 'Trust this folder?' });
  await expect(trustDialog).toBeVisible();
  await expect(page.getByText('boss is waiting.')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(trustDialog).toBeVisible();
  await expect(trustDialog.getByRole('button', { name: 'Trust this folder' })).toBeVisible();
  // The demo CLI's question is not one Dispatch can answer itself: the dialog stays and sends the user to the terminal.
  await trustDialog.getByRole('button', { name: 'Trust this folder' }).click();
  await trustDialog.getByRole('button', { name: 'Open terminal' }).click();
  await expect(trustDialog).toHaveCount(0);
  await page.evaluate(() => window.army.input('boss', '1\r'));
  await expect(page.locator('.live-needs', { hasText: '2 agents need you' })).toBeVisible();
  await expect(page.getByRole('button', { name: /^coder .*approve command/ })).toBeVisible();
  await expect(page.getByRole('button', { name: /sign in$/ }).first()).toBeVisible();
  // The menu in its terminal is a card in its chat, with the same choices.
  await page.getByRole('button', { name: /^coder .*approve command/ }).click();
  const card = page.locator('.question-card');
  await expect(card.getByRole('button', { name: 'Yes' })).toBeVisible();
  await expect(card.getByRole('button', { name: 'No' })).toBeVisible();
  await page.screenshot({ path: 'test-results/menu-card.png' });
  await page.evaluate(() => window.army.send('coder', 'queued attention test'));
  await page.waitForTimeout(1000);
  expect(await page.evaluate(() => window.army.output('coder'))).not.toContain('queued attention test');
  await card.getByRole('button', { name: 'Yes' }).click();
  await expect(page.getByRole('button', { name: /^coder .*approve command/ })).toHaveCount(0);
  await expect(card).toHaveCount(0);
  await expect(page.locator('.live-needs', { hasText: '1 agent needs you' })).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.army.output('coder')), { timeout: 10000 }).toContain('queued attention test');
 } finally { await app.close(); fs.rmSync(workspace, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); }
});

