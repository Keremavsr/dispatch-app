//! Local speech to text: whisper.cpp's whisper-server with the large-v3-turbo model, kept warm while dictation is in use and stopped after a
//! quiet spell. It is installed under %LOCALAPPDATA%\Dispatch\whisper by a pinned, checksummed script. Only the Windows script is kept.
use super::{js::{self, join, trim}, net, small::WS};
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::{io::Read as _, os::windows::process::CommandExt as _, path::Path, process::{Child, Command, Stdio}, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};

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

pub fn home() -> String { join(&std::env::var("LOCALAPPDATA").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| join(&js::home().to_string_lossy(), r".local\share")), r"Dispatch\whisper") }
fn find_server(dir: &str, depth: u32) -> Option<String> {
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect(); static SERVER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^whisper-server(\.exe)?$").unwrap());
    for e in &entries { let name = e.file_name().to_string_lossy().into_owned(); if e.file_type().is_ok_and(|t| t.is_file() || t.is_symlink()) && SERVER.is_match(&name) { return Some(join(dir, &name)) } }
    if depth < 3 { for e in &entries { if e.file_type().is_ok_and(|t| t.is_dir()) && let Some(f) = find_server(&join(dir, &e.file_name().to_string_lossy()), depth + 1) { return Some(f) } } } None
}
fn flavor() -> String { js::read_text(Path::new(&join(&home(), "flavor.txt"))).map(|t| trim(&t).to_string()).unwrap_or_default() }
fn model_file() -> String { join(&home(), model_for(&flavor()).file) }

/// The PowerShell that installs the engine and the model: pinned files, checked by hash. `vulkan` is the folder of the Vulkan build shipped
/// inside Dispatch (for AMD and Intel GPUs without NVIDIA), or "".
pub fn install_script(vulkan: &str) -> String {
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
        "$model=Join-Path $dir $mf; $ok=(Test-Path $model) -and ((Get-FileHash $model -Algorithm SHA256).Hash.ToLower() -eq $msha)".into(),
        format!("if (-not $ok) {{ Write-Host \"Downloading the $mlabel model...\"; $tmp=$model + '.download'; curl.exe -L --fail -o $tmp ('{MODEL_BASE}' + $mf); if ($LASTEXITCODE -ne 0) {{ throw 'Model download failed.' }}; if ((Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower() -ne $msha) {{ Remove-Item $tmp; throw 'Model checksum mismatch, download removed.' }}; Move-Item $tmp $model -Force }}"),
        "Write-Host 'Voice typing is ready.'".into(),
    ].join("; ")
}

/// Whisper's well-known inventions on silence or noise (subtitle credits and outros from its training data), also after real speech.
pub fn clean(text: &str) -> String {
    static INVENTED: LazyLock<Vec<Regex>> = LazyLock::new(|| ["(?i)altyaz[ıiI][\\s\\S]*$", "(?i)[^.!?\\n]*[iİ]zlediğiniz için teşekkür[^.!?\\n]*[.!?]*", "(?i)[^.!?\\n]*abone ol(mayı unutmayın|un)?[^.!?\\n]*[.!?]*", "(?i)[^.!?\\n]*bir sonraki videoda görüşmek üzere[^.!?\\n]*[.!?]*",
        "(?i)[^.!?\\n]*thank(s| you) for watching[^.!?\\n]*[.!?]*", "(?i)[^.!?\\n]*subtitles? by[\\s\\S]*$", "\\[[^\\]]*\\]|\\([^)]*\\)|\u{266a}+"].iter().map(|p| Regex::new(p).unwrap()).collect());
    static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("[{WS}]+")).unwrap()); static EMPTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^[{WS}.,!?\\-]*$")).unwrap());
    let mut t = text.to_string(); for re in INVENTED.iter() { t = re.replace_all(&t, " ").into_owned(); }
    let t = SPACES.replace_all(&t, " "); let t = trim(&t); if EMPTY.is_match(t) { String::new() } else { t.to_string() }
}

