// Builds Dispatch 0.2+ for Windows: the Rust program (native/) with the core inside it. npm run dist:native does every step
// (scripts/dist-native.cjs); electron-builder only makes the NSIS installer out of the finished folder, nothing of Electron goes in.
const fs = require('fs'), path = require('path');
const pkg = require('./package.json'), version = /^version = "(.+)"/m.exec(fs.readFileSync(path.join(__dirname, '../native/Cargo.toml'), 'utf8'))[1];
// The optional note of this update: release-notes.md counts only when its first line names this version.
// The app shows it twice: before the update is installed, and later under the notes button next to the version.
const [head, ...text] = (() => { try { return fs.readFileSync(path.join(__dirname, 'release-notes.md'), 'utf8').split(/\r?\n/); } catch { return ['']; } })();
const notes = head.replace(/^#\s*/, '').trim() === version ? text.join('\n').trim() : '';
// The folder is put together by scripts/dist-native.cjs; this only makes the installer out of it. The name, the id and the
// kind of installer stay what they always were, so every installed Dispatch is updated in place.
module.exports = {
  ...pkg.build, extraMetadata: { version }, electronVersion: '40.0.0', afterPack: undefined, extraResources: undefined, files: [],
  directories: { ...pkg.build.directories, output: 'release-native' },
  win: { ...pkg.build.win, target: ['nsis'] },
  ...(notes ? { releaseInfo: { releaseNotes: notes } } : {}),
};
