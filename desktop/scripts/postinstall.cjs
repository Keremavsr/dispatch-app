const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

function chmodHelpers(dir) {
  let entries = [];
  try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
  for (const e of entries) {
    const f = path.join(dir, e.name);
    if (e.isDirectory()) chmodHelpers(f);
    else if (e.isFile() && e.name === 'spawn-helper') {
      try { fs.chmodSync(f, 0o755); } catch {}
    }
  }
}
if (process.platform !== 'win32') chmodHelpers(path.join(__dirname, '../node_modules/node-pty'));

const env = { ...process.env, ELECTRON_RUN_AS_NODE: '1' };
const probe = spawnSync(require('electron'), ['-e', "require('node-pty')"], { env, stdio: 'inherit' });
if (probe.status === 0) { console.log('node-pty prebuild loaded successfully'); process.exit(0); }
const rebuild = path.join(__dirname, '../node_modules/@electron/rebuild/lib/cli.js');
const result = spawnSync(process.execPath, [rebuild, '-f', '-w', 'node-pty'], { stdio: 'inherit', env: { ...process.env, npm_config_devdir: path.resolve(__dirname, '../.electron-gyp') } });
if (process.platform !== 'win32') chmodHelpers(path.join(__dirname, '../node_modules/node-pty'));
process.exit(result.status ?? 1);
