// Local tools managed by Dispatch: ComfyUI, VoiceStudio, RustXNG, DDGS. Detects an install, starts/stops it and reports status.
const fs = require('fs');
const path = require('path');
const os = require('os');
const { spawn, execFile } = require('child_process');

const home = () => process.env.DISPATCH_HOME || os.homedir();
const settingsFile = () => path.join(home(), '.dispatch', 'tools.json');
function readSettings() { try { return JSON.parse(fs.readFileSync(settingsFile(), 'utf8')); } catch { return {}; } }
function writeSettings(s) { fs.mkdirSync(path.dirname(settingsFile()), { recursive: true }); fs.writeFileSync(settingsFile(), JSON.stringify(s, null, 2)); }

// A ComfyUI root contains ComfyUI/main.py (portable build) or main.py directly (git checkout).
function comfyLayout(root) {
  if (!root) return null;
  if (fs.existsSync(path.join(root, 'ComfyUI', 'main.py'))) {
    const python = path.join(root, 'python_embeded', process.platform === 'win32' ? 'python.exe' : 'bin/python');
    return { root, app: path.join(root, 'ComfyUI'), python: fs.existsSync(python) ? python : 'python', portable: fs.existsSync(python) };
  }
  if (fs.existsSync(path.join(root, 'main.py')) && fs.existsSync(path.join(root, 'comfy'))) {
    const venvPy = process.platform === 'darwin' ? path.join(root, 'venv', 'bin', 'python') : '';
    return { root, app: root, python: venvPy && fs.existsSync(venvPy) ? venvPy : 'python', portable: false };
  }
  return null;
}
const DEFAULT_INSTALL = () => path.join(process.env.LOCALAPPDATA || path.join(os.homedir(), '.local', 'share'), 'Dispatch', 'ComfyUI');
function candidates() {
  const h = os.homedir();
  const drives = process.platform === 'win32' ? ['C:', 'D:', 'E:'] : [''];
  return [
    readSettings().comfyui?.path,
    DEFAULT_INSTALL(),
    ...drives.flatMap(d => [`${d}\\ComfyUI`, `${d}\\ComfyUI_windows_portable`, `${d}\\DevStation\\Apps\\ComfyUI`, `${d}\\AI\\ComfyUI`]),
    path.join(h, 'ComfyUI'), path.join(h, 'ComfyUI_windows_portable'), path.join(h, 'Documents', 'ComfyUI'), path.join(h, 'Desktop', 'ComfyUI_windows_portable'),
  ].filter(Boolean);
}
function comfyConfig() {
  const s = readSettings().comfyui || {};
  const layout = candidates().map(comfyLayout).find(Boolean) || null;
  return { url: s.url || 'http://127.0.0.1:8188', layout, extraArgs: s.args || (process.platform === 'darwin' ? [] : ['--lowvram']) };
}
async function ping(url) {
  try { const r = await fetch(url + '/system_stats', { signal: AbortSignal.timeout(2000) }); return r.ok ? await r.json() : null; } catch { return null; }
}
function countModels(app) {
  const dir = path.join(app, 'models'); let n = 0;
  try { for (const d of fs.readdirSync(dir)) { try { n += fs.readdirSync(path.join(dir, d)).filter(f => /\.(safetensors|ckpt|pt|pth|bin|gguf|onnx)$/i.test(f)).length; } catch {} } } catch {}
  return n;
}
let child = null;
async function comfyStatus() {
  const cfg = comfyConfig();
  const stats = await ping(cfg.url);
  const version = stats?.system?.comfyui_version || (() => { try { return /__version__\s*=\s*"([^"]+)"/.exec(fs.readFileSync(path.join(cfg.layout.app, 'comfyui_version.py'), 'utf8'))[1]; } catch { return ''; } })();
  return {
    id: 'comfyui', name: 'ComfyUI', installed: !!cfg.layout || !!stats, running: !!stats, url: cfg.url,
    path: cfg.layout?.root || '', version, models: cfg.layout ? countModels(cfg.layout.app) : 0,
    gpu: stats?.devices?.[0]?.name || '', startedByDispatch: !!child,
  };
}
// detached: started by an agent's MCP server, so it must outlive that process.
function comfyStart({ detached = false } = {}) {
  const cfg = comfyConfig();
  if (!cfg.layout) throw new Error('ComfyUI is not installed.');
  const { root, app, python, portable } = cfg.layout;
  const cache = path.join(root, 'cache');
  const env = { ...process.env, HF_HOME: path.join(cache, 'huggingface'), TORCH_HOME: path.join(cache, 'torch'), PYTHONNOUSERSITE: '1' };
  const port = new URL(cfg.url).port || '8188';
  const args = ['-s', path.join(app, 'main.py'), ...(portable ? ['--windows-standalone-build'] : []), '--port', port, ...cfg.extraArgs];
  if (detached) { spawn(python, args, { cwd: root, env, detached: true, windowsHide: true, stdio: 'ignore' }).unref(); return true; }
  child = spawn(python, args, { cwd: root, env, detached: false, windowsHide: true, stdio: 'ignore' });
  child.on('exit', () => { child = null; });
  return true;
}
function comfyStop() {
  if (child) { child.kill(); child = null; return true; }
  const cfg = comfyConfig();
  if (!cfg.layout) return false;
  if (process.platform === 'darwin') {
    execFile('pkill', ['-f', path.join(cfg.layout.app, 'main.py')]);
    return true;
  }
  if (process.platform !== 'win32') return false;
  // Same rule as the portable build's Durdur.ps1: only python.exe from this install running main.py.
  const py = cfg.layout.python.replace(/'/g, "''");
  execFile('powershell.exe', ['-NoProfile', '-Command', `Get-CimInstance Win32_Process -Filter "Name = 'python.exe'" | Where-Object { $_.ExecutablePath -eq '${py}' -and $_.CommandLine -like '*main.py*' } | ForEach-Object { Stop-Process -Id $_.ProcessId }`], { windowsHide: true });
  return true;
}
function setComfyPath(p) { if (!comfyLayout(p)) throw new Error('This folder does not contain ComfyUI (main.py not found).'); const s = readSettings(); s.comfyui = { ...(s.comfyui || {}), path: p }; writeSettings(s); }
const bq = s => String(s).replace(/'/g, "'\\''");
// One-click install: the official Windows portable build, downloaded and unpacked by Windows tar (bsdtar reads .7z).
function installScript(target = DEFAULT_INSTALL()) {
  if (process.platform === 'darwin') {
    return [
      `set -euo pipefail`,
      `dst='${bq(target)}'`,
      `if [ -f "$dst/main.py" ]; then echo "Updating existing ComfyUI in $dst..."; git -C "$dst" pull; else echo "Cloning ComfyUI into $dst..."; mkdir -p "$(dirname "$dst")"; git clone --depth 1 https://github.com/comfyanonymous/ComfyUI.git "$dst"; fi`,
      `py=""`,
      `for p in /opt/homebrew/bin/python3.12 /opt/homebrew/bin/python3.11 /opt/homebrew/bin/python3 /usr/local/bin/python3.12 /usr/local/bin/python3.11 /usr/local/bin/python3 python3.12 python3.11 python3; do if command -v "$p" >/dev/null 2>&1; then py="$p"; break; fi; done`,
      `if [ -z "$py" ]; then echo "Python 3 is required (e.g. brew install python@3.12)."; exit 1; fi`,
      `echo "Creating venv with $py..."`,
      `"$py" -m venv "$dst/venv"`,
      `echo "Installing PyTorch and ComfyUI dependencies..."`,
      `"$dst/venv/bin/python" -m pip install -U pip`,
      `"$dst/venv/bin/python" -m pip install torch torchvision torchaudio`,
      `"$dst/venv/bin/python" -m pip install -r "$dst/requirements.txt"`,
      `echo "ComfyUI installed to $dst"`,
    ].join('; ');
  }
  return [
    `$ErrorActionPreference='Stop'; $dst='${target.replace(/'/g, "''")}'; New-Item -ItemType Directory -Force $dst | Out-Null`,
    `$rel=Invoke-RestMethod https://api.github.com/repos/comfyanonymous/ComfyUI/releases/latest`,
    `$asset=$rel.assets | Where-Object name -match 'windows_portable_nvidia\\.7z$' | Select-Object -First 1`,
    `Write-Host "Downloading $($asset.name) ($([math]::Round($asset.size/1GB,2)) GB)..."; $file=Join-Path $env:TEMP $asset.name`,
    `Invoke-WebRequest $asset.browser_download_url -OutFile $file`,
    // Windows' own bsdtar (reads .7z); a GNU tar from Git on PATH would read "C:" as a remote host.
    `Write-Host 'Unpacking...'; & (Join-Path $env:SystemRoot 'System32\\tar.exe') -xf $file -C $dst; if ($LASTEXITCODE -ne 0) { throw 'Unpacking failed.' }; Remove-Item $file`,
    `$inner=Get-ChildItem $dst -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'ComfyUI\\main.py') } | Select-Object -First 1`,
    `if ($inner) { Get-ChildItem $inner.FullName -Force | Move-Item -Destination $dst -Force; Remove-Item $inner.FullName -Recurse -Force }`,
    `Write-Host 'ComfyUI installed to' $dst`,
  ].join('; ');
}
// Search tools Dispatch installs into its own folder (not the user's PATH).
const TOOLS_HOME = () => path.join(process.env.LOCALAPPDATA || path.join(os.homedir(), '.local', 'share'), 'Dispatch');
const binDirs = () => [path.join(TOOLS_HOME(), 'bin'), path.join(TOOLS_HOME(), 'ddgs', process.platform === 'win32' ? 'Scripts' : 'bin')];
const q = s => s.replace(/'/g, "''");
const TOOL_INSTALL = {
  // Official release binary, checked against its SHA-256 sidecar.
  rustxng: () => process.platform === 'darwin'
    ? "set -euo pipefail; echo 'RustXNG has no macOS build yet.'; exit 1"
    : [
    `$ErrorActionPreference='Stop'; $bin='${q(path.join(TOOLS_HOME(), 'bin'))}'; New-Item -ItemType Directory -Force $bin | Out-Null`,
    `$rel=Invoke-RestMethod https://api.github.com/repos/sahenjp/RustXNG/releases/latest`,
    `$a=$rel.assets | Where-Object name -match 'x86_64-pc-windows-msvc\\.exe$' | Select-Object -First 1; $s=$rel.assets | Where-Object name -eq ($a.name + '.sha256')`,
    `Write-Host "Downloading RustXNG $($rel.tag_name)..."; $f=Join-Path $bin 'rustxng.download'; Invoke-WebRequest $a.browser_download_url -OutFile $f`,
    `$want=((Invoke-RestMethod $s.browser_download_url) -split '\\s+')[0].ToLower(); $got=(Get-FileHash $f -Algorithm SHA256).Hash.ToLower()`,
    `if ($want -ne $got) { Remove-Item $f; throw 'Checksum mismatch, download removed.' }`,
    `Move-Item $f (Join-Path $bin 'rustxng.exe') -Force; Write-Host 'RustXNG installed, checksum verified.'`,
  ].join('; '),
  // Private virtual environment so the user's Python stays untouched.
  ddgs: () => process.platform === 'darwin'
    ? [
      `set -euo pipefail`,
      `venv='${bq(path.join(TOOLS_HOME(), 'ddgs'))}'`,
      `echo 'Creating environment...'`,
      `python3 -m venv "$venv"`,
      `"$venv/bin/python" -m pip install -U 'ddgs[mcp]'`,
      `echo 'DDGS installed.'`,
    ].join('; ')
    : [
    `$ErrorActionPreference='Stop'; $venv='${q(path.join(TOOLS_HOME(), 'ddgs'))}'`,
    `$py=(Get-Command py -ErrorAction SilentlyContinue).Source; $pyArgs=@('-3'); if (-not $py) { $py=(Get-Command python -ErrorAction Stop).Source; $pyArgs=@() }`,
    `Write-Host 'Creating environment...'; & $py @pyArgs -m venv $venv`,
    `& (Join-Path $venv 'Scripts\\python.exe') -m pip install -U 'ddgs[mcp]'`,
    `Write-Host 'DDGS installed.'`,
  ].join('; '),
};
// ── VoiceStudio (debpalash/VoiceStudio): voice cloning, speech, voice design, transcription ──
const voiceUrl = () => (readSettings().voicestudio?.url || 'http://127.0.0.1:3900').replace(/\/$/, '');
function onPath(names) {
  for (const dir of (process.env.PATH || '').split(path.delimiter).filter(Boolean)) for (const n of names) { const f = path.join(dir, n); if (fs.existsSync(f)) return f; }
  return null;
}
// The installer puts the app under the user's Programs folder and its CLI on PATH.
function voiceApp() {
  if (process.platform === 'darwin') {
    const exe = [readSettings().voicestudio?.exe, '/Applications/VoiceStudio.app', path.join(os.homedir(), 'Applications', 'VoiceStudio.app')].filter(Boolean).find(f => fs.existsSync(f));
    const cli = onPath(['voicestudio']);
    return exe || cli ? { exe, cli } : null;
  }
  const local = process.env.LOCALAPPDATA || '';
  const exe = [readSettings().voicestudio?.exe, path.join(local, 'Programs', 'VoiceStudio', 'VoiceStudio.exe'), path.join(local, 'Programs', 'voicestudio', 'VoiceStudio.exe'), path.join(local, 'VoiceStudio', 'VoiceStudio.exe')].filter(Boolean).find(f => fs.existsSync(f));
  const cli = onPath(process.platform === 'win32' ? ['voicestudio.exe', 'voicestudio.cmd', 'voicestudio.bat'] : ['voicestudio']);
  return exe || cli ? { exe, cli } : null;
}
async function voiceStatus() {
  let running = false; try { running = (await fetch(voiceUrl() + '/', { signal: AbortSignal.timeout(2000) })).status < 500; } catch {}
  const app = voiceApp();
  return { installed: !!app || running, running, url: voiceUrl(), path: app?.exe || app?.cli || '' };
}
function voiceStart() {
  const app = voiceApp(); if (!app) throw new Error('VoiceStudio is not installed.');
  if (process.platform === 'darwin' && app.exe) {
    spawn('open', ['-a', app.exe], { detached: true, stdio: 'ignore' }).unref();
    return true;
  }
  const [cmd, args] = app.exe ? [app.exe, []] : [app.cli, []];
  spawn(cmd, args, { detached: true, stdio: 'ignore', windowsHide: false, shell: /\.(cmd|bat)$/i.test(cmd) }).unref();
  return true;
}
function setVoiceExe(p) {
  if (process.platform === 'darwin') {
    if (!/\.app\/?$/i.test(p) || !fs.existsSync(p)) throw new Error('Choose VoiceStudio.app.');
    const s = readSettings(); s.voicestudio = { ...(s.voicestudio || {}), exe: p.replace(/\/$/, '') }; writeSettings(s);
    return;
  }
  if (!/\.exe$/i.test(p) || !fs.existsSync(p)) throw new Error('Choose VoiceStudio.exe.'); const s = readSettings(); s.voicestudio = { ...(s.voicestudio || {}), exe: p }; writeSettings(s);
}
// Official installer script: picks the right installer, verifies it and opens the setup wizard.
TOOL_INSTALL.voicestudio = () => process.platform === 'darwin'
  ? [
      `set -euo pipefail`,
      `arch=$(uname -m); if [ "$arch" = "arm64" ]; then arch=arm64; else arch=x64; fi`,
      `echo "Fetching latest VoiceStudio release..."`,
      `tag=$(curl -fsSL https://api.github.com/repos/debpalash/VoiceStudio/releases/latest | /usr/bin/python3 -c "import sys,json; print(json.load(sys.stdin)['tag_name'])")`,
      `ver="\${tag#v}"`,
      `file="VoiceStudio-\${ver}-mac-\${arch}.zip"`,
      `tmp=$(mktemp -d)`,
      `trap 'rm -rf "$tmp"' EXIT`,
      `echo "Downloading $file ($tag)..."`,
      `curl -fsSL -o "$tmp/$file" "https://github.com/debpalash/VoiceStudio/releases/download/\${tag}/\${file}"`,
      `curl -fsSL -o "$tmp/SHA256SUMS.txt" "https://github.com/debpalash/VoiceStudio/releases/download/\${tag}/SHA256SUMS.txt"`,
      `want=$(grep "  \${file}$" "$tmp/SHA256SUMS.txt" | awk '{print $1}' | tr '[:upper:]' '[:lower:]')`,
      `if [ -z "$want" ]; then echo "Checksum entry for $file not found."; exit 1; fi`,
      `got=$(shasum -a 256 "$tmp/$file" | awk '{print $1}' | tr '[:upper:]' '[:lower:]')`,
      `if [ "$want" != "$got" ]; then rm -rf "$tmp"; echo "Checksum mismatch, download removed."; exit 1; fi`,
      `echo "Checksum verified. Installing to ~/Applications..."`,
      `mkdir -p "$HOME/Applications"`,
      `rm -rf "$HOME/Applications/VoiceStudio.app"`,
      `ditto -x -k "$tmp/$file" "$HOME/Applications"`,
      `xattr -dr com.apple.quarantine "$HOME/Applications/VoiceStudio.app" || true`,
      `echo "VoiceStudio installed to $HOME/Applications/VoiceStudio.app. Done."`,
    ].join('; ')
  : `$ErrorActionPreference='Stop'; Write-Host 'Running the official VoiceStudio installer (voicestudio.sh). Finish the setup wizard when it opens.'; irm https://voicestudio.sh/install.ps1 | iex`;

// Voice typing: whisper.cpp engine + large-v3-turbo model (electron/whisper.cjs pins versions and checksums).
TOOL_INSTALL.blender = () => require('./blender.cjs').installScript();
TOOL_INSTALL.whisper =() => require('./whisper.cjs').installScript();

// Uninstall: PowerShell run in the same console as the install. Only removes what Dispatch put there;
// a tool the user installed on their own (ComfyUI elsewhere, Blender, Unreal) keeps its files.
const comfyManaged = () => { const l = comfyConfig().layout; return !!l && path.resolve(l.root).toLowerCase() === path.resolve(DEFAULT_INSTALL()).toLowerCase(); };
function voiceUninstaller() {
  const a = voiceApp(); if (!a?.exe) return null;
  if (process.platform === 'darwin') return a.exe;
  const d = path.dirname(a.exe);
  try { const f = fs.readdirSync(d).find(n => /^(uninstall.*|unins\d*)\.exe$/i.test(n)); return f ? path.join(d, f) : null; } catch { return null; }
}
const removePath = (p, label) => process.platform === 'darwin'
  ? `set -euo pipefail; d='${bq(p)}'; if [ -e "$d" ]; then echo "Removing $d"; rm -rf "$d"; echo '${bq(label)} removed.'; else echo '${bq(label)} was already removed.'; fi`
  : `$ErrorActionPreference='Stop'; $d='${q(p)}'; if (Test-Path $d) { Write-Host 'Removing' $d; Remove-Item $d -Recurse -Force; Write-Host '${label} removed.' } else { Write-Host '${label} was already removed.' }`;
const TOOL_UNINSTALL = {
  rustxng: () => removePath(path.join(binDirs()[0], process.platform === 'win32' ? 'rustxng.exe' : 'rustxng'), 'RustXNG'),
  ddgs: () => removePath(path.join(TOOLS_HOME(), 'ddgs'), 'DDGS'),
  whisper: () => { const w = require('./whisper.cjs'); w.stop(); return (process.platform === 'darwin' ? 'sleep 1; ' : 'Start-Sleep -Seconds 1; ') + removePath(w.HOME(), 'Voice typing'); },
  blender: () => require('./blender.cjs').uninstallScript(),
  comfyui: () => {
    if (!comfyManaged()) throw new Error('This ComfyUI was not installed by Dispatch, so Dispatch leaves its files alone.');
    const root = comfyConfig().layout.root; comfyStop();
    // Give python a moment to exit and release its files.
    return (process.platform === 'darwin' ? 'sleep 3; ' : 'Start-Sleep -Seconds 3; ') + removePath(root, 'ComfyUI');
  },
  voicestudio: () => {
    const u = voiceUninstaller();
    if (process.platform === 'darwin') {
      if (!u) throw new Error('VoiceStudio.app not found.');
      return `set -euo pipefail; echo 'Removing ${bq(u)}...'; rm -rf '${bq(u)}'; echo 'VoiceStudio removed.'`;
    }
    if (!u) throw new Error('VoiceStudio uninstaller not found. Remove it from Windows Settings, Apps.');
    return `$ErrorActionPreference='Stop'; Write-Host 'Running the VoiceStudio uninstaller. Finish it in its window.'; Start-Process -FilePath '${q(u)}' -Wait; Write-Host 'Done.'`;
  },
};
const canUninstall = id => id === 'comfyui' ? comfyManaged() : id === 'voicestudio' ? !!voiceUninstaller() : id in TOOL_UNINSTALL;

// The file that matters for each tool: what the user would start or replace by hand.
function toolFile(id) {
  if (id === 'comfyui') {
    const l = comfyConfig().layout; if (!l) return null;
    const bat = ['run_nvidia_gpu.bat', 'run_cpu.bat'].map(f => path.join(l.root, f)).find(f => fs.existsSync(f));
    return bat || path.join(l.app, 'main.py');
  }
  if (id === 'voicestudio') { const a = voiceApp(); return a?.exe || a?.cli || null; }
  if (id === 'blender') return require('./blender.cjs').exe() || null;
  if (id === 'unreal') return require('./unreal.cjs').config().project || null;
  if (id === 'whisper') { const s = require('./whisper.cjs').status(); return s.model || s.exe || null; }
  const exe = id === 'rustxng' ? path.join(binDirs()[0], process.platform === 'win32' ? 'rustxng.exe' : 'rustxng') : id === 'ddgs' ? path.join(binDirs()[1], process.platform === 'win32' ? 'ddgs.exe' : 'ddgs') : '';
  return exe && fs.existsSync(exe) ? exe : null;
}
module.exports = { TOOL_UNINSTALL, canUninstall, voiceStatus, voiceStart, voiceUrl, setVoiceExe, toolFile, comfyConfig, comfyStatus, comfyStart, comfyStop, setComfyPath, installScript, comfyLayout, readSettings, writeSettings, binDirs, TOOL_INSTALL };
