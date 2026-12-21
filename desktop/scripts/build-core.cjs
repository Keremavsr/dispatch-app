const { spawnSync } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const root = path.resolve(__dirname, '../..');
const dir = path.join(root, 'desktop/resources/bin');
fs.mkdirSync(dir, { recursive: true });
const result = spawnSync('go', ['build', '-o', path.join(dir, process.platform === 'win32' ? 'dispatch.exe' : 'dispatch'), './cmd/dispatch'], { cwd: root, stdio: 'inherit' });
if (result.status === 0) fs.copyFileSync(path.join(dir, process.platform === 'win32' ? 'dispatch.exe' : 'dispatch'), path.join(dir, process.platform === 'win32' ? 'myarmy.exe' : 'myarmy'));
if (result.status === 0) fetchAgentBrowser();
if (result.status === 0) buildBellyflop();
process.exit(result.status ?? 1);

// Browser automation CLI for agents (vercel-labs/agent-browser, Apache-2.0), shipped next to dispatch.
// Pinned so every build ships the same binary; bump AGENT_BROWSER to update.
function fetchAgentBrowser() {
  const AGENT_BROWSER = 'v0.45.0';
  const asset = process.platform === 'win32' ? 'agent-browser-win32-x64.exe' : process.platform === 'darwin' && process.arch === 'arm64' ? 'agent-browser-darwin-arm64' : null;
  const out = path.join(dir, process.platform === 'win32' ? 'agent-browser.exe' : 'agent-browser');
  const stamp = path.join(dir, 'agent-browser.version');
  if (!asset || (fs.existsSync(out) && fs.existsSync(stamp) && fs.readFileSync(stamp, 'utf8').trim() === AGENT_BROWSER)) return;
  const url = `https://github.com/vercel-labs/agent-browser/releases/download/${AGENT_BROWSER}/${asset}`;
  console.log(`Downloading agent-browser ${AGENT_BROWSER}...`);
  const dl = spawnSync('curl', ['-fsSL', '-o', out, url], { stdio: 'inherit' });
  if (dl.status !== 0) { if (process.env.DISPATCH_REQUIRE_HELPERS === '1') throw new Error('agent-browser download failed: a release must not ship without it.'); console.warn('agent-browser download failed; the build goes on without it.'); try { fs.rmSync(out, { force: true }); } catch {} return; }
  if (process.platform !== 'win32') fs.chmodSync(out, 0o755);
  fs.writeFileSync(stamp, AGENT_BROWSER);
}

// Bellyflop (tools/bellyflop): computer use for agents, a small Rust MCP server shipped next to dispatch.exe.
// Windows and macOS; without cargo the build goes on and the tool shows as not in this build.
function buildBellyflop() {
  if (process.platform !== 'win32' && process.platform !== 'darwin') return;
  const src = path.join(root, 'tools/bellyflop');
  const r = spawnSync('cargo', ['build', '--release', '--manifest-path', path.join(src, 'Cargo.toml')], { cwd: process.platform === 'win32' ? path.join(root, 'native') : root, stdio: 'inherit' });
  if (r.status !== 0 && process.env.DISPATCH_REQUIRE_HELPERS === '1') throw new Error('Bellyflop build failed: a release must not ship without it.');
  if (r.status !== 0) { console.warn('Bellyflop build failed (is Rust installed?); the build goes on without it.'); return; }
  const exe = process.platform === 'win32' ? 'bellyflop.exe' : 'bellyflop';
  fs.copyFileSync(path.join(src, 'target/release', exe), path.join(dir, exe));
  if (process.platform !== 'win32') fs.chmodSync(path.join(dir, exe), 0o755);
  // the bundled version, so the app only downloads a Bellyflop release that is newer than this one
  fs.writeFileSync(path.join(dir, 'bellyflop.version'), /^version\s*=\s*"([^"]+)"/m.exec(fs.readFileSync(path.join(src, 'Cargo.toml'), 'utf8'))?.[1] || '0.0.0');
}
