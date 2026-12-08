import { test, expect, _electron as electron, Page } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';

const zip = require('../electron/zip.cjs');

const launch = (home: string) =>
  electron.launch({
    args: [path.resolve('electron/main.cjs')],
    cwd: home,
    env: {
      ...process.env,
      HOME: home,
      DISPATCH_TEST_HOME: home,
      DISPATCH_HOME: home,
      VITE_DEV_SERVER_URL: '',
    },
  });

async function waitUiReady(page: Page) {
  await expect(page.locator('#boot:not(.done)')).toHaveCount(0, { timeout: 25_000 });
  await expect(page.locator('.boot-overlay')).toHaveCount(0, { timeout: 25_000 });
  await expect(page.locator('.rail')).toBeVisible({ timeout: 15_000 });
  await page.waitForTimeout(350);
}

test('move settings to another computer: export, wrong password, import, setup list', async () => {
  test.setTimeout(120_000);
  const homeA = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-move-a-'));
  const homeB = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-move-b-'));
  const exportZip = path.join(os.tmpdir(), `dispatch-move-test-${Date.now()}.dispatch-settings`);
  const shots = path.resolve('..', '.dispatch', 'outputs', 'boss', 'move');
  fs.mkdirSync(shots, { recursive: true });

  // Pre-populate A's ~/.dispatch and a recent workspace project.
  const dispA = path.join(homeA, '.dispatch');
  const projA = path.join(homeA, 'projects', 'demo');
  fs.mkdirSync(path.join(dispA, 'agents'), { recursive: true });
  fs.writeFileSync(path.join(dispA, 'agents', 'helper.md'), '# Helper\nYou are a helpful test agent.\n');
  fs.writeFileSync(path.join(dispA, 'ui.json'), JSON.stringify({ theme: 'courier' }, null, 2));
  fs.mkdirSync(path.join(projA, '.dispatch'), { recursive: true });
  fs.writeFileSync(path.join(projA, '.dispatch', 'memory-project.json'), JSON.stringify({ notes: ['from A'] }, null, 2));
  fs.writeFileSync(path.join(dispA, 'workspaces.json'), JSON.stringify([projA], null, 2));

  // Prepare B's projects folder with an empty demo folder so import matches it.
  const projectsB = path.join(homeB, 'projects');
  fs.mkdirSync(path.join(projectsB, 'demo'), { recursive: true });

  const serverSecret = 'super-secret-server-pw';
  const a = await launch(homeA);
  let b: Awaited<ReturnType<typeof launch>> | null = null;
  try {
    const pa = await a.firstWindow();
    await pa.setViewportSize({ width: 1280, height: 800 });
    await pa.waitForFunction(() => !!(window as any).army);
    await waitUiReady(pa);

    // Create a server with a password through the app's own IPC so the vault seals it.
    await pa.evaluate(
      (pw) =>
        (window as any).army.servers.save({
          name: 'prod-box',
          host: '10.0.0.5',
          user: 'deploy',
          password: pw,
        }),
      serverSecret,
    );

    // Stub native save dialog on A.
    await a.evaluate(({ dialog }, file) => {
      dialog.showSaveDialog = async () => ({ canceled: false, filePath: file });
    }, exportZip);

    await pa.getByRole('button', { name: 'Settings', exact: true }).first().click();
    await pa.getByRole('button', { name: 'Export settings' }).click();
    const expDlg = pa.getByRole('dialog');
    await expect(expDlg.getByRole('heading', { name: 'Export settings' })).toBeVisible();
    await expDlg.getByLabel('Password', { exact: true }).fill('test-pass-1');
    await expDlg.getByLabel('Password again', { exact: true }).fill('test-pass-1');
    await pa.waitForTimeout(300);
    await pa.screenshot({ path: path.join(shots, '2-export-dialog.png') });
    await expDlg.getByRole('button', { name: 'Export', exact: true }).click();
    await expect(pa.getByRole('dialog').getByRole('heading', { name: 'Settings exported' })).toBeVisible({ timeout: 15_000 });
    await pa.getByRole('dialog').getByRole('button', { name: 'Close', exact: true }).last().click();

    // Verify exported zip contains no plaintext server password in any entry.
    expect(fs.existsSync(exportZip)).toBe(true);
    const entries = zip.read(fs.readFileSync(exportZip));
    const needle = Buffer.from(serverSecret, 'utf8');
    for (const entry of entries) {
      expect(Buffer.from(entry.data).includes(needle)).toBe(false);
    }

    await a.close();
    // Simulate a second computer where A's project folder does not exist on disk.
    fs.rmSync(homeA, { recursive: true, force: true });

    // Launch B (empty ~/.dispatch).
    b = await launch(homeB);
    const pb = await b.firstWindow();
    await pb.setViewportSize({ width: 1280, height: 800 });
    await pb.waitForFunction(() => !!(window as any).army);
    await waitUiReady(pb);

    // Stub native open dialog on B for both file choose and projects folder choose.
    await b.evaluate(
      ({ dialog }, { zipFile, projRoot }) => {
        dialog.showOpenDialog = async (winOrOpts: any, maybeOpts?: any) => {
          const opts = maybeOpts || winOrOpts;
          const props: string[] = opts?.properties || [];
          if (props.includes('openDirectory')) {
            return { canceled: false, filePaths: [projRoot] };
          }
          return { canceled: false, filePaths: [zipFile] };
        };
      },
      { zipFile: exportZip, projRoot: projectsB },
    );

    await pb.getByRole('button', { name: 'Settings', exact: true }).first().click();
    const moveHeading = pb.getByRole('heading', { name: 'Move to another computer' });
    await moveHeading.scrollIntoViewIfNeeded();
    await pb.waitForTimeout(200);
    await pb.screenshot({ path: path.join(shots, '1-settings-section.png') });

    await pb.getByRole('button', { name: 'Import settings' }).click();
    const impDlg = pb.getByRole('dialog');
    await expect(impDlg.getByRole('heading', { name: 'Import settings' })).toBeVisible({ timeout: 10_000 });

    // Wrong password first.
    await impDlg.getByLabel('Password', { exact: true }).fill('wrong-pass');
    await impDlg.getByRole('button', { name: 'Import', exact: true }).click();
    await expect(impDlg.getByText('Wrong password. Nothing was imported.')).toBeVisible({ timeout: 10_000 });
    expect(fs.existsSync(path.join(homeB, '.dispatch', 'servers.json'))).toBe(false);
    await pb.waitForTimeout(200);
    await pb.screenshot({ path: path.join(shots, '3-import-wrong-password.png') });

    // Right password + projects folder.
    await impDlg.getByLabel('Password', { exact: true }).fill('test-pass-1');
    await impDlg.getByRole('button', { name: 'Choose', exact: true }).click();
    await expect(impDlg.getByLabel('Projects folder')).toHaveValue(projectsB);
    await pb.waitForTimeout(200);
    await pb.screenshot({ path: path.join(shots, '4-import-dialog.png') });

    await impDlg.getByRole('button', { name: 'Import', exact: true }).click();
    // Import triggers window.location.reload() and opens the Setup list dialog.
    await expect(pb.getByRole('dialog').getByRole('heading', { name: 'Setup on this computer' })).toBeVisible({ timeout: 25_000 });
    await waitUiReady(pb);
    await expect(pb.getByText('Checking this computer…')).toBeHidden({ timeout: 15_000 });
    await pb.waitForTimeout(200);
    await pb.screenshot({ path: path.join(shots, '5-setup-list.png') });

    // Verify imported files and server secret on B.
    expect(fs.existsSync(path.join(homeB, '.dispatch', 'agents', 'helper.md'))).toBe(true);
    expect(fs.existsSync(path.join(homeB, '.dispatch', 'servers.json'))).toBe(true);
    expect(fs.existsSync(path.join(projectsB, 'demo', '.dispatch', 'memory-project.json'))).toBe(true);
    const bServers = await pb.evaluate(() => (window as any).army.servers.list());
    const prod = bServers.find((s: any) => s.name === 'prod-box');
    expect(prod).toBeTruthy();
    expect(prod.hasPassword).toBe(true);
  } finally {
    await a.close().catch(() => {});
    if (b) await b.close().catch(() => {});
    fs.rmSync(exportZip, { force: true });
  }
});

