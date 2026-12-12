import { test, expect, _electron as electron } from '@playwright/test';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';

// Screenshots go to SHOTS when it is set (a review folder), else e2e/screens.
const SHOTS = process.env.SECOND_BRAIN_SHOTS || path.resolve('e2e/screens');
// The themes fade pages and rows in; a screenshot waits until that is over.
const settle = async (page: import('@playwright/test').Page) => { await page.waitForTimeout(900); };
const put = (root: string, rel: string, text: string) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); };

// Made-up sentences, different for every note, so the audit finds only the pair planted below.
const POOL = 'river lamp orbit cedar quartz meadow ladder copper violet harbor puzzle ember tundra falcon mosaic lantern basil glacier compass thistle saffron prism walnut beacon canyon velvet marble cobalt willow sparrow'.split(' ');
const words = (seed: string) => { let h = 7; for (const c of seed) h = (h * 31 + c.charCodeAt(0)) >>> 0; return Array.from({ length: 9 }, (_, k) => POOL[(h >>> (k % 16)) % POOL.length + 0] + (k % 3 ? '' : String((h >> k) & 7))).join(' ') + '.'; };

// A made-up vault: main notes, five projects, lessons, tasks, people, observations, an archive, links between notes.
function seed(vault: string) {
  put(vault, 'Ana/Core.md', '---\nkind: core\nsummary: Who the user is and how they work\npinned: true\n---\n# Core\n\n- Writes short, plain sentences\n- Decides fast, asks once\n\nSee [[Kurallar]] and `knowledge/dersler/onbellek.md`.\n');
  put(vault, 'Ana/Kurallar.md', '---\nkind: rules\n---\n# Kurallar\n\n- Keep answers short\n- Tests before "done" [kapsam: demo]\n- Release notes in English [kapsam: atlas]\n');
  put(vault, 'Ana/Last-Session.md', '# Last-Session\n\n## 2026-12-11 18:20 · vault panel · a1b2c3d4\n**Karar:** map in 2D\n**Açık:** screenshots\n');
  put(vault, 'Ana/Threads.md', '# Threads\n\n## Active\n\n### Second brain panel\nStarted 2026-12-10.\n');
  const projects = { demo: 14, atlas: 11, kumru: 9, 'Deniz Feneri': 8, orbit: 6 };
  for (const [p, n] of Object.entries(projects)) {
    put(vault, `projeler/${p}/Core.md`, `---\nkind: core\nsummary: What ${p} is\n---\n# ${p}\n\nThe ${p} project. Decisions in [[${p}-karar-1]].\n`);
    put(vault, `projeler/${p}/Kurallar.md`, `# ${p} rules\n\n- Small commits\n- One feature per branch\n`);
    for (let i = 1; i <= n; i++) {
      const kind = ['decision', 'gotcha', 'preference', 'tool', 'fact'][i % 5];
      const link = i > 1 ? `Builds on [[${p}-karar-${i - 1}]].` : '';
      put(vault, `projeler/${p}/${p}-karar-${i}.md`, `---\nkind: ${kind}\nsummary: ${p} ${kind} number ${i}\n${i === 3 ? 'pinned: true\n' : ''}${i === 4 ? 'review_at: 2026-01-15\n' : ''}---\n# ${p} ${kind} ${i}\n\n${words(p + i)} ${link}\n`);
    }
  }
  put(vault, 'knowledge/dersler/onbellek.md', '---\nkind: lesson\nsummary: Clear the build cache when a type error makes no sense\nproject: atlas\npinned: true\n---\n# Cache lesson\n\nA stale cache gave a false type error twice.\n');
  put(vault, 'knowledge/dersler/kucuk-commit.md', '---\nkind: lesson\nsummary: Small commits make reverts painless\nproject: kumru\n---\n# Small commits\n\nOne change per commit.\n');
  put(vault, 'knowledge/kaliplar/onay-kuyrugu.md', '---\nkind: pattern\nsummary: Ask once, then finish without stopping\n---\n# Ask once\n\nQuestions go in one block before the work.\n');
  const dup = 'paket yöneticisi pnpm kullanılır lockfile bozulmasın derleme hızlı kalır önbellek temiz tutulur workspace';
  put(vault, 'knowledge/kavramlar/pnpm.md', `# pnpm\n\n${dup}\n`);
  put(vault, 'knowledge/kavramlar/pnpm-notlari.md', `# pnpm notes\n\n${dup} again\n`);
  for (let d = 1; d <= 6; d++) put(vault, `daily/2026-12-0${d}.md`, `---\nkind: daily\ndate: 2026-12-0${d}\n---\n# 2026-12-0${d}\n\n## 10:00 · demo\nWork on day ${d}.\n`);
  put(vault, 'gorevler/panel-ekran.md', '---\n{"id": "panel-ekran", "title": "Panel screenshots", "kind": "task", "status": "active", "created_at": "2026-11-01T10:00:00.000Z", "project": "demo"}\n---\n# Panel screenshots\n');
  put(vault, 'kisiler/ornek-kisi.md', '---\nkind: person\nvisibility: private\nsummary: A made-up contact\n---\n# Example person\n\nNever shown to any session.\n');
  put(vault, 'gozlemler/o-1.md', '---\nkind: inference\nvalidity: current\n---\n# Prefers one finished result over options\n');
  put(vault, 'Arsiv/projeler/demo/eski-plan.md', '# Old plan\n\nReplaced in December.\n');
}

