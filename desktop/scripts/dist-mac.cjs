// Builds the macOS release (Apple Silicon) in one go: npm run dist:mac -> release-mac/Dispatch-<version>-arm64.dmg, .zip and latest-mac.yml
// Needs Xcode's command line tools, Rust (https://rustup.rs), Go, CMake and Node.js (only to build). The app carries no Apple developer
// signature, only an ad-hoc one. --folder stops after Dispatch.app; --whisper only builds the voice engine into resources/bin.
const { execFileSync } = require('node:child_process'), fs = require('node:fs'), os = require('node:os'), path = require('node:path'), crypto = require('node:crypto');
const desktop = path.join(__dirname, '..'), repo = path.join(desktop, '..'), out = path.join(desktop, 'release-mac'), bin = path.join(desktop, 'resources/bin');
const app = path.join(out, 'Dispatch.app'), contents = path.join(app, 'Contents'), res = path.join(contents, 'Resources');
const MIN_OS = '13.0'; // what Go asks for, and the oldest macOS everything inside runs on
const run = (cmd, args, cwd = desktop, env = {}) => execFileSync(cmd, args, { cwd, stdio: 'inherit', env: { ...process.env, MACOSX_DEPLOYMENT_TARGET: MIN_OS, ...env } });
if (process.platform !== 'darwin' || process.arch !== 'arm64') throw new Error('The macOS release is built on an Apple Silicon Mac.');
if (process.argv.includes('--whisper')) { buildWhisper(); process.exit(0); }

// Voice typing: whisper.cpp with Metal, the same tag as the Windows downloads. Its shaders are inside the program; nothing else goes with it.
function buildWhisper() {
  const TAG = 'b5454', tools = ['whisper-server', 'whisper-quantize'], stamp = path.join(bin, 'whisper.version'), licence = path.join(bin, 'LICENSE-whisper.cpp.txt');
  if (tools.every(t => fs.existsSync(path.join(bin, t))) && fs.existsSync(licence) && fs.existsSync(stamp) && fs.readFileSync(stamp, 'utf8') === TAG) return;
  const src = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-whisper-')), build = path.join(src, 'build');
  try {
    run('git', ['clone', '--depth', '1', '--branch', TAG, 'https://github.com/ggml-org/whisper.cpp', src]);
    run('cmake', ['-S', src, '-B', build, '-DCMAKE_BUILD_TYPE=Release', '-DCMAKE_OSX_ARCHITECTURES=arm64', `-DCMAKE_OSX_DEPLOYMENT_TARGET=${MIN_OS}`, '-DGGML_METAL=ON', '-DGGML_METAL_EMBED_LIBRARY=ON', '-DGGML_NATIVE=OFF', '-DGGML_OPENMP=OFF', '-DBUILD_SHARED_LIBS=OFF', '-DWHISPER_BUILD_TESTS=OFF', '-DWHISPER_SDL2=OFF']);
    run('cmake', ['--build', build, '-j', String(Math.max(2, os.cpus().length - 2)), '--target', ...tools]);
    fs.mkdirSync(bin, { recursive: true });
    for (const t of tools) fs.copyFileSync(path.join(build, 'bin', t), path.join(bin, t));
    fs.copyFileSync(path.join(src, 'LICENSE'), licence); fs.writeFileSync(stamp, TAG);
  } finally { fs.rmSync(src, { recursive: true, force: true }); }
}

