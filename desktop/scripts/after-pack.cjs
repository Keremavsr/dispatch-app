// Ensure node-pty's spawn-helper keeps its executable bit inside packaged macOS/Linux bundles.
const fs = require('node:fs');
const path = require('node:path');

function chmodHelpers(dir) {
  let entries = [];
  try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
  for (const e of entries) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) chmodHelpers(p);
    else if (e.isFile() && e.name === 'spawn-helper') {
      try { fs.chmodSync(p, 0o755); } catch {}
    }
  }
}

exports.default = async function afterPack(context) {
  if (context.electronPlatformName === 'win32') return;
  const unpacked = context.electronPlatformName === 'darwin'
    ? path.join(context.appOutDir, `${context.packager.appInfo.productFilename}.app`, 'Contents', 'Resources', 'app.asar.unpacked', 'node_modules', 'node-pty')
    : path.join(context.appOutDir, 'resources', 'app.asar.unpacked', 'node_modules', 'node-pty');
  chmodHelpers(unpacked);
};
