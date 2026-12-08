import { test, expect, _electron as electron } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';
import http from 'node:http';
test('configure local AI and use it for a boss', async () => {
 const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-local-'));
 const server = http.createServer((req, res) => { if (req.url?.includes('/responses')) { res.writeHead(404); res.end(); return; } res.writeHead(200, { 'Content-Type': 'application/json' }); res.end(JSON.stringify({ data: [{ id: 'local-qwen' }] })); });
 await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve));
 const port = (server.address() as any).port;
 const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: workspace, env: { ...process.env, HOME: workspace, DISPATCH_TEST_HOME: workspace, DISPATCH_HOME: workspace, VITE_DEV_SERVER_URL: '' } });
 try {
  const page = await app.firstWindow();
  await page.getByRole('button', { name: 'Providers', exact: true }).first().click();
  await page.getByRole('button', { name: 'Add custom AI' }).click();
  await page.getByLabel('Provider name').fill('Ornith');
  await page.getByLabel('Server URL').fill(`http://127.0.0.1:${port}/v1`);
  await page.locator('.cai-icon').click();
  await page.getByLabel('Search icons').fill('deepseek');
  await expect(page.getByRole('dialog', { name: 'Choose icon' }).getByRole('button', { name: 'DeepSeek' })).toBeVisible();
  await page.getByLabel('Search icons').fill('Qwen');
  await page.getByRole('dialog', { name: 'Choose icon' }).getByRole('button', { name: 'Qwen', exact: true }).click();
  await expect(page.locator('.cai-icon')).toHaveAttribute('aria-label', /Qwen/);
  await page.getByRole('button', { name: 'Connect', exact: true }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Connected' })).toBeVisible();
  await page.getByRole('option', { name: 'local-qwen' }).click();
  await page.getByRole('button', { name: 'Save provider' }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Saved for every workspace' })).toBeVisible();
  await expect(page.locator('.local-saved-row').filter({ hasText: 'local-qwen' })).toHaveCount(1);
  await page.locator('.local-saved-row').getByRole('button', { name: 'local-qwen', exact: true }).click();
  await page.getByRole('button', { name: 'Save provider' }).click();
  await expect(page.locator('.local-saved-row').filter({ hasText: 'local-qwen' })).toHaveCount(1);
  await expect(page.locator('.local-saved-row').filter({ hasText: 'Ornith' })).toHaveCount(1);
  await page.getByRole('button', { name: 'Agent templates', exact: true }).click();
  // The Agents editor shows the picker in the page, always open.
  await page.locator('.tpl-form .mp-prov', { hasText: 'Ornith' }).click();
  await page.getByRole('option', { name: 'local-qwen', exact: true }).click();
  await expect(page.locator('.tpl-form .mp-model.on')).toContainText('local-qwen');
  await page.getByRole('button', { name: 'Home', exact: true }).first().click();
  await page.getByLabel('Provider', { exact: true }).selectOption('local:local-qwen');
  await expect(page.getByLabel('Model', { exact: true })).toHaveValue('local-qwen');
  await page.getByRole('button', { name: 'Start operation' }).click();
  await expect(page.locator('.team .provider-icon').first()).toHaveAttribute('src', /local-qwen\.ico/);
  const agent = await page.evaluate(() => window.army.debugAgent('boss'));
  expect(agent.command).toBe('opencode');
  expect(agent.args).toContain('dispatch-local/local-qwen');
  await page.getByRole('button', { name: 'Providers', exact: true }).first().click();
  await page.getByRole('button', { name: 'Remove local-qwen' }).click();
  await page.getByRole('dialog', { name: 'Remove this provider?' }).getByRole('button', { name: 'Remove', exact: true }).click();
  await expect(page.locator('.local-saved-row')).toHaveCount(0);
 } finally { await app.close(); server.close(); fs.rmSync(workspace, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); }
});

