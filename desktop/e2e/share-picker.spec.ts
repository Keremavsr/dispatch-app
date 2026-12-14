import { test, expect, _electron as electron } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';
import http from 'node:http';

// A tool page (an iframe) and its pop-out ask for the screen: the user picks a screen or a window, or cancels.
test('screen share: a tool page and its pop-out choose what to share', async () => {
  test.setTimeout(120000);
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-share-'));
  const server = http.createServer((_req, res) => res.writeHead(200, { 'Content-Type': 'text/html' }).end(`<!doctype html>
<button id="ask">Share</button><button id="pop">Pop out</button><output id="out"></output>
<script>
const share = async () => {
  out.textContent = '';
  try {
    const s = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: true });
    out.textContent = 'video ' + s.getVideoTracks().length + ' audio ' + s.getAudioTracks().length;
    s.getTracks().forEach(t => t.stop());
  } catch (e) { out.textContent = 'refused ' + e.name; }
};
ask.onclick = share;
pop.onclick = () => { const w = window.open('', 'dispatch-popout'); const b = w.document.createElement('button'); b.textContent = 'Share from pop-out'; b.onclick = share; w.document.body.append(b); };
</script>`));
  await new Promise<void>(r => server.listen(0, '127.0.0.1', r));
  const url = `http://127.0.0.1:${(server.address() as { port: number }).port}/`;
  const env = { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home, DISPATCH_TEST_HIDDEN: '1' };
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: home, env });
  try {
    const page = await app.firstWindow();
    await page.evaluate(src => { const f = document.createElement('iframe'); f.src = src; f.id = 'tool'; f.allow = 'display-capture'; f.style.cssText = 'position:fixed;inset:0;width:400px;height:200px;z-index:9999;background:#fff'; document.body.append(f); }, url);
    const tool = page.frameLocator('#tool');
    const picker = async (click: () => Promise<void>) => {
      const find = () => app.windows().find(w => !w.isClosed() && w.url().endsWith('share-picker.html'));
      await expect.poll(() => !!find()).toBe(false);
      await click();
      await expect.poll(() => !!find(), { message: 'the picker did not open', timeout: 30000 }).toBe(true);
      const p = find()!;
      await expect(p.locator('.source').first()).toBeVisible();
      return p;
    };
    const ask = () => tool.locator('#ask').click();
    // A frame just added takes no clicks for a moment (it runs in its own process).
    await expect(tool.locator('#ask')).toBeVisible();
    await page.waitForTimeout(2000);

    let p = await picker(ask);
    await p.getByRole('button', { name: 'Cancel' }).click();
    await expect(tool.locator('#out')).toContainText('refused');

    p = await picker(ask);
    await p.keyboard.press('Escape').catch(() => {});
    await expect(tool.locator('#out')).toContainText('refused');

    p = await picker(ask);
    await p.locator('.source').first().click();
    await p.getByRole('button', { name: 'Share', exact: true }).click();
    await expect(tool.locator('#out')).toHaveText('video 1 audio 1');

    p = await picker(ask);
    await p.getByRole('tab', { name: 'Windows' }).click();
    if (await p.locator('.source').count()) {
      await p.locator('.source').first().dblclick().catch(() => {});
      await expect(tool.locator('#out')).toHaveText(process.platform === 'win32' ? 'video 1 audio 1' : 'video 1 audio 0');
    } else await p.getByRole('button', { name: 'Cancel' }).click();

    const popped = app.waitForEvent('window');
    await tool.locator('#pop').click();
    const pop = await popped;
    p = await picker(() => pop.getByRole('button', { name: 'Share from pop-out' }).click());
    await p.locator('.source').first().click();
    await p.getByRole('button', { name: 'Share', exact: true }).click();
    await expect(tool.locator('#out')).toContainText('video 1');

    // Dispatch's own page (the music visualizer) is not asked.
    const own = await page.evaluate(async () => { const s = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: true }); const n = s.getAudioTracks().length; s.getTracks().forEach(t => t.stop()); return n; });
    expect(own).toBe(1);
  } finally { await app.close().catch(() => {}); server.close(); fs.rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); }
});