struct Server { child: Child, port: u16, lang: String, ready: bool, id: u64, log: Arc<Mutex<String>>, touched: Instant }
impl Server { fn exited(&mut self) -> bool { !matches!(self.child.try_wait(), Ok(None)) } }
/// The one speech engine of the app. `idle`: how long it may sit unused before it is stopped.
pub struct Whisper { server: Arc<Mutex<Option<Server>>>, gate: Mutex<()>, idle: Duration, ids: Mutex<u64> }
impl Whisper {
    pub fn new(idle: Duration) -> Self { Self { server: Default::default(), gate: Mutex::new(()), idle, ids: Mutex::new(0) } }
    pub fn status(&self) -> Value {
        let exe = find_server(&join(&home(), "bin"), 0); let model = Path::new(&model_file()).exists(); let running = self.server.lock().unwrap().as_mut().is_some_and(|s| !s.exited());
        json!({ "installed": exe.is_some() && model, "exe": exe.unwrap_or_default(), "model": if model { model_file() } else { String::new() }, "flavor": flavor(), "running": running, "dir": home(), "modelName": model_for(&flavor()).label })
    }
    fn touch(&self) { if let Some(s) = self.server.lock().unwrap().as_mut() { s.touched = Instant::now(); } }
    pub fn stop(&self) { if let Some(mut s) = self.server.lock().unwrap().take() { let _ = s.child.kill(); let _ = s.child.wait(); } }
    fn usable(&self, lang: &str) -> bool { self.server.lock().unwrap().as_mut().is_some_and(|s| s.ready && !s.exited() && s.lang == lang) }
    /// The engine, started (and the model loaded) when it is not already running for this language. Calls wait for each other.
    pub fn ensure(&self, lang: &str) -> Result<u16> {
        let _turn = self.gate.lock().unwrap();
        if self.usable(lang) { self.touch(); return Ok(self.server.lock().unwrap().as_ref().unwrap().port) }
        self.stop();
        let exe = find_server(&join(&home(), "bin"), 0).filter(|_| Path::new(&model_file()).exists()); let Some(exe) = exe else { bail!("Voice typing is not installed. Install it under Tools.") };
        let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port(); let threads = std::thread::available_parallelism().map_or(2, |n| n.get() as i64).saturating_sub(2).clamp(2, 8);
        let mut child = Command::new(&exe).current_dir(js::dirname(&exe)).args(["-m", &model_file(), "--host", "127.0.0.1", "--port", &port.to_string(), "-t", &threads.to_string(), "-l", if lang.is_empty() { "auto" } else { lang }, "-nt", "-sns"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000).spawn()?;
        let log = Arc::new(Mutex::new(String::new()));
        for mut pipe in [Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>, Box::new(child.stderr.take().unwrap())] { let log = log.clone(); std::thread::spawn(move || { let mut buf = [0u8; 4096]; while let Ok(n) = pipe.read(&mut buf) { if n == 0 { break } let mut l = log.lock().unwrap(); let t = format!("{l}{}", String::from_utf8_lossy(&buf[..n])); *l = js::last(&t, 8000).to_string(); } }); }
        let id = { let mut i = self.ids.lock().unwrap(); *i += 1; *i };
        *self.server.lock().unwrap() = Some(Server { child, port, lang: lang.into(), ready: false, id, log: log.clone(), touched: Instant::now() });
        // Ready when it answers HTTP (loading the model onto the GPU takes a few seconds).
        let until = Instant::now() + Duration::from_secs(90);
        while Instant::now() < until {
            { let mut g = self.server.lock().unwrap(); let s = g.as_mut().filter(|s| s.id == id); if s.is_none() || s.is_some_and(|s| s.exited()) {
                let l = log.lock().unwrap().clone(); let tail: Vec<&str> = l.split('\n').filter(|x| !x.is_empty()).collect(); *g = None; bail!("Speech engine stopped while loading: {}", tail[tail.len().saturating_sub(3)..].join(" ")) } }
            if net::get(&format!("http://127.0.0.1:{port}/"), &[], Duration::from_secs(1)).is_ok_and(|a| a.status < 500) { if let Some(s) = self.server.lock().unwrap().as_mut() { s.ready = true; } self.touch(); self.watch(id); return Ok(port) }
            std::thread::sleep(Duration::from_millis(300));
        }
        bail!("Speech engine did not start in time.")
    }
    /// Stops the engine of this start once it has been left alone for `idle`.
    fn watch(&self, id: u64) {
        let (server, idle) = (self.server.clone(), self.idle);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(100).min(idle)); let mut g = server.lock().unwrap();
            match g.as_mut().filter(|s| s.id == id) { None => return, Some(s) if s.touched.elapsed() >= idle => { let _ = s.child.kill(); let _ = s.child.wait(); *g = None; return } _ => {} }
        });
    }
    /// The words in a recording (a WAV): sent to the engine, cleaned of what it invents.
    pub fn transcribe(&self, wav: &[u8], lang: &str) -> Result<String> {
        let port = self.ensure(lang)?; let boundary = format!("----dispatch{}", js::hex(8)); let mut body: Vec<u8> = vec![];
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes()); body.extend(wav); body.extend(b"\r\n");
        for (k, v) in [("response_format", "json"), ("temperature", "0.0")] { body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes()); }
        body.extend(format!("--{boundary}--\r\n").as_bytes());
        let mut a = net::agent(Duration::from_secs(60)).post(&format!("http://127.0.0.1:{port}/inference")).header("content-type", format!("multipart/form-data; boundary={boundary}")).send(&body)?;
        let status = a.status().as_u16(); if !(200..300).contains(&status) { bail!("Speech engine error {status}") }
        let v: Value = serde_json::from_slice(&a.body_mut().read_to_vec()?)?; self.touch(); Ok(clean(&js::text(&v["text"])))
    }
}
