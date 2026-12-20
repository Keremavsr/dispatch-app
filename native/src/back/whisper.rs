//! Local speech to text: Whisper (whisper.cpp's whisper-server, large-v3-turbo), its Turkish tuning WhisperTurbo-FP, or Qwen3-ASR-0.6B (llama.cpp's llama-server), one at a time,
//! kept warm while dictation is in use and stopped after a quiet spell. Each is installed under %LOCALAPPDATA%\Dispatch by a pinned, checksummed script. Only the Windows script is kept.
use super::{js::{self, join, trim}, net, small::WS};
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use crate::back::js::Quiet as _;
use std::{io::Read as _, path::Path, process::{Child, Command, Stdio}, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};

struct Model { file: &'static str, sha: &'static str, label: &'static str, mb: u32 }
// GPU: large-v3-turbo (best Turkish). CPU only (no NVIDIA, no usable GPU): small, fast enough to stream on a CPU.
const CUDA: Model = Model { file: "ggml-large-v3-turbo-q5_0.bin", sha: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2", label: "large-v3-turbo", mb: 547 };
const CPU: Model = Model { file: "ggml-small-q5_1.bin", sha: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb", label: "small", mb: 181 };
// The 12.4 build ships cuBLAS; the 11.8 one does not and silently falls back to the CPU. Needs driver 528+.
const BIN_CUDA: (&str, &str, u32) = ("whisper-bin-win-cuda-12.4.0-x64.zip", "afef0b881c500958921c3f5523b50e59ee2ec9b6f5cbd25b324c51ed308a957a", 653);
const BIN_CPU: (&str, &str, u32) = ("whisper-blas-bin-x64.zip", "b1158bd10edf92c9799149a6fc5d3e58da3f495241d6fb3423088130e88ffbf3", 21);
const MODEL_BASE: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";
// Pinned release b5454 (whisper.cpp v1.9.5); hashes from the GitHub release and the Hugging Face LFS pointer.
const RELEASE: &str = "https://github.com/ggml-org/whisper.cpp/releases/download/b5454/";
/// cuda and vulkan (AMD/Intel GPUs) both run the large model; only the CPU build gets the small one.
fn model_for(flavor: &str) -> &'static Model { if flavor == "cpu" { &CPU } else { &CUDA } }

fn base() -> String { if cfg!(target_os = "macos") { return js::home().join("Library").join("Application Support").join("Dispatch").to_string_lossy().into_owned() } join(&std::env::var("LOCALAPPDATA").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| join(&js::home().to_string_lossy(), r".local\share")), "Dispatch") }
pub fn home() -> String { join(&base(), "whisper") }
pub fn qwen_home() -> String { join(&base(), "qwen-asr") }

// Qwen3-ASR: the Vulkan build of llama.cpp runs on any graphics card and falls back to the processor by itself. Pinned files, as above.
const QWEN_BIN: (&str, &str) = ("https://github.com/ggml-org/llama.cpp/releases/download/b13504/llama-b13504-bin-win-vulkan-x64.zip", "f3901a2d52d93a5f22b30925da3c676938cd695b7c7534fba349d97ea161a608");
const QWEN_BASE: &str = "https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/b98bf4381df3b400b929dcaff0dc83b6dafe221b/";
const QWEN_MODEL: (&str, &str, u32) = ("Qwen3-ASR-0.6B-Q8_0.gguf", "05c9e10cecb37f6fc0cac0e786195dba82f12c15021f0b8a09473dbf3b6f090d", 805);
const QWEN_EARS: (&str, &str, u32) = ("mmproj-Qwen3-ASR-0.6B-Q8_0.gguf", "3b5e371a03e7d14bc1b5a66f38ff3c5eec3a99b3f96deb72b3814da9adafb16d", 214);
fn qwen_exe() -> Option<String> { let d = qwen_home(); let exe = join(&join(&d, "bin"), &js::exe("llama-server")); [&exe, &join(&d, QWEN_MODEL.0), &join(&d, QWEN_EARS.0)].iter().all(|f| Path::new(f).exists()).then_some(exe) }
// ── the mac: zsh scripts. Whisper's engine (Metal) comes inside Dispatch; the models are the same pinned files. ──
#[cfg(not(windows))]
const QWEN_MAC: (&str, &str) = ("https://github.com/ggml-org/llama.cpp/releases/download/b13504/llama-b13504-bin-macos-arm64.tar.gz", "70aa1778291e8538a2fbb70ab7a932dcee59a0c060bea39b1ffe02efb0b0bc8b");
#[cfg(not(windows))]
fn sq(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }
/// Downloads url to dir/file unless a file with that hash is there, and checks it.
#[cfg(not(windows))]
fn mac_get(file: &str, url: &str, sha: &str, mb: u32) -> String {
    format!(r#"f="$dir/{file}"; if [ ! -f "$f" ] || [ "$(shasum -a 256 "$f" | cut -d' ' -f1)" != "{sha}" ]; then echo "Downloading {file} ({mb} MB)..."; curl -L --fail -o "$f.download" {u} || {{ echo "Download failed."; exit 1; }}; if [ "$(shasum -a 256 "$f.download" | cut -d' ' -f1)" != "{sha}" ]; then rm -f "$f.download"; echo "Checksum mismatch, download removed."; exit 1; fi; mv -f "$f.download" "$f"; fi"#, u = sq(url))
}
/// The engine that comes with Dispatch, copied next to the models: whisper-server and whisper-quantize built for Metal.
#[cfg(not(windows))]
fn mac_engine(bundled: &str) -> String {
    format!(r#"set -e; dir={}; mkdir -p "$dir/bin"; src={}; if [ ! -x "$src/whisper-server" ]; then echo "Whisper's engine is missing from this Dispatch."; exit 1; fi; cp -f "$src/whisper-server" "$dir/bin/"; [ -x "$src/whisper-quantize" ] && cp -f "$src/whisper-quantize" "$dir/bin/"; echo metal > "$dir/flavor.txt"; echo "Engine ready (Metal, Apple graphics)."; set +e"#, sq(&home()), sq(bundled))
}
/// Whisper on the mac: the bundled engine and the large model (Apple graphics run it fast).
#[cfg(not(windows))]
pub fn install_script(bundled: &str) -> String { [mac_engine(bundled), mac_get(CUDA.file, &format!("{MODEL_BASE}{}", CUDA.file), CUDA.sha, CUDA.mb), "echo 'Voice typing is ready.'".into()].join("; ") }
/// WhisperTurbo-FP on the mac: the bundled engine, the full model made smaller with whisper-quantize.
#[cfg(not(windows))]
pub fn fp_script(bundled: &str) -> String {
    [mac_engine(bundled),
     format!(r#"model="$dir/{0}"; if [ ! -f "$model" ]; then echo "Downloading WhisperTurbo-FP ({3} MB)..."; tmp="$model.download"; curl -L --fail -o "$tmp" {1} || {{ echo "Model download failed."; exit 1; }}; if [ "$(shasum -a 256 "$tmp" | cut -d' ' -f1)" != "{2}" ]; then rm -f "$tmp"; echo "Model checksum mismatch, download removed."; exit 1; fi; echo "Making it smaller (a few seconds)..."; if "$dir/bin/whisper-quantize" "$tmp" "$model.small" q5_0 >/dev/null 2>&1 && [ "$(stat -f%z "$model.small")" -gt 524288000 ]; then mv -f "$model.small" "$model"; rm -f "$tmp"; else rm -f "$model.small"; mv -f "$tmp" "$model"; fi; fi"#, FP.0, sq(FP.1), FP.2, FP.3),
     "echo 'WhisperTurbo-FP is ready.'".into()].join("; ")
}
/// Qwen3-ASR on the mac: llama.cpp's own build for Apple chips (Metal).
#[cfg(not(windows))]
pub fn qwen_script() -> String {
    [format!(r#"dir={}; mkdir -p "$dir""#, sq(&qwen_home())),
     format!(r#"echo "Downloading the engine (18 MB)..."; t="$dir/bin.download.tar.gz"; curl -L --fail -o "$t" {} || {{ echo "Download failed."; exit 1; }}; if [ "$(shasum -a 256 "$t" | cut -d' ' -f1)" != "{}" ]; then rm -f "$t"; echo "Checksum mismatch, download removed."; exit 1; fi"#, sq(QWEN_MAC.0), QWEN_MAC.1),
     r#"rm -rf "$dir/bin"; mkdir -p "$dir/bin"; tar -xzf "$t" -C "$dir/bin" --strip-components 1 || { echo "Unpacking failed."; exit 1; }; rm -f "$t"; xattr -dr com.apple.quarantine "$dir/bin" 2>/dev/null; [ -x "$dir/bin/llama-server" ] || { echo "llama-server is missing from the download."; exit 1; }"#.into(),
     mac_get(QWEN_MODEL.0, &format!("{QWEN_BASE}{}", QWEN_MODEL.0), QWEN_MODEL.1, QWEN_MODEL.2), mac_get(QWEN_EARS.0, &format!("{QWEN_BASE}{}", QWEN_EARS.0), QWEN_EARS.1, QWEN_EARS.2),
     "echo 'Qwen3-ASR is ready.'".into()].join("; ")
}
/// The PowerShell that installs Qwen3-ASR.
#[cfg(windows)]
pub fn qwen_script() -> String {
    let get = |f: &(&str, &str, u32)| format!("$f=Join-Path $dir '{0}'; if (-not ((Test-Path $f) -and ((Get-FileHash $f -Algorithm SHA256).Hash.ToLower() -eq '{1}'))) {{ Write-Host 'Downloading {0} ({2} MB)...'; $tmp=$f + '.download'; curl.exe -L --fail -o $tmp '{QWEN_BASE}{0}'; if ($LASTEXITCODE -ne 0) {{ throw 'Model download failed.' }}; if ((Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower() -ne '{1}') {{ Remove-Item $tmp; throw 'Model checksum mismatch, download removed.' }}; Move-Item $tmp $f -Force }}", f.0, f.1, f.2);
    [
        format!("$ErrorActionPreference='Stop'; $dir='{}'; New-Item -ItemType Directory -Force $dir | Out-Null", qwen_home().replace('\'', "''")),
        format!("Write-Host 'Downloading the engine (31 MB)...'; $zip=Join-Path $dir 'bin.download.zip'; curl.exe -L --fail -o $zip '{}'; if ($LASTEXITCODE -ne 0) {{ throw 'Download failed.' }}", QWEN_BIN.0),
        format!("if ((Get-FileHash $zip -Algorithm SHA256).Hash.ToLower() -ne '{}') {{ Remove-Item $zip; throw 'Checksum mismatch, download removed.' }}", QWEN_BIN.1),
        "$bin=Join-Path $dir 'bin'; if (Test-Path $bin) { Remove-Item $bin -Recurse -Force }; New-Item -ItemType Directory -Force $bin | Out-Null".into(),
        r"& (Join-Path $env:SystemRoot 'System32\tar.exe') -xf $zip -C $bin; if ($LASTEXITCODE -ne 0) { throw 'Unpacking failed.' }; Remove-Item $zip".into(),
        "if (-not (Test-Path (Join-Path $bin 'llama-server.exe'))) { throw 'llama-server.exe is missing from the download.' }".into(), get(&QWEN_MODEL), get(&QWEN_EARS), "Write-Host 'Qwen3-ASR is ready.'".into(),
    ].join("; ")
}
// WhisperTurbo-FP: large-v3-turbo tuned on Turkish (Apache 2.0). It runs on Whisper's own engine and lies next to its model. Published in full
// precision only; whisper-quantize brings it to the size of the standard model in a few seconds, with the same error rate in our test.
const FP: (&str, &str, &str, u32) = ("ggml-whisperturbo-fp.bin", "https://huggingface.co/darkem0/whisperturbo-fp/resolve/46812c165efd2ebcff811fe5aab7e68bba1a52ea/formats/ggml/ggml-model.bin", "c5df680511d8c56c7e6b023b7dab01bbcc21b79f52ce71b3e11a835d094347af", 1625);
fn fp_file() -> String { join(&home(), FP.0) }
fn fp_exe() -> Option<String> { find_server(&join(&home(), "bin"), 0).filter(|_| Path::new(&fp_file()).exists()) }
/// The PowerShell that installs WhisperTurbo-FP, with the engine when it is not there yet. Without a graphics card it would be too slow to speak to.
#[cfg(windows)]
pub fn fp_script(vulkan: &str) -> String {
    let mut engine = engine_steps(vulkan); let dir = engine.remove(0); engine.insert(3, "if (-not $cuda -and -not $useVk) { throw 'WhisperTurbo-FP needs a graphics card (NVIDIA, AMD or Intel Arc). Whisper and Qwen3-ASR also run on the processor.' }".into());
    [
        dir, "$bin=Join-Path $dir 'bin'; $ff=Join-Path $dir 'flavor.txt'; $has=(Test-Path $bin) -and (Get-ChildItem $bin -Recurse -Filter 'whisper-server.exe' | Select-Object -First 1) -and (Test-Path $ff) -and ((Get-Content $ff -Raw).Trim() -ne 'cpu')".into(),
        format!("if ($has) {{ Write-Host 'The whisper.cpp engine is already installed.' }} else {{ {} }}", engine.join("; ")),
        format!("$model=Join-Path $dir '{}'; if (-not (Test-Path $model)) {{ Write-Host 'Downloading WhisperTurbo-FP ({} MB)...'; $tmp=$model + '.download'; curl.exe -L --fail -o $tmp '{}'; if ($LASTEXITCODE -ne 0) {{ throw 'Model download failed.' }}; if ((Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower() -ne '{}') {{ Remove-Item $tmp; throw 'Model checksum mismatch, download removed.' }}", FP.0, FP.3, FP.1, FP.2),
        "$small=$model + '.small'; $q=Get-ChildItem $bin -Recurse -Filter 'whisper-quantize.exe' | Select-Object -First 1; $made=$false; if ($q) { Write-Host 'Making it smaller (a few seconds)...'; & $q.FullName $tmp $small q5_0 | Out-Null; $made=($LASTEXITCODE -eq 0) -and (Test-Path $small) -and ((Get-Item $small).Length -gt 500MB) }".into(),
        "if ($made) { Move-Item $small $model -Force; Remove-Item $tmp } else { if (Test-Path $small) { Remove-Item $small }; Move-Item $tmp $model -Force } }".into(),
        "Write-Host 'WhisperTurbo-FP is ready.'".into(),
    ].join("; ")
}
/// What to delete for Whisper or WhisperTurbo-FP: only the model while the other one still needs the engine.
pub fn leftovers(id: &str) -> String { match id { "whisper-fp" if whisper_exe().is_some() => fp_file(), "whisper" if fp_exe().is_some() => model_file(), _ => home() } }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Engine { Whisper, Fp, Qwen }
/// Every speech engine, in the order one stands in for another.
pub const ENGINES: [&str; 3] = ["whisper-fp", "whisper", "qwen-asr"];
impl Engine {
    pub fn id(self) -> &'static str { match self { Self::Whisper => "whisper", Self::Fp => "whisper-fp", Self::Qwen => "qwen-asr" } }
    /// The chosen one; another that is installed when it is not.
    pub fn pick(wanted: &str) -> Self { Self::choose(wanted, &[(Self::Whisper, whisper_exe().is_some()), (Self::Fp, fp_exe().is_some()), (Self::Qwen, qwen_exe().is_some())].into_iter().filter(|e| e.1).map(|e| e.0).collect::<Vec<_>>()) }
    fn exe(self) -> Option<String> { match self { Self::Whisper => whisper_exe(), Self::Fp => fp_exe(), Self::Qwen => qwen_exe() } }
    fn choose(wanted: &str, there: &[Self]) -> Self { let first = match wanted { "qwen-asr" => Self::Qwen, "whisper-fp" => Self::Fp, _ => Self::Whisper }; if there.contains(&first) { return first } [Self::Fp, Self::Whisper, Self::Qwen].into_iter().find(|e| there.contains(e)).unwrap_or(first) }
}
fn whisper_exe() -> Option<String> { find_server(&join(&home(), "bin"), 0).filter(|_| Path::new(&model_file()).exists()) }
fn find_server(dir: &str, depth: u32) -> Option<String> {
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect(); static SERVER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^whisper-server(\.exe)?$").unwrap());
    for e in &entries { let name = e.file_name().to_string_lossy().into_owned(); if e.file_type().is_ok_and(|t| t.is_file() || t.is_symlink()) && SERVER.is_match(&name) { return Some(join(dir, &name)) } }
    if depth < 3 { for e in &entries { if e.file_type().is_ok_and(|t| t.is_dir()) && let Some(f) = find_server(&join(dir, &e.file_name().to_string_lossy()), depth + 1) { return Some(f) } } } None
}
fn flavor() -> String { js::read_text(Path::new(&join(&home(), "flavor.txt"))).map(|t| trim(&t).to_string()).unwrap_or_default() }
fn model_file() -> String { join(&home(), model_for(&flavor()).file) }

/// The PowerShell that installs the engine and the model: pinned files, checked by hash. `vulkan` is the folder of the Vulkan build shipped
/// inside Dispatch (for AMD and Intel GPUs without NVIDIA), or "".
#[cfg(windows)]
pub fn install_script(vulkan: &str) -> String {
    let mut l = engine_steps(vulkan); l.extend([
        "$model=Join-Path $dir $mf; $ok=(Test-Path $model) -and ((Get-FileHash $model -Algorithm SHA256).Hash.ToLower() -eq $msha)".into(),
        format!("if (-not $ok) {{ Write-Host \"Downloading the $mlabel model...\"; $tmp=$model + '.download'; curl.exe -L --fail -o $tmp ('{MODEL_BASE}' + $mf); if ($LASTEXITCODE -ne 0) {{ throw 'Model download failed.' }}; if ((Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower() -ne $msha) {{ Remove-Item $tmp; throw 'Model checksum mismatch, download removed.' }}; Move-Item $tmp $model -Force }}"),
        "Write-Host 'Voice typing is ready.'".into(),
    ]); l.join("; ")
}
/// The engine part of it; the first step names the folder.
#[cfg(windows)]
fn engine_steps(vulkan: &str) -> Vec<String> {
    let q = |s: &str| s.replace('\'', "''"); let pick = |say: &str, bin: &(&str, &str, u32), m: &Model, flavor: &str| format!("$name='{}'; $sha='{}'; $flavor='{flavor}'; $mf='{}'; $msha='{}'; $mlabel='{} ({} MB)'; {say}", bin.0, bin.1, m.file, m.sha, m.label, m.mb);
    let big = format!("$mf='{}'; $msha='{}'; $mlabel='{} ({} MB)'", CUDA.file, CUDA.sha, CUDA.label, CUDA.mb);
    [
        format!("$ErrorActionPreference='Stop'; $dir='{}'; New-Item -ItemType Directory -Force $dir | Out-Null", q(&home())),
        r"$cuda=$false; if (Get-Command nvidia-smi -ErrorAction SilentlyContinue) { $drv=(nvidia-smi --query-gpu=driver_version --format=csv,noheader | Select-Object -First 1); $cuda=([double]($drv -split '\.')[0]) -ge 528 }".into(),
        format!("if ($cuda) {{ {} }} else {{ {} }}", pick(&format!("Write-Host 'NVIDIA GPU found: CUDA build ({} MB).'", BIN_CUDA.2), &BIN_CUDA, &CUDA, "cuda"), pick("Write-Host 'No NVIDIA GPU.'", &BIN_CPU, &CPU, "cpu")),
        // AMD/Intel GPU without NVIDIA: the Vulkan build shipped inside Dispatch, and the large model.
        format!("$vk='{}'; $gpu=(Get-CimInstance Win32_VideoController | Where-Object {{ $_.Name -match 'Radeon|AMD|Arc' }} | Select-Object -First 1).Name; $useVk=(-not $cuda) -and $gpu -and $vk -and (Test-Path (Join-Path $vk 'whisper-server.exe'))", q(vulkan)),
        format!("if ($useVk) {{ Write-Host \"$gpu found: Vulkan build (bundled).\"; $flavor='vulkan'; {big}; $bin=Join-Path $dir 'bin'; if (Test-Path $bin) {{ Remove-Item $bin -Recurse -Force }}; New-Item -ItemType Directory -Force $bin | Out-Null; Copy-Item (Join-Path $vk '*') $bin -Recurse -Force; Set-Content (Join-Path $dir 'flavor.txt') 'vulkan' }} else {{"),
        format!("$zip=Join-Path $dir 'bin.download.zip'; curl.exe -L --fail -o $zip ('{RELEASE}' + $name); if ($LASTEXITCODE -ne 0) {{ throw 'Download failed.' }}"),
        "if ((Get-FileHash $zip -Algorithm SHA256).Hash.ToLower() -ne $sha) { Remove-Item $zip; throw 'Checksum mismatch, download removed.' }".into(),
        "$bin=Join-Path $dir 'bin'; if (Test-Path $bin) { Remove-Item $bin -Recurse -Force }; New-Item -ItemType Directory -Force $bin | Out-Null".into(),
        // Windows' own bsdtar: a GNU tar from Git on PATH reads "C:" as a remote host.
        r"& (Join-Path $env:SystemRoot 'System32\tar.exe') -xf $zip -C $bin; if ($LASTEXITCODE -ne 0) { throw 'Unpacking failed.' }; Remove-Item $zip".into(),
        "if (-not (Get-ChildItem $bin -Recurse -Filter 'whisper-server.exe' | Select-Object -First 1)) { throw 'whisper-server.exe is missing from the download.' }; Set-Content (Join-Path $dir 'flavor.txt') $flavor".into(),
        "Write-Host 'Engine installed, checksum verified.' }".into(),
    ].into()
}

/// Whisper's well-known inventions on silence or noise (subtitle credits and outros from its training data), also after real speech.
pub fn clean(text: &str) -> String {
    static INVENTED: LazyLock<Vec<Regex>> = LazyLock::new(|| ["(?i)altyaz[ıiI][\\s\\S]*$", "(?i)[^.!?\\n]*[iİ]zlediğiniz için teşekkür[^.!?\\n]*[.!?]*", "(?i)[^.!?\\n]*abone ol(mayı unutmayın|un)?[^.!?\\n]*[.!?]*", "(?i)[^.!?\\n]*bir sonraki videoda görüşmek üzere[^.!?\\n]*[.!?]*",
        "(?i)[^.!?\\n]*thank(s| you) for watching[^.!?\\n]*[.!?]*", "(?i)[^.!?\\n]*subtitles? by[\\s\\S]*$", "\\[[^\\]]*\\]|\\([^)]*\\)|\u{266a}+"].iter().map(|p| Regex::new(p).unwrap()).collect());
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("[{WS}]+")).unwrap()); static EMPTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^[{WS}.,!?\\-]*$")).unwrap());
    let mut t = text.to_string(); for re in INVENTED.iter() { t = re.replace_all(&t, " ").into_owned(); }
    let t = SPACES.replace_all(&t, " "); let t = trim(&t); if EMPTY.is_match(t) { String::new() } else { t.to_string() }
}

struct Server { child: Child, port: u16, engine: Engine, lang: String, ready: bool, id: u64, touched: Instant }
impl Server { fn exited(&mut self) -> bool { !matches!(self.child.try_wait(), Ok(None)) } }
/// A thread that fell over must not take the voice of the whole app with it.
fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
/// The one speech engine of the app. `idle`: how long it may sit unused before it is stopped.
pub struct Whisper { server: Arc<Mutex<Option<Server>>>, gate: Mutex<()>, idle: Duration, ids: Mutex<u64> }
/// The engine ends together with Dispatch, also when Dispatch is closed by force: left alone it would keep the memory of the graphics card.
#[cfg(windows)]
fn tie(child: &std::process::Child) {
    static JOB: std::sync::OnceLock<Option<win32job::Job>> = std::sync::OnceLock::new(); use std::os::windows::io::AsRawHandle as _;
    if let Some(j) = JOB.get_or_init(|| win32job::Job::create_with_limit_info(win32job::ExtendedLimitInfo::new().limit_kill_on_job_close()).ok()) { let _ = j.assign_process(child.as_raw_handle() as isize); }
}
/// On the mac: a small watcher ends the engine when Dispatch is gone, also when it was closed by force.
#[cfg(not(windows))]
fn tie(child: &std::process::Child) { let (me, it) = (std::process::id(), child.id()); let _ = std::process::Command::new("/bin/sh").args(["-c", &format!("while kill -0 {me} 2>/dev/null && kill -0 {it} 2>/dev/null; do sleep 2; done; kill {it} 2>/dev/null")]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn(); }
impl Whisper {
    pub fn new(idle: Duration) -> Self { Self { server: Default::default(), gate: Mutex::new(()), idle, ids: Mutex::new(0) } }
    /// What is installed, and which engine listens (`wanted` is the one chosen in the settings).
    pub fn status(&self, wanted: &str) -> Value {
        let up = held(&self.server).as_mut().filter(|s| s.ready).and_then(|s| (!s.exited()).then_some(s.engine)); let (w, f, q) = (whisper_exe(), fp_exe(), qwen_exe()); let now = Engine::pick(wanted); let model = Path::new(&model_file()).exists();
        let one = |e: Engine| match e {
            Engine::Whisper => json!({ "installed": w.is_some(), "exe": w.clone().unwrap_or_default(), "model": if model { model_file() } else { String::new() }, "flavor": flavor(), "running": up == Some(e), "dir": home(), "modelName": model_for(&flavor()).label }),
            Engine::Fp => json!({ "installed": f.is_some(), "exe": f.clone().unwrap_or_default(), "model": if f.is_some() { fp_file() } else { String::new() }, "flavor": flavor(), "running": up == Some(e), "dir": home(), "modelName": "WhisperTurbo-FP" }),
            Engine::Qwen => json!({ "installed": q.is_some(), "exe": q.clone().unwrap_or_default(), "model": if q.is_some() { join(&qwen_home(), QWEN_MODEL.0) } else { String::new() }, "flavor": "vulkan", "running": up == Some(e), "dir": qwen_home(), "modelName": "Qwen3-ASR-0.6B" }),
        };
        let mut v = one(now); v["engine"] = now.id().into(); v["engines"] = json!({ "whisper": one(Engine::Whisper), "whisper-fp": one(Engine::Fp), "qwen-asr": one(Engine::Qwen) }); v
    }
    fn touch(&self) { if let Some(s) = held(&self.server).as_mut() { s.touched = Instant::now(); } }
    pub fn stop(&self) { let s = held(&self.server).take(); if let Some(mut s) = s { let _ = s.child.kill(); let _ = s.child.wait(); } }
    /// The port of a running engine that fits. Whisper is started for one language, Qwen hears it with each request.
    fn usable(&self, engine: Engine, lang: &str) -> Option<u16> { held(&self.server).as_mut().filter(|s| s.ready && s.engine == engine && (engine == Engine::Qwen || s.lang == lang)).and_then(|s| (!s.exited()).then(|| { s.touched = Instant::now(); s.port })) }
    /// The engine, started (and the model loaded) when it is not already running. Calls wait for each other.
    pub fn ensure(&self, engine: Engine, lang: &str) -> Result<u16> {
        let _turn = held(&self.gate);
        if let Some(port) = self.usable(engine, lang) { return Ok(port) }
        self.stop();
        let Some(exe) = engine.exe() else { bail!("Voice typing is not installed. Install Whisper, WhisperTurbo-FP or Qwen3-ASR under Extensions.") };
        let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port(); let threads = std::thread::available_parallelism().map_or(2, |n| n.get() as i64).saturating_sub(2).clamp(2, 8).to_string(); let at = port.to_string();
        let args: Vec<String> = match engine {
            Engine::Whisper | Engine::Fp => ["-m", &if engine == Engine::Fp { fp_file() } else { model_file() }, "--host", "127.0.0.1", "--port", &at, "-t", &threads, "-l", if lang.is_empty() { "auto" } else { lang }, "-nt", "-sns"].map(String::from).to_vec(),
            Engine::Qwen => ["-m", &join(&qwen_home(), QWEN_MODEL.0), "--mmproj", &join(&qwen_home(), QWEN_EARS.0), "--host", "127.0.0.1", "--port", &at, "-t", &threads, "-c", "4096", "-np", "1"].map(String::from).to_vec(),
        };
        let mut child = Command::new(&exe).current_dir(js::dirname(&exe)).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000).spawn()?; tie(&child);
        let log = Arc::new(Mutex::new(String::new()));
        for mut pipe in [Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>, Box::new(child.stderr.take().unwrap())] { let log = log.clone(); std::thread::spawn(move || { let mut buf = [0u8; 4096]; while let Ok(n) = pipe.read(&mut buf) { if n == 0 { break } let mut l = held(&log); let t = format!("{l}{}", String::from_utf8_lossy(&buf[..n])); *l = js::last(&t, 8000).to_string(); } }); }
        let id = { let mut i = held(&self.ids); *i += 1; *i };
        *held(&self.server) = Some(Server { child, port, engine, lang: lang.into(), ready: false, id, touched: Instant::now() });
        // Ready when it answers HTTP (loading the model onto the GPU takes a few seconds; llama-server says 503 until then).
        let until = Instant::now() + Duration::from_secs(60); let door = format!("http://127.0.0.1:{port}/{}", if engine == Engine::Qwen { "health" } else { "" });
        while Instant::now() < until {
            { let mut g = held(&self.server); let s = g.as_mut().filter(|s| s.id == id); if s.is_none() || s.is_some_and(|s| s.exited()) {
                let l = held(&log).clone(); let tail: Vec<&str> = l.split('\n').filter(|x| !x.is_empty()).collect(); *g = None; bail!("Speech engine stopped while loading: {}", tail[tail.len().saturating_sub(3)..].join(" ")) } }
            if net::get(&door, &[], Duration::from_secs(1)).is_ok_and(|a| a.status < 500) {
                // The first words on a graphics card take seconds (its programs are built then): a moment of silence goes first.
                if engine == Engine::Qwen { let _ = send(engine, port, &crate::mic::wav(&[0.; 8000]), lang, Duration::from_secs(30)); }
                if let Some(s) = held(&self.server).as_mut() { s.ready = true; s.touched = Instant::now(); } self.watch(id); return Ok(port)
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        self.stop(); bail!("Speech engine did not start in time.")
    }
    /// Stops the engine of this start once it has been left alone for `idle`.
    fn watch(&self, id: u64) {
        let (server, idle) = (self.server.clone(), self.idle);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(100).min(idle)); let mut g = held(&server);
            match g.as_mut().filter(|s| s.id == id) { None => return, Some(s) if s.touched.elapsed() >= idle => { let _ = s.child.kill(); let _ = s.child.wait(); *g = None; return } _ => {} }
        });
    }
    /// The words in a recording (a WAV), cleaned of what the engine invents. An engine that hangs or died is started again and asked once more.
    pub fn transcribe(&self, wav: &[u8], engine: Engine, lang: &str) -> Result<String> {
        let wait = Duration::from_secs(if engine != Engine::Qwen && flavor() == "cpu" { 45 } else { 15 });
        let port = self.ensure(engine, lang)?;
        let text = match send(engine, port, wav, lang, wait) {
            Ok(t) => t,
            Err(e) => {
                crate::mic::log(&format!("the {} engine did not answer and is started again: {e}", engine.id()));
                { let _turn = held(&self.gate); let same = held(&self.server).as_ref().is_some_and(|s| s.port == port); if same { self.stop(); } }
                let port = self.ensure(engine, lang)?; send(engine, port, wav, lang, wait)?
            }
        };
        self.touch(); Ok(clean(&text))
    }
}
fn send(engine: Engine, port: u16, wav: &[u8], lang: &str, wait: Duration) -> Result<String> {
    let boundary = format!("----dispatch{}", js::hex(8)); let mut body: Vec<u8> = vec![];
    body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes()); body.extend(wav); body.extend(b"\r\n");
    let mut form = vec![("response_format", "json"), ("temperature", "0.0")]; if engine == Engine::Qwen { form.push(("model", "qwen3-asr")); if !lang.is_empty() && lang != "auto" { form.push(("language", lang)); } }
    for (k, v) in form { body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes()); }
    body.extend(format!("--{boundary}--\r\n").as_bytes()); let path = if engine == Engine::Qwen { "v1/audio/transcriptions" } else { "inference" };
    let mut a = net::agent(wait).post(&format!("http://127.0.0.1:{port}/{path}")).header("content-type", format!("multipart/form-data; boundary={boundary}")).send(&body)?;
    let status = a.status().as_u16(); if !(200..300).contains(&status) { bail!("Speech engine error {status}") }
    let v: Value = serde_json::from_slice(&a.body_mut().read_to_vec()?)?; Ok(js::text(&v["text"]))
}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn only_one_engine_listens() { use Engine::*; let all = [Whisper, Fp, Qwen]; for (w, e) in [("", Whisper), ("whisper", Whisper), ("whisper-fp", Fp), ("qwen-asr", Qwen)] { assert_eq!(Engine::choose(w, &all), e); } assert_eq!(Engine::choose("qwen-asr", &[Whisper]), Whisper); assert_eq!(Engine::choose("whisper", &[Qwen]), Qwen); assert_eq!(Engine::choose("whisper", &[Fp, Qwen]), Fp); assert_eq!(Engine::choose("", &[]), Whisper); }
    /// Both install scripts are PowerShell that parses, and WhisperTurbo-FP refuses before it downloads an engine too slow for it.
    #[cfg(windows)] #[test] fn install_scripts_are_whole() {
        let fp = fp_script(""); assert!(fp.find("needs a graphics card").unwrap() < fp.find("bin.download.zip").unwrap());
        for s in [install_script(""), fp, qwen_script()] { assert_eq!(s.matches('{').count(), s.matches('}').count(), "{s}"); let f = std::env::temp_dir().join(format!("dispatch-parse-{}.ps1", js::hex(4))); std::fs::write(&f, &s).unwrap();
            let o = Command::new("powershell").args(["-NoProfile", "-Command", &format!("$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}',[ref]$null,[ref]$e); $e.Count", f.display())]).creation_flags(0x0800_0000).output().unwrap(); let _ = std::fs::remove_file(&f); assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "0", "{s}"); }
    }
}
