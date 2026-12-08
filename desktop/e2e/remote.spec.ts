import { test, expect, _electron as electron, Page } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';

// Two Dispatch instances on one machine: A shares, B connects and works on A's files.
const launch = (home: string) => electron.launch({ args: [path.resolve('electron/main.cjs')], cwd: home, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home, VITE_DEV_SERVER_URL: '' } });

async function waitUiReady(page: Page, needRail = true) {
  await expect(page.locator('#boot:not(.done)')).toHaveCount(0, { timeout: 25_000 });
  await expect(page.locator('.boot-overlay')).toHaveCount(0, { timeout: 25_000 });
  if (needRail) await expect(page.locator('.rail')).toBeVisible({ timeout: 15_000 });
  // Wait for 260ms boot fade-out / dialog entrance transitions to settle.
  await page.waitForTimeout(350);
}

test('connect to another Dispatch, pick its folders, survive it going away', async () => {
  test.setTimeout(120_000);
  const homeA = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-remote-a-'));
  const homeB = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-remote-b-'));
  fs.writeFileSync(path.join(homeA, 'hello-from-a.txt'), 'hi');
  fs.mkdirSync(path.join(homeA, 'project-on-a'));
  fs.writeFileSync(path.join(homeA, 'project-on-a', 'notes.md'), '# on A');
  const shots = path.resolve('..', '.dispatch', 'outputs', 'boss', 'remote');
  fs.mkdirSync(shots, { recursive: true });
  const a = await launch(homeA);
  let b = await launch(homeB);
  try {
    const pa = await a.firstWindow();
    await pa.waitForFunction(() => !!(window as any).army);
    const st = await pa.evaluate(() => (window as any).army.remote.share(true));
    expect(st.link).toMatch(/^dispatch:\/\//);
    const link = st.link.replace(/dispatch:\/\/[^:]+:/, 'dispatch://127.0.0.1:');

    let pb = await b.firstWindow();
    await pb.setViewportSize({ width: 1280, height: 800 });
    await waitUiReady(pb);
    await pb.getByRole('button', { name: 'Settings', exact: true }).first().click();
    await pb.getByLabel('Link').fill(link);
    await pb.getByRole('button', { name: 'Connect', exact: true }).click();
    const connBtn = pb.getByRole('button', { name: /^Connected to / });
    await expect(connBtn).toBeVisible({ timeout: 15_000 });
    const files = await pb.evaluate(() => (window as any).army.files.list(''));
    expect(JSON.stringify(files)).toContain('hello-from-a.txt');

    // Opening a folder on B shows A's disk.
    const chosen = pb.evaluate(() => (window as any).army.workspace());
    const picker = pb.getByRole('dialog');
    await expect(picker.getByRole('heading', { name: 'Choose a folder' })).toBeVisible();
    await expect(picker.getByText('project-on-a')).toBeVisible();
    await waitUiReady(pb);
    await pb.screenshot({ path: path.join(shots, '1-open-folder-on-a.png') });
    await picker.getByRole('option', { name: 'project-on-a' }).click();
    await picker.getByRole('button', { name: 'Open project-on-a' }).click();
    expect(path.resolve(await chosen)).toBe(path.resolve(homeA, 'project-on-a'));
    await waitUiReady(pb);
    await pb.screenshot({ path: path.join(shots, '2-connected.png') });
    await connBtn.hover();
    await pb.waitForTimeout(300);
    await pb.screenshot({ path: path.join(shots, '2b-connected-tooltip.png') });

    // "Reveal in File Explorer" and "Open" on B show A's folder in Dispatch's own picker, not in A's Explorer.
    await pb.evaluate(() => (window as any).army.files.act('reveal', ['notes.md']));
    const shown = pb.getByRole('dialog');
    await expect(shown.getByRole('heading', { name: 'project-on-a' })).toBeVisible({ timeout: 10_000 });
    await expect(shown.getByRole('option', { name: 'notes.md' })).toHaveAttribute('aria-selected', 'true');
    await expect(shown.getByRole('button', { name: 'Copy path' })).toBeVisible();
    await expect(shown.getByRole('button', { name: 'Close', exact: true }).last()).toBeVisible();
    await waitUiReady(pb);
    await pb.screenshot({ path: path.join(shots, '3-reveal-in-folder.png') });
    await shown.getByRole('button', { name: 'Close', exact: true }).last().click();
    await expect(shown).toHaveCount(0);
    // "Copy path" lands on B's clipboard.
    await pb.evaluate(() => (window as any).army.files.act('copy-path', ['notes.md']));
    await expect.poll(() => b.evaluate(({ clipboard }) => clipboard.readText())).toBe(path.join(homeA, 'project-on-a', 'notes.md'));

    // A goes away: B says so; B restarted while A is off offers retry or local.
    await a.close();
    await expect(pb.getByText(/Lost the connection/)).toBeVisible({ timeout: 15_000 });
    await b.close();
    b = await launch(homeB);
    pb = await b.firstWindow();
    await pb.setViewportSize({ width: 1280, height: 800 });
    await expect(pb.getByRole('heading', { name: /Could not connect/ })).toBeVisible({ timeout: 20_000 });
    await waitUiReady(pb, false);
    await pb.screenshot({ path: path.join(shots, '4-other-computer-off.png') });
    await pb.getByRole('button', { name: 'Use this computer' }).click();
    await expect(pb.getByRole('button', { name: 'Settings', exact: true }).first()).toBeVisible({ timeout: 15_000 });
    expect(await pb.evaluate(() => (window as any).army.remote.state().state)).toBe('local');
  } finally {
    await a.close().catch(() => {});
    await b.close().catch(() => {});
  }
});