const version = /^version = "(.+)"/m.exec(fs.readFileSync(path.join(repo, 'native/Cargo.toml'), 'utf8'))[1];
const flags = [`--remap-path-prefix=${repo}=dispatch`, `--remap-path-prefix=${os.homedir()}=home`]; // the builder's own folders stay out of the program
run('npm', ['run', 'build:core']); // the Go CLI (dispatch, myarmy), agent-browser and Bellyflop
buildWhisper();
run('cargo', ['build', '--release'], path.join(repo, 'native'), { CARGO_ENCODED_RUSTFLAGS: flags.join('\x1f') });
run('npx', ['vite', 'build', '--config', 'office.vite.mjs']);
// The other build goes on without a helper it could not get; a release does not.
const helpers = ['dispatch', 'myarmy', 'agent-browser', 'bellyflop', 'whisper-server', 'whisper-quantize'];
const missing = [...helpers.map(h => path.join(bin, h)), path.join(desktop, 'resources/mediaremote/mediaremote-adapter.pl')].filter(f => !fs.existsSync(f));
if (missing.length) throw new Error(`Missing from this build: ${missing.join(', ')}`);

const target = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], { cwd: path.join(repo, 'native'), encoding: 'utf8' })).target_directory;
fs.rmSync(out, { recursive: true, force: true }); fs.mkdirSync(path.join(contents, 'MacOS'), { recursive: true }); fs.mkdirSync(res, { recursive: true });
fs.copyFileSync(path.join(target, 'release/dispatch-native'), path.join(contents, 'MacOS/Dispatch')); fs.chmodSync(path.join(contents, 'MacOS/Dispatch'), 0o755);
const copy = (from, to) => run('ditto', [from, to]); // keeps the links inside a framework and the run bits
// The same resources as on Windows, with the Mac's own voice engine (in bin) and its now-playing adapter.
for (const f of ['builtin-agents', 'local-icons.json', 'market-tools.json']) copy(path.join(repo, 'native/assets', f), path.join(res, 'assets', f));
copy(path.join(repo, 'extension'), path.join(res, 'extension')); copy(bin, path.join(res, 'bin')); copy(path.join(desktop, 'resources/mediaremote'), path.join(res, 'mediaremote')); copy(path.join(desktop, 'dist-office'), path.join(res, 'office'));
copy(path.join(repo, 'LICENSE'), path.join(res, 'LICENSE.txt')); copy(path.join(desktop, 'THIRD_PARTY_LICENSES.md'), path.join(res, 'THIRD_PARTY_LICENSES.md'));
icons();
fs.writeFileSync(path.join(contents, 'Info.plist'), plist()); run('plutil', ['-lint', '-s', path.join(contents, 'Info.plist')]);
// Inside first: --deep does not look for programs among the resources.
for (const h of helpers) run('codesign', ['--force', '-s', '-', path.join(res, 'bin', h)]);
run('codesign', ['--force', '-s', '-', path.join(res, 'mediaremote/MediaRemoteAdapter.framework')]);
run('codesign', ['--force', '--deep', '-s', '-', app]);
run('codesign', ['--verify', '--deep', '--strict', app]);
if (!process.argv.includes('--folder')) pack();

// The app's icon (with the margin macOS icons have around them) and the icon of a .dispatch file.
function icons() {
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-icon-')), set = path.join(work, 'icon.iconset'), full = path.join(work, 'full.png');
  fs.mkdirSync(set);
  execFileSync('sips', ['-z', '824', '824', path.join(desktop, 'build/icon.png'), '--out', full], { stdio: 'ignore' });
  execFileSync('sips', ['-p', '1024', '1024', full], { stdio: 'ignore' });
  for (const s of [16, 32, 128, 256, 512]) for (const k of [1, 2]) execFileSync('sips', ['-z', String(s * k), String(s * k), full, '--out', path.join(set, `icon_${s}x${s}${k === 2 ? '@2x' : ''}.png`)], { stdio: 'ignore' });
  run('iconutil', ['-c', 'icns', set, '-o', path.join(res, 'Dispatch.icns')]);
  copy(path.join(desktop, 'build/pack.icns'), path.join(res, 'pack.icns'));
  fs.rmSync(work, { recursive: true, force: true });
}

