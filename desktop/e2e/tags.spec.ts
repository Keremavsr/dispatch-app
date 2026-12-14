import { test, expect, _electron as electron } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';

// "@" offers apps and tools above the files; a picked tag shows its icon where the "@" is, the text under it lines up,
// and the sent message shows the same chip.
test('tags: pick a tool after @, see its icon in the box and in the sent message', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-tags-'));
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: root, env: { ...process.env, HOME: root, DISPATCH_TEST_HOME: root, DISPATCH_HOME: root, DISPATCH_TEST_HIDDEN: '1', VITE_DEV_SERVER_URL: '' } });
  try {
    const page = await app.firstWindow();
    await page.getByRole('button', { name: 'Start operation' }).click();
    const box = page.getByRole('textbox', { name: 'Message' });
    await box.click();
    await box.pressSequentially('make it with @Comf');
    const row = page.locator('.mention-row.is-tag', { hasText: 'ComfyUI' });
    await expect(row).toBeVisible();
    if (process.env.SHOTS) { await page.waitForTimeout(400); const m = (await page.locator('.mention-menu').boundingBox())!; await page.screenshot({ path: path.join(process.env.SHOTS, 'tags-menu.png'), clip: { x: m.x - 10, y: m.y - 10, width: m.width + 20, height: m.height + 70 } }); }
    await page.keyboard.press('Enter');
    await expect(box).toHaveValue('make it with @ComfyUI ');
    await box.pressSequentially('please');
    const tag = page.locator('.composer-mirror .composer-tag');
    await expect(tag).toHaveText('@ComfyUI');
    await expect(tag.locator('.composer-tag-icon img')).toBeVisible();
    // The mirror wraps exactly like the text box under it.
    const [ta, mirror] = await page.evaluate(() => [document.querySelector('.composer textarea')!.clientWidth, document.querySelector('.composer-mirror')!.clientWidth]);
    expect(ta).toBe(mirror);
    if (process.env.SHOTS) await page.locator('.composer').screenshot({ path: path.join(process.env.SHOTS, 'tags-composer.png') });
    await page.keyboard.press('Enter');
    const chip = page.locator('.message.mine .tag-chip', { hasText: 'ComfyUI' }).last();
    await expect(chip).toBeVisible();
    await page.waitForTimeout(2500); console.log('mine:', await page.locator('.message.mine').count(), 'chips:', await page.locator('.tag-chip').count(), 'err:', await page.locator('.error, [role=alert]').allInnerTexts());
    if (process.env.SHOTS) { const c2 = page.locator('.tag-chip').last(); await c2.scrollIntoViewIfNeeded(); await page.waitForTimeout(800); const b = (await c2.boundingBox())!; await page.screenshot({ path: path.join(process.env.SHOTS, 'tags-sent.png'), clip: { x: Math.max(0, b.x - 420), y: b.y - 40, width: 640, height: 90 } }); }
    // Tool calls in the activity trail: an MCP call shows its app's mark and a readable name, others a glyph.
    await app.evaluate(({ webContents }) => { for (const w of webContents.getAllWebContents()) w.send('activity', { name: 'boss', turn: true, steps: [
      { kind: 'thinking', text: 'Planning the images' },
      { kind: 'tool', id: 't1', tool: 'mcp__mcp_canva__generate-design', act: 'other', target: 'three simit posters', text: 'mcp__mcp_canva__generate-design · three simit posters' },
      { kind: 'tool', id: 't2', tool: 'Bash', act: 'run', target: 'echo "$HOME"; which magick', text: 'Bash · echo "$HOME"; which magick' },
      { kind: 'tool', id: 't3', tool: 'mcp__dispatch_memory__memory_search', act: 'other', target: 'simit', text: 'mcp__dispatch_memory__memory_search · simit' },
      { kind: 'tool', id: 't4', tool: 'Read', act: 'read', target: 'D:/work/brief.md', text: 'Read · D:/work/brief.md' },
      { kind: 'tool', id: 't5', tool: 'mcp__claude_ai_Gmail__search_threads', act: 'other', target: '', text: 'mcp__claude_ai_Gmail__search_threads' },
    ] }); });
    const head = page.locator('.trail-head').last();
    await expect(head).toBeVisible();
    if ((await head.getAttribute('aria-expanded')) !== 'true') await head.click();
    const trail = page.locator('.trail-steps').last();
    await expect(trail.locator('li.tstep', { hasText: /generate design/i })).toBeVisible();
    await expect(trail.locator('.tstep-app')).toHaveCount(3);
    if (process.env.SHOTS) { await page.waitForTimeout(500); const t = (await trail.boundingBox())!; await page.screenshot({ path: path.join(process.env.SHOTS, 'tags-trail.png'), clip: { x: t.x - 30, y: t.y - 40, width: 600, height: t.height + 50 } }); }
  } finally { await app.close(); }
});