test('second brain: notes, note view, archive, map, session start, audit', async () => {
  const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-sb-'));
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-sbhome-'));
  const vault = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-sbvault-'));
  seed(vault);
  fs.mkdirSync(path.join(home, '.dispatch'), { recursive: true });
  fs.writeFileSync(path.join(home, '.dispatch', 'memory-global.json'), JSON.stringify({ vaultEnabled: true, vaultPath: vault }));
  fs.mkdirSync(path.join(workspace, '.dispatch'), { recursive: true });
  fs.writeFileSync(path.join(workspace, '.dispatch', 'memory-project.json'), JSON.stringify({ vaultProject: 'demo' }));
  fs.mkdirSync(SHOTS, { recursive: true });
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: workspace, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home } });
  try {
    const page = await app.firstWindow();
    await page.setViewportSize({ width: 1500, height: 920 }).catch(() => {});
    await page.getByRole('button', { name: 'Brain' }).click();
    await page.getByRole('tab', { name: 'Second brain', exact: true }).click();
    await expect(page.getByRole('heading', { name: 'Second brain' })).toBeVisible();

    // Notes: list, filters, note view with its properties
    await expect(page.getByRole('button', { name: /Who the user is/ })).toBeVisible();
    await page.getByRole('button', { name: /^demo decision 5 / }).click();
    await expect(page.getByRole('region', { name: /Note projeler\/demo\/demo-karar-5\.md/ })).toBeVisible();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '1-notlar.png') });

    // A [[wikilink]] in the preview opens the note it names
    await page.getByRole('region', { name: /Note projeler\/demo\/demo-karar-5\.md/ }).getByRole('button', { name: 'demo-karar-4', exact: true }).click();
    await expect(page.getByRole('region', { name: /Note projeler\/demo\/demo-karar-4\.md/ })).toBeVisible();
    await page.getByRole('button', { name: /^demo decision 5 / }).click();
    await expect(page.getByRole('region', { name: /Note projeler\/demo\/demo-karar-5\.md/ })).toBeVisible();

    // Pin through the form, saved against the sha256
    await page.getByLabel('Summary').fill('demo decision five, kept');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect.poll(() => fs.readFileSync(path.join(vault, 'projeler', 'demo', 'demo-karar-5.md'), 'utf8')).toContain('summary: "demo decision five, kept"');

    // A change on disk after opening: the panel refuses to overwrite it
    await page.getByRole('button', { name: /^demo gotcha 1 / }).click();
    await page.getByRole('tab', { name: 'Edit' }).click();
    fs.appendFileSync(path.join(vault, 'projeler', 'demo', 'demo-karar-1.md'), '\nAdded in another editor.\n');
    await page.getByLabel('Note text').fill('# demo gotcha 1\n\nMy version.\n');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.getByRole('alert')).toContainText('changed on disk');
    expect(fs.readFileSync(path.join(vault, 'projeler', 'demo', 'demo-karar-1.md'), 'utf8')).toContain('Added in another editor.');
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '2-cakisma.png') });
    await page.getByRole('button', { name: 'Reload the note' }).click();

    // Bulk: select two notes, archive them, then restore one from the archive folder
    await page.getByLabel('Select demo tool 3').check();
    await page.getByLabel('Select demo fact 4').check();
    await expect(page.getByRole('toolbar', { name: 'Selected notes' })).toBeVisible();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '3-toplu-secim.png') });
    await page.getByRole('toolbar', { name: 'Selected notes' }).getByRole('button', { name: 'Archive' }).click();
    await expect.poll(() => fs.existsSync(path.join(vault, 'Arsiv', 'projeler', 'demo', 'demo-karar-3.md'))).toBe(true);
    expect(fs.existsSync(path.join(vault, 'projeler', 'demo', 'demo-karar-3.md'))).toBe(false);
    await page.getByLabel('Show archived').check();
    await page.getByLabel('Select demo tool 3').check();
    await page.getByRole('toolbar', { name: 'Selected notes' }).getByRole('button', { name: 'Restore' }).click();
    await expect.poll(() => fs.existsSync(path.join(vault, 'projeler', 'demo', 'demo-karar-3.md'))).toBe(true);

    // Share as a lesson and make private from the note view
    await page.getByRole('button', { name: /^atlas preference 2 / }).click();
    await page.getByRole('toolbar', { name: 'Note actions' }).getByRole('button', { name: 'Share as lesson' }).click();
    await expect.poll(() => fs.readFileSync(path.join(vault, 'projeler', 'atlas', 'atlas-karar-2.md'), 'utf8')).toContain('kind: lesson');

    // Map
    await page.getByRole('tab', { name: 'Map' }).click();
    await expect(page.locator('canvas.brn-canvas')).toBeVisible();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '4-harita.png') });
    await page.getByRole('group', { name: 'Show one group' }).getByRole('button', { name: /^demo/ }).click();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '5-harita-demo.png') });

    // Quick note: the heading button opens the inbox with the box focused; the note lands in today's daily file
    await page.getByRole('button', { name: 'Quick note', exact: true }).click();
    await expect(page.getByLabel('Quick note', { exact: true })).toBeFocused();
    await page.getByLabel('Quick note', { exact: true }).fill('Look at the map colours in the light theme');
    await page.getByRole('button', { name: 'Add', exact: true }).click();
    await expect(page.getByRole('cell', { name: 'Look at the map colours in the light theme' })).toBeVisible();
    const today = fs.readdirSync(path.join(vault, 'daily')).map(f => fs.readFileSync(path.join(vault, 'daily', f), 'utf8')).join('\n');
    expect(today).toContain('Look at the map colours in the light theme');
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '6-gelen-kutusu.png') });

    // Sync and hooks: settings only (installing hooks would touch the real user folder)
    await page.getByRole('tab', { name: 'Sync' }).click();
    await expect(page.getByText('Sync between computers')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Sync now' })).toBeDisabled();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '7-senkron.png') });

    // Session start of the mapped project
    await page.getByRole('tab', { name: 'Session start' }).click();
    await expect(page.getByRole('cell', { name: 'projeler/demo/Core.md' })).toBeVisible();
    await expect(page.locator('.brn-start')).toContainText('Lessons from other projects');
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '8-oturum-basi.png') });

    // Audit
    await page.getByRole('tab', { name: 'Audit' }).click();
    await expect(page.getByRole('button', { name: 'knowledge/kavramlar/pnpm.md' }).first()).toBeVisible();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '9-denetim.png') });
    const pairs = await page.getByRole('button', { name: 'Keep both' }).count();
    await page.getByRole('button', { name: 'Keep both' }).first().click();
    await expect(page.getByRole('button', { name: 'Keep both' })).toHaveCount(pairs - 1);
  } finally {
    await app.close();
    for (const d of [workspace, home, vault]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
  }
});

test('second brain: vault mode off says so and links to settings', async () => {
  const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-sb-'));
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-sbhome-'));
  const app = await electron.launch({ args: [path.resolve('electron/main.cjs'), '--demo'], cwd: workspace, env: { ...process.env, HOME: home, DISPATCH_TEST_HOME: home, DISPATCH_HOME: home } });
  try {
    const page = await app.firstWindow();
    await page.getByRole('button', { name: 'Brain' }).click();
    await page.getByRole('tab', { name: 'Second brain', exact: true }).click();
    await expect(page.getByText('Vault mode is off.')).toBeVisible();
    await settle(page);
    await page.screenshot({ path: path.join(SHOTS, '10-kasa-kapali.png') });
    await page.getByRole('button', { name: 'Open Settings › Vault' }).click();
    await expect(page.getByText('Use one vault for every project')).toBeVisible();
  } finally {
    await app.close();
    for (const d of [workspace, home]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
  }
});
