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
  // goggles' files are already here, so nothing is downloaded
  const gogglesDir = path.join(home, '.dispatch', 'tools', 'bellyflop', 'goggles');
  if (!process.env.GOGGLES_DOWNLOAD) { fs.mkdirSync(gogglesDir, { recursive: true }); for (const f of ['goggles-r6.onnx', 'onnxruntime.dll', 'DirectML.dll']) fs.writeFileSync(path.join(gogglesDir, f), ''); }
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
    // the helper picker lists Claude, Codex and the custom providers, with their icons
    await page.getByRole('button', { name: /^Helper model:/ }).click();
    const helperPick = page.getByRole('dialog', { name: 'Choose helper model' });
    await expect(helperPick.getByRole('option', { name: /Codex/ })).toBeVisible();
    await expect(helperPick.getByRole('option', { name: /Evren/ })).toBeVisible();
    await helperPick.getByRole('option', { name: /Evren/ }).click();
    await helperPick.getByRole('option', { name: /glm-5\.3/ }).click();
    await expect.poll(() => saved().helperProvider).toBe('Evren');
    await expect.poll(() => saved().helper).toBe('glm-5.3');
    await page.keyboard.press('Escape');
    // an image model: the suggested Evren model first, then any provider
    await page.getByLabel('Image model on').selectOption('on');
    await expect.poll(() => saved().vision).toBe('qwen3.8-flash-next');
    await expect.poll(() => saved().visionProvider).toBe('Evren');
    await page.getByRole('button', { name: /^Image model:/ }).click();
    const imagePick = page.getByRole('dialog', { name: 'Choose image model' });
    await imagePick.getByRole('option', { name: /Claude/ }).first().click();
    await imagePick.getByRole('option', { name: /haiku/i }).first().click();
    await expect.poll(() => saved().visionProvider).toBe('claude');
    await page.getByLabel('Who does the steps').scrollIntoViewIfNeeded();
    await page.getByRole('button', { name: /^Helper model:/ }).click();
    await page.waitForTimeout(500);
    // the open list is on top of the Pictures group below it, not behind it
    const box = await page.getByRole('dialog', { name: 'Choose helper model' }).boundingBox();
    const onTop = await page.evaluate(({ x, y }) => !!document.elementFromPoint(x, y)?.closest('.mp-pop'), { x: box!.x + box!.width / 2, y: box!.y + box!.height - 12 });
    expect(onTop).toBe(true);
    await page.screenshot({ path: (process.env.BELLYFLOP_SHOT || 'e2e/screens/bellyflop-settings.png').replace(/\.png$/, '-picker.png') });
    await page.keyboard.press('Escape');
    // goggles: nothing to choose before the model is here; then off, automatic, graphics card or processor
    const gogglesOn = page.getByLabel('Run goggles on');
    if (process.env.GOGGLES_DOWNLOAD) {
      await expect(gogglesOn).toBeDisabled();
      await gogglesOn.scrollIntoViewIfNeeded();
      await page.screenshot({ path: process.env.GOGGLES_DOWNLOAD });
      await page.getByRole('button', { name: 'Download', exact: true }).click();
      await expect.poll(() => saved().goggles, { timeout: 120000 }).toBe('auto');
      await expect(gogglesOn).toHaveValue('auto');
    } else await expect(gogglesOn).toHaveValue('off');
    await gogglesOn.selectOption('cpu');
    await expect.poll(() => saved().goggles).toBe('cpu');
    await gogglesOn.selectOption('gpu');
    await expect.poll(() => saved().goggles).toBe('gpu');
    if (process.env.GOGGLES_DOWNLOAD) await page.screenshot({ path: process.env.GOGGLES_DOWNLOAD.replace('.png', '-ready.png') });
    await page.getByRole('button', { name: 'Remove', exact: true }).click();
    await expect(gogglesOn).toBeDisabled();
    await expect.poll(() => saved().goggles).toBe('off');
    expect(fs.existsSync(path.join(gogglesDir, 'goggles-r6.onnx'))).toBe(false);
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
