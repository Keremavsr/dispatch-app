const { spawnSync } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const root = path.resolve(__dirname, '../..');
const dir = path.join(root, 'desktop/resources/bin');
fs.mkdirSync(dir, { recursive: true });
const result = spawnSync('go', ['build', '-o', path.join(dir, process.platform === 'win32' ? 'dispatch.exe' : 'dispatch'), './cmd/dispatch'], { cwd: root, stdio: 'inherit' });
if (result.status === 0) fs.copyFileSync(path.join(dir, process.platform === 'win32' ? 'dispatch.exe' : 'dispatch'), path.join(dir, process.platform === 'win32' ? 'myarmy.exe' : 'myarmy'));
if (result.status === 0) fetchAgentBrowser();
if (result.status === 0) buildMediaRemote();
if (result.status === 0) buildBellyflop();
process.exit(result.status ?? 1);

// Browser automation CLI for agents (vercel-labs/agent-browser, Apache-2.0), shipped next to dispatch.exe.
// Pinned so every build ships the same binary; bump AGENT_BROWSER to update.
function fetchAgentBrowser() {
  const AGENT_BROWSER = 'v0.45.0';
  const asset = { win32: 'agent-browser-win32-x64.exe', darwin: `agent-browser-darwin-${process.arch === 'arm64' ? 'arm64' : 'x64'}`, linux: `agent-browser-linux-${process.arch === 'arm64' ? 'arm64' : 'x64'}` }[process.platform];
  const out = path.join(dir, process.platform === 'win32' ? 'agent-browser.exe' : 'agent-browser');
  const stamp = path.join(dir, 'agent-browser.version');
  if (!asset || (fs.existsSync(out) && fs.existsSync(stamp) && fs.readFileSync(stamp, 'utf8').trim() === AGENT_BROWSER)) return;
  const url = `https://github.com/vercel-labs/agent-browser/releases/download/${AGENT_BROWSER}/${asset}`;
  console.log(`Downloading agent-browser ${AGENT_BROWSER}...`);
  const dl = spawnSync('curl', ['-fsSL', '-o', out, url], { stdio: 'inherit' });
  if (dl.status !== 0) { console.warn('agent-browser download failed; the build goes on without it.'); try { fs.rmSync(out, { force: true }); } catch {} return; }
  if (process.platform !== 'win32') fs.chmodSync(out, 0o755);
  fs.writeFileSync(stamp, AGENT_BROWSER);
}

// macOS now playing (any app, browsers included): ungive/mediaremote-adapter (BSD-3-Clause), pinned. Apple limits the
// MediaRemote framework to its own binaries since macOS 15.4; the adapter runs through /usr/bin/perl, which may use it.
// Built from source with cmake (Xcode command line tools) into resources/mediaremote; electron-builder ships it on mac.
function buildMediaRemote() {
  if (process.platform !== 'darwin') return;
  const TAG = 'v0.9.1';
  const out = path.join(root, 'desktop/resources/mediaremote');
  const stamp = path.join(out, 'version');
  if (fs.existsSync(path.join(out, 'MediaRemoteAdapter.framework')) && fs.existsSync(stamp) && fs.readFileSync(stamp, 'utf8').trim() === TAG) return;
  const work = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'mediaremote-'));
  const run = (cmd, args) => spawnSync(cmd, args, { stdio: 'inherit' }).status === 0;
  console.log(`Building mediaremote-adapter ${TAG}...`);
  const ok = run('git', ['clone', '-q', '--depth', '1', '--branch', TAG, 'https://github.com/ungive/mediaremote-adapter.git', path.join(work, 'src')])
    && run('cmake', ['-S', path.join(work, 'src'), '-B', path.join(work, 'build'), '-DCMAKE_BUILD_TYPE=Release', '-DCMAKE_OSX_ARCHITECTURES=arm64'])
    && run('cmake', ['--build', path.join(work, 'build'), '--target', 'MediaRemoteAdapter', '-j', '8']);
  if (!ok) { console.warn('mediaremote-adapter build failed; macOS now playing falls back to Spotify and Apple Music.'); return; }
  fs.rmSync(out, { recursive: true, force: true }); fs.mkdirSync(out, { recursive: true });
  fs.cpSync(path.join(work, 'build', 'MediaRemoteAdapter.framework'), path.join(out, 'MediaRemoteAdapter.framework'), { recursive: true, verbatimSymlinks: true });
  fs.copyFileSync(path.join(work, 'src', 'bin', 'mediaremote-adapter.pl'), path.join(out, 'mediaremote-adapter.pl'));
  fs.copyFileSync(path.join(work, 'src', 'LICENSE'), path.join(out, 'LICENSE'));
  fs.writeFileSync(stamp, TAG);
  fs.rmSync(work, { recursive: true, force: true });
}

// Bellyflop (tools/bellyflop): computer use for agents, a small Rust MCP server shipped next to dispatch.exe.
// Windows only for now; without cargo the build goes on and the tool shows as not in this build.
function buildBellyflop() {
  if (process.platform !== 'win32') return;
  const src = path.join(root, 'tools/bellyflop');
  const r = spawnSync('cargo', ['build', '--release', '--manifest-path', path.join(src, 'Cargo.toml')], { stdio: 'inherit' });
  if (r.status !== 0) { console.warn('Bellyflop build failed (is Rust installed?); the build goes on without it.'); return; }
  fs.copyFileSync(path.join(src, 'target/release/bellyflop.exe'), path.join(dir, 'bellyflop.exe'));
  // the bundled version, so the app only downloads a Bellyflop release that is newer than this one
  fs.writeFileSync(path.join(dir, 'bellyflop.version'), /^version\s*=\s*"([^"]+)"/m.exec(fs.readFileSync(path.join(src, 'Cargo.toml'), 'utf8'))?.[1] || '0.0.0');
}
