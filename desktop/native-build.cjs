// Builds Dispatch 0.2+ for Windows: the window is the Rust program (native/), the old core runs behind it.
// npm run dist:native does every step (scripts/dist-native.cjs). macOS and `npm run dist` keep building the Electron app.
const fs = require('fs'), path = require('path');
const pkg = require('./package.json'), version = /^version = "(.+)"/m.exec(fs.readFileSync(path.join(__dirname, '../native/Cargo.toml'), 'utf8'))[1];
// The optional note of this update: release-notes.md counts only when its first line names this version.
// The app shows it twice: before the update is installed, and later under the notes button next to the version.
const [head, ...text] = (() => { try { return fs.readFileSync(path.join(__dirname, 'release-notes.md'), 'utf8').split(/\r?\n/); } catch { return ['']; } })();
const notes = head.replace(/^#\s*/, '').trim() === version ? text.join('\n').trim() : '';
if (!fs.existsSync(path.join(__dirname, 'dist-office/office.html'))) throw new Error('Build the office first: npx vite build --config office.vite.mjs');
module.exports = {
  ...pkg.build,
  extraMetadata: { version, main: 'native/host.cjs' },
  files: [...pkg.build.files, { from: '../native/bridge', to: 'native' }],
  extraResources: [...pkg.build.extraResources, { from: 'dist-office', to: 'office' }],
  afterPack: 'scripts/native-pack.cjs',
  directories: { ...pkg.build.directories, output: 'release-native' },
  win: { ...pkg.build.win, target: ['nsis'] },
  ...(notes ? { releaseInfo: { releaseNotes: notes } } : {}),
};