function plist() {
  const xml = v => typeof v === 'string' ? `<string>${v.replace(/&/g, '&amp;').replace(/</g, '&lt;')}</string>` : typeof v === 'boolean' ? `<${v}/>` : Array.isArray(v) ? `<array>${v.map(xml).join('')}</array>` : `<dict>${Object.entries(v).map(([k, x]) => `<key>${k}</key>${xml(x)}`).join('\n')}</dict>`;
  return `<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">${xml({
    CFBundleIdentifier: 'com.dispatch.desktop', CFBundleName: 'Dispatch', CFBundleDisplayName: 'Dispatch', CFBundleExecutable: 'Dispatch', CFBundlePackageType: 'APPL',
    CFBundleShortVersionString: version, CFBundleVersion: version, CFBundleInfoDictionaryVersion: '6.0', CFBundleDevelopmentRegion: 'en', CFBundleIconFile: 'Dispatch',
    LSMinimumSystemVersion: MIN_OS, LSApplicationCategoryType: 'public.app-category.developer-tools', NSHighResolutionCapable: true, NSSupportsAutomaticGraphicsSwitching: true,
    NSMicrophoneUsageDescription: 'Dispatch listens while you dictate. The speech is turned into text on this Mac.',
    NSAudioCaptureUsageDescription: 'Dispatch listens to what plays on this Mac to move the music bars.',
    NSAppleEventsUsageDescription: 'Dispatch and its agents control other apps when you ask them to.',
    NSLocalNetworkUsageDescription: 'Dispatch connects to your phone and to your other computers on this network.',
    CFBundleDocumentTypes: [{ CFBundleTypeName: 'Dispatch Pack', CFBundleTypeRole: 'Editor', LSHandlerRank: 'Owner', CFBundleTypeIconFile: 'pack', LSItemContentTypes: ['com.dispatch.pack'] }],
    UTExportedTypeDeclarations: [{ UTTypeIdentifier: 'com.dispatch.pack', UTTypeDescription: 'Dispatch Pack', UTTypeIconFile: 'pack', UTTypeConformsTo: ['public.data'], UTTypeTagSpecification: { 'public.filename-extension': ['dispatch'], 'public.mime-type': 'application/x-dispatch-pack' } }],
  })}</plist>\n`;
}

// The .dmg to install from, the .zip the app updates itself from, and latest-mac.yml that says which one that is.
function pack() {
  const zip = `Dispatch-${version}-arm64.zip`, dmg = `Dispatch-${version}-arm64.dmg`, stage = path.join(out, 'dmg');
  run('ditto', ['-c', '-k', '--sequesterRsrc', '--keepParent', app, path.join(out, zip)]);
  fs.mkdirSync(stage); copy(app, path.join(stage, 'Dispatch.app')); fs.symlinkSync('/Applications', path.join(stage, 'Applications'));
  run('hdiutil', ['create', '-volname', 'Dispatch', '-srcfolder', stage, '-ov', '-format', 'UDZO', path.join(out, dmg)]);
  fs.rmSync(stage, { recursive: true, force: true });
  const bytes = fs.readFileSync(path.join(out, zip)), sha = crypto.createHash('sha512').update(bytes).digest('base64');
  // The optional note of this update, as for Windows: release-notes.md counts only when its first line names this version.
  const [head, ...text] = (() => { try { return fs.readFileSync(path.join(desktop, 'release-notes.md'), 'utf8').split(/\r?\n/); } catch { return ['']; } })();
  const notes = head.replace(/^#\s*/, '').trim() === version ? text.join('\n').trim() : '';
  fs.writeFileSync(path.join(out, 'latest-mac.yml'), `version: ${version}\nfiles:\n  - url: ${zip}\n    sha512: ${sha}\n    size: ${bytes.length}\npath: ${zip}\nsha512: ${sha}\n`
    + (notes ? `releaseNotes: |-\n${notes.split('\n').map(l => l ? `  ${l}` : '').join('\n')}\n` : '') + `releaseDate: '${new Date().toISOString()}'\n`);
}
