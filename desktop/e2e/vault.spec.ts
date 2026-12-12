import { test, expect, _electron as electron } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';

const put = (root: string, rel: string, text: string) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); };

// Made-up data only. The home folder is a temp folder, so the migration never sees the real ~/.claude.
test('vault: settings, boss index from the vault, migration plan and move', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-vault-e2e-'));
  const home = path.join(root, 'home'), workspace = path.join(root, 'Projeler', 'Ornek'), vault = path.join(root, 'Beyin');
  put(vault, 'Ana/Core.md', '# Core\n\nÖrnek kullanıcı Türkçe yazar.\n');
  put(vault, 'Ana/Kurallar.md', '# Kurallar\n\n- Örnek kural: push yok.\n- [kapsam: baska] Başka projenin kuralı.\n');
  put(home, '.dispatch/memory-global.json', JSON.stringify({ vaultEnabled: true, vaultPath: vault }));
  put(workspace, 'beyin/Kurallar.md', '# Proje kuralları\n\n- Örnek proje kuralı.\n');
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: workspace, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home, DISPATCH_TEST_HIDDEN: '1' } });
  try {
    const page = await app.firstWindow();
    await page.getByRole('button', { name: 'Settings' }).click();
    await expect(page.getByLabel('Use one vault for every project')).toBeChecked();
    await expect(page.getByText(/This workspace is not mapped to a vault project yet/)).toBeVisible();
    await page.getByRole('button', { name: 'Show plan' }).click();
    await expect(page.locator('.mem-plan pre')).toContainText('Ornek');
    await expect(page.locator('.mem-plan pre')).toContainText('beyin/ moves into the vault, junction left behind');
    await page.getByRole('button', { name: 'Move', exact: true }).click();
    await page.getByRole('dialog').getByRole('button', { name: 'Move' }).click();
    await expect(page.getByText(/Done\. Backup and undo list:/)).toBeVisible();
    expect(fs.lstatSync(path.join(workspace, 'beyin')).isSymbolicLink()).toBe(true);
    expect(fs.readFileSync(path.join(vault, 'projeler', 'Ornek', 'Kurallar.md'), 'utf8')).toContain('Örnek proje kuralı');
    await page.getByLabel('Point CLAUDE.md and AGENTS.md at the vault').check();
    await expect.poll(() => fs.existsSync(path.join(workspace, 'AGENTS.md')) && fs.readFileSync(path.join(workspace, 'AGENTS.md'), 'utf8')).toContain('projeler/Ornek/');
    await page.getByRole('button', { name: 'Open memory' }).click();
    await page.getByRole('tab', { name: 'Boss index' }).click();
    await expect(page.locator('.mem-index')).toContainText('## Dispatch vault');
    await expect(page.locator('.mem-index')).toContainText('Örnek kural: push yok.');
    await expect(page.locator('.mem-index')).toContainText('Örnek proje kuralı.');
    await expect(page.locator('.mem-index')).not.toContainText('Başka projenin kuralı');
    await page.getByRole('button', { name: 'Settings' }).click();
    await page.getByRole('button', { name: 'Undo move' }).click();
    await page.getByRole('dialog').getByRole('button', { name: 'Undo' }).click();
    await expect(page.getByText('Undone.')).toBeVisible();
    expect(fs.lstatSync(path.join(workspace, 'beyin')).isSymbolicLink()).toBe(false);
  } finally {
    await app.close();
    fs.rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
  }
});