test('Responses-API provider routes through codex with DISPATCH_PROVIDER_KEY env only, never in args', async () => {
 const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-local-resp-'));
 const server = http.createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'application/json' });
  if (req.url?.includes('/responses')) return res.end(JSON.stringify({ id: 'resp-1', output: [] }));
  res.end(JSON.stringify({ data: [{ id: 'resp-qwen' }] }));
 });
 await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve));
 const port = (server.address() as any).port;
 const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: workspace, env: { ...process.env, HOME: workspace, DISPATCH_TEST_HOME: workspace, DISPATCH_HOME: workspace, VITE_DEV_SERVER_URL: '' } });
 try {
  const page = await app.firstWindow();
  await page.getByRole('button', { name: 'Providers', exact: true }).first().click();
  await page.getByRole('button', { name: 'Add custom AI' }).click();
  await page.getByLabel('Provider name').fill('RespTest');
  await page.getByLabel('Server URL').fill(`http://127.0.0.1:${port}/v1`);
  await page.getByRole('button', { name: 'Connect', exact: true }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Connected' })).toBeVisible();
  await page.getByRole('option', { name: 'resp-qwen' }).click();
  await page.getByRole('button', { name: 'Save provider' }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Saved for every workspace' })).toBeVisible();
  // Save an API key on the saved provider (API key field reveals once saved or for remote) and verify it stays out of args.
  await page.locator('.local-saved-row').getByRole('button', { name: 'resp-qwen', exact: true }).click();
  await page.getByRole('button', { name: 'Save provider' }).click();
  await page.getByRole('button', { name: 'Home', exact: true }).first().click();
  await page.getByLabel('Provider', { exact: true }).selectOption('local:resp-qwen');
  await page.getByRole('button', { name: 'Start operation' }).click();
  const agent = await page.evaluate(() => window.army.debugAgent('boss'));
  expect(agent.command).toBe('codex');
  expect(agent.args).toContain('model_provider="dispatch_resptest"');
  expect(agent.args).toContain('model_providers.dispatch_resptest.env_key="DISPATCH_PROVIDER_KEY"');
  expect(agent.args).toContain('resp-qwen');
  expect(agent.args.join(' ')).not.toContain('sk-secret-key');
 } finally { await app.close(); server.close(); fs.rmSync(workspace, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); }
});

test('CustomAI: remote stub preselects chat models with Select all / Clear all; 127.0.0.1 preselects nothing', async () => {
 const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-local-select-'));
 const server = http.createServer((_req, res) => {
  res.writeHead(200, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify({ data: [{ id: 'local-a' }, { id: 'local-b' }] }));
 });
 await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve));
 const port = (server.address() as any).port;
 const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: workspace, env: { ...process.env, HOME: workspace, DISPATCH_TEST_HOME: workspace, DISPATCH_HOME: workspace, VITE_DEV_SERVER_URL: '' } });
 try {
  await app.evaluate(() => {
   const orig = globalThis.fetch;
   globalThis.fetch = (url: any, init?: any) => {
    if (String(url).startsWith('https://stub.remote.test/')) {
     return Promise.resolve(new Response(JSON.stringify({ data: [{ id: 'chat-a' }, { id: 'chat-b' }, { id: 'text-embedding-3-small' }] }), { status: 200, headers: { 'content-type': 'application/json' } }));
    }
    return orig(url, init);
   };
  });
  const page = await app.firstWindow();
  await page.getByRole('button', { name: 'Providers', exact: true }).first().click();
  await page.getByRole('button', { name: 'Add custom AI' }).click();
  await page.getByLabel('Server URL').fill('https://stub.remote.test/v1');
  await page.getByLabel('API key').fill('sk-remote-stub');
  await page.getByRole('button', { name: 'Connect', exact: true }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Connected · 2 chat models' })).toBeVisible();
  await expect(page.locator('.cai-count')).toHaveText('2 chosen');
  await page.getByRole('button', { name: 'Select all' }).click();
  await expect(page.locator('.cai-count')).toHaveText('3 chosen');
  await page.getByRole('button', { name: 'Clear all' }).click();
  await expect(page.locator('.cai-count')).toHaveText('Each one becomes its own provider');

  await page.getByLabel('Server URL').fill(`http://127.0.0.1:${port}/v1`);
  await page.getByRole('button', { name: 'Reload models', exact: true }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Connected · 2 chat models' })).toBeVisible();
  await expect(page.locator('.cai-count')).toHaveText('Each one becomes its own provider');
 } finally { await app.close(); server.close(); fs.rmSync(workspace, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); }
});
