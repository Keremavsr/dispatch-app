// Builds the Windows release in one go: npm run dist:native -> release-native/Dispatch Setup <version>.exe
// Needs Rust (https://rustup.rs) next to Node.js and Go. The result is checked by scripts/native-pack.cjs.
const { execSync } = require('node:child_process'), os = require('node:os'), path = require('node:path');
const desktop = path.join(__dirname, '..'), repo = path.join(desktop, '..');
const run = (cmd, cwd, env = {}) => execSync(cmd, { cwd, stdio: 'inherit', env: { ...process.env, ...env } });
// The C runtime goes into the program: not every Windows has it, and without it nothing would open.
// The builder's own folders stay out of the program.
const flags = ['-C', 'target-feature=+crt-static', `--remap-path-prefix=${repo}=dispatch`, `--remap-path-prefix=${os.homedir()}=home`];
run('npm run build:core', desktop);
run('cargo build --release', path.join(repo, 'native'), { CARGO_ENCODED_RUSTFLAGS: flags.join('\x1f') });
run('npm run build', desktop);
run('npx vite build --config office.vite.mjs', desktop);
run('npx electron-builder --win nsis --config native-build.cjs --publish never', desktop);