function git(cwd: string, ...args: string[]) {
  execFileSync('git', args, { cwd, stdio: 'pipe' });
}

function makeBareOrigin(originsDir: string, name: string) {
  const bare = path.join(originsDir, `${name}.git`);
  fs.mkdirSync(bare, { recursive: true });
  git(bare, 'init', '--bare', '-b', 'main');
  const scratch = path.join(originsDir, `_scratch_${name}`);
  fs.mkdirSync(scratch, { recursive: true });
  git(scratch, 'init', '-b', 'main');
  git(scratch, 'config', 'user.email', 'test@example.com');
  git(scratch, 'config', 'user.name', 'Test');
  fs.writeFileSync(path.join(scratch, 'README.md'), `# ${name}\n`);
  git(scratch, 'add', '.');
  git(scratch, 'commit', '-m', 'init');
  git(scratch, 'remote', 'add', 'origin', bare);
  git(scratch, 'push', '-u', 'origin', 'main');
  fs.rmSync(scratch, { recursive: true, force: true });
  return bare;
}

test('move settings: projects to clone, unpushed warning, already-present skip, clone selected', async () => {
  test.setTimeout(120_000);
  const originsDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-origins-'));
  const homeA = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-clone-a-'));
  const homeB = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-clone-b-'));
  const exportZip = path.join(os.tmpdir(), `dispatch-clone-test-${Date.now()}.dispatch-settings`);
  const shots = path.resolve('..', '.dispatch', 'outputs', 'boss', 'move');
  fs.mkdirSync(shots, { recursive: true });

  const origBackend = makeBareOrigin(originsDir, 'lyf-backend');
  const origAdmin = makeBareOrigin(originsDir, 'lyf-admin');
  const origSolo = makeBareOrigin(originsDir, 'solo');

  // Set up A's Kodlar folder with 3 repos (solo has an extra unpushed commit).
  const kodlarA = path.join(homeA, 'Kodlar');
  fs.mkdirSync(path.join(kodlarA, 'lyf'), { recursive: true });
  git(path.join(kodlarA, 'lyf'), 'clone', origBackend, 'lyf-backend');
  git(path.join(kodlarA, 'lyf'), 'clone', origAdmin, 'lyf-admin');
  git(kodlarA, 'clone', origSolo, 'solo');
  const soloA = path.join(kodlarA, 'solo');
  git(soloA, 'config', 'user.email', 'test@example.com');
  git(soloA, 'config', 'user.name', 'Test');
  fs.writeFileSync(path.join(soloA, 'local.txt'), 'unpushed\n');
  git(soloA, 'add', '.');
  git(soloA, 'commit', '-m', 'local unpushed commit');

  fs.mkdirSync(path.join(homeA, '.dispatch'), { recursive: true });
  fs.writeFileSync(path.join(homeA, '.dispatch', 'workspaces.json'), JSON.stringify([path.join(kodlarA, 'lyf', 'lyf-backend'), soloA], null, 2));

  // Set up B's Kodlar folder with lyf-admin already cloned in a different layout & file:// URL.
  const kodlarB = path.join(homeB, 'Kodlar');
  fs.mkdirSync(path.join(kodlarB, 'work'), { recursive: true });
  const adminFileUrl = 'file:///' + origAdmin.replace(/\\/g, '/');
  git(path.join(kodlarB, 'work'), 'clone', adminFileUrl, 'admin-renamed');

  const a = await launch(homeA);
  let b: Awaited<ReturnType<typeof launch>> | null = null;
  try {
    const pa = await a.firstWindow();
    await pa.setViewportSize({ width: 1280, height: 800 });
    await pa.waitForFunction(() => !!(window as any).army);
    await waitUiReady(pa);

    await a.evaluate(
      ({ dialog }, { zipFile, projRoot }) => {
        dialog.showSaveDialog = async () => ({ canceled: false, filePath: zipFile });
        dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [projRoot] });
      },
      { zipFile: exportZip, projRoot: kodlarA },
    );

    await pa.getByRole('button', { name: 'Settings', exact: true }).first().click();
    await pa.getByRole('button', { name: 'Export settings' }).click();
    const expDlg = pa.getByRole('dialog');
    await expect(expDlg.getByRole('heading', { name: 'Export settings' })).toBeVisible();
    await expDlg.getByLabel('Password', { exact: true }).fill('test-pass-1');
    await expDlg.getByLabel('Password again', { exact: true }).fill('test-pass-1');
    if ((await expDlg.getByLabel('Projects folder').inputValue()) !== kodlarA) {
      await expDlg.getByRole('button', { name: 'Choose', exact: true }).click();
    }
    await expect(expDlg.getByLabel('Projects folder')).toHaveValue(kodlarA);
    await expDlg.getByRole('button', { name: 'Export', exact: true }).click();

    // Unpushed commit warning should show solo and switch button to "Export anyway".
    await expect(expDlg.getByText('These have changes that are not on GitHub yet')).toBeVisible({ timeout: 15_000 });
    await expect(expDlg.getByText(/\bsolo\b/)).toBeVisible();
    await expect(expDlg.getByRole('button', { name: 'Export anyway', exact: true })).toBeVisible();
    await pa.waitForTimeout(200);
    await pa.screenshot({ path: path.join(shots, '6-export-repos-warning.png') });

    await expDlg.getByRole('button', { name: 'Export anyway', exact: true }).click();
    await expect(pa.getByRole('dialog').getByRole('heading', { name: 'Settings exported' })).toBeVisible({ timeout: 15_000 });
    await pa.getByRole('dialog').getByRole('button', { name: 'Close', exact: true }).last().click();
    await a.close();

    // Launch B and import with projects folder = kodlarB and Clone projects checked.
    b = await launch(homeB);
    const pb = await b.firstWindow();
    await pb.setViewportSize({ width: 1280, height: 800 });
    await pb.waitForFunction(() => !!(window as any).army);
    await waitUiReady(pb);

    await b.evaluate(
      ({ dialog }, { zipFile, projRoot }) => {
        dialog.showOpenDialog = async (winOrOpts: any, maybeOpts?: any) => {
          const opts = maybeOpts || winOrOpts;
          const props: string[] = opts?.properties || [];
          if (props.includes('openDirectory')) {
            return { canceled: false, filePaths: [projRoot] };
          }
          return { canceled: false, filePaths: [zipFile] };
        };
      },
      { zipFile: exportZip, projRoot: kodlarB },
    );

    await pb.getByRole('button', { name: 'Settings', exact: true }).first().click();
    await pb.getByRole('button', { name: 'Import settings' }).click();
    const impDlg = pb.getByRole('dialog');
    await expect(impDlg.getByRole('heading', { name: 'Import settings' })).toBeVisible({ timeout: 10_000 });
    await expect(impDlg.getByText(/Clone projects \(\d+\)/)).toBeVisible();
    await expect(impDlg.getByLabel('Clone projects')).toBeChecked();
    await impDlg.getByLabel('Password', { exact: true }).fill('test-pass-1');
    await impDlg.getByRole('button', { name: 'Choose', exact: true }).click();
    await expect(impDlg.getByLabel('Projects folder')).toHaveValue(kodlarB);
    await impDlg.getByRole('button', { name: 'Import', exact: true }).click();

    const setupDlg = pb.getByRole('dialog');
    await expect(setupDlg.getByRole('heading', { name: 'Setup on this computer' })).toBeVisible({ timeout: 25_000 });
    await waitUiReady(pb);
    await expect(pb.getByText('Checking this computer…')).toBeHidden({ timeout: 15_000 });
    await expect(setupDlg.getByRole('heading', { name: 'Projects to clone' })).toBeVisible();

    await expect(setupDlg.getByText(/Already at work[\\/]admin-renamed/)).toBeVisible();
    await expect(setupDlg.getByLabel('Clone lyf/lyf-admin')).not.toBeChecked();
    await expect(setupDlg.getByLabel('Clone lyf/lyf-backend')).toBeChecked();
    await expect(setupDlg.getByLabel('Clone solo')).toBeChecked();
    await pb.waitForTimeout(200);
    await pb.screenshot({ path: path.join(shots, '7-setup-clone-list.png') });

    await setupDlg.getByRole('button', { name: 'Clone selected (2)' }).click();
    await expect(setupDlg.getByText('Done', { exact: true })).toHaveCount(2, { timeout: 25_000 });
    await pb.waitForTimeout(200);
    await pb.screenshot({ path: path.join(shots, '8-cloned.png') });

    expect(fs.existsSync(path.join(kodlarB, 'lyf', 'lyf-backend', '.git'))).toBe(true);
    expect(fs.existsSync(path.join(kodlarB, 'solo', '.git'))).toBe(true);
    expect(fs.existsSync(path.join(kodlarB, 'lyf', 'lyf-admin'))).toBe(false);
  } finally {
    await a.close().catch(() => {});
    if (b) await b.close().catch(() => {});
    fs.rmSync(exportZip, { force: true });
    fs.rmSync(originsDir, { recursive: true, force: true });
    fs.rmSync(homeA, { recursive: true, force: true });
    fs.rmSync(homeB, { recursive: true, force: true });
  }
});
