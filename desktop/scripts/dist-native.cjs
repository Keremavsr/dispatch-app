// Builds the Windows release in one go: npm run dist:native -> release-native/Dispatch Setup <version>.exe
// Needs Rust (https://rustup.rs), Go and Node.js (only to build: the 3D scenes and the installer). What is installed is the Rust program
// with the core inside it, the Go CLI and the helper programs; no Node.js, no Electron.
const { execSync, execFileSync } = require('node:child_process'), fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const desktop = path.join(__dirname, '..'), repo = path.join(desktop, '..'), out = path.join(desktop, 'release-native'), app = path.join(out, 'win-unpacked'), res = path.join(app, 'resources');
const run = (cmd, cwd, env = {}) => execSync(cmd, { cwd, stdio: 'inherit', env: { ...process.env, ...env } });
const only = process.argv.includes('--folder'); // the folder without the installer, for a quick look
// The C runtime goes into the program: not every Windows has it, and without it nothing would open.
// The builder's own folders stay out of the program.
const flags = ['-C', 'target-feature=+crt-static', `--remap-path-prefix=${repo}=dispatch`, `--remap-path-prefix=${os.homedir()}=home`];
// A release stops when a helper is missing instead of shipping without it.
run('npm run build:core', desktop, { DISPATCH_REQUIRE_HELPERS: '1' });
for (const name of ['dispatch.exe', 'myarmy.exe', 'agent-browser.exe', 'bellyflop.exe']) {
  const binary = path.join(desktop, 'resources/bin', name);
  if (!fs.existsSync(binary) || !fs.statSync(binary).size) throw new Error('Missing or empty helper: ' + name);
}
run('cargo build --release', path.join(repo, 'native'), { CARGO_ENCODED_RUSTFLAGS: flags.join('\x1f') });
run('npx vite build --config office.vite.mjs', desktop);

const target = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], { cwd: path.join(repo, 'native'), encoding: 'utf8' })).target_directory;
const rust = path.join(target, 'release', 'dispatch-native.exe');
if (fs.readFileSync(rust).includes('vcruntime140')) throw new Error('This window needs the Visual C++ runtime, which many computers do not have.');
const copy = (from, to, filter) => fs.cpSync(from, to, { recursive: true, dereference: true, filter });
fs.rmSync(out, { recursive: true, force: true }); fs.mkdirSync(res, { recursive: true });
fs.copyFileSync(rust, path.join(app, 'Dispatch.exe'));
// What the core reads from disk: the built-in templates (a folder agents may open) and two lists.
for (const f of ['builtin-agents', 'local-icons.json', 'market-tools.json']) copy(path.join(repo, 'native/assets', f), path.join(res, 'assets', f));
copy(path.join(repo, 'extension'), path.join(res, 'extension')); copy(path.join(desktop, 'resources/bin'), path.join(res, 'bin')); copy(path.join(desktop, 'resources/whisper-vulkan'), path.join(res, 'whisper-vulkan')); copy(path.join(desktop, 'dist-office'), path.join(res, 'office'));
fs.copyFileSync(path.join(repo, 'LICENSE'), path.join(res, 'LICENSE.txt')); fs.copyFileSync(path.join(desktop, 'THIRD_PARTY_LICENSES.md'), path.join(res, 'THIRD_PARTY_LICENSES.md'));
// The browser extension for the site's download button (releases/latest/download/dispatch-extension.zip): every release carries it.
fs.mkdirSync(out, { recursive: true });
execFileSync('powershell', ['-NoProfile', '-Command', `Compress-Archive -Path '${path.join(repo, 'extension')}\\*' -DestinationPath '${path.join(out, 'dispatch-extension.zip')}' -Force`], { stdio: 'inherit' });
if (!only) run(`npx electron-builder --win nsis --prepackaged "${app}" --config native-build.cjs --publish never`, desktop);
