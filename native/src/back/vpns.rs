//! Per-server VPNs and tunnels: WireGuard (userspace through wireproxy), a SOCKS5/HTTP proxy, and SSH jump hosts. No system-wide
//! routing, no TUN adapter, no admin rights.
use super::{js, proxy_tunnel, seal::Seal, servers::Way};
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use crate::back::js::Quiet as _;
use std::{collections::HashMap, fs, io::Read as _, net::{TcpListener, TcpStream, ToSocketAddrs}, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};

pub const VPN_TYPES: [&str; 3] = ["wireguard", "proxy", "jump"];
pub const PROXY_PROTOCOLS: [&str; 2] = ["socks5", "http"];
const IDLE: Duration = Duration::from_secs(5 * 60);
const WG_IGNORED: [&str; 6] = ["preup", "postup", "predown", "postdown", "table", "saveconfig"];
pub const WIREPROXY_VERSION: &str = "v1.1.3";
const SHA: [(&str, &str); 2] = [("wireproxy_windows_386.tar.gz", "512bd0b724ef50125f00b6d7e978009caa359066ab7f777ae473f734278f326e"), ("wireproxy_windows_amd64.tar.gz", "bce041ea9fe0f8a3351301dcbe29cdf6a523bb25cf9c62f17ebb5699a8051d0f")];
const NO_WINDOW: u32 = 0x0800_0000;
fn shell_bad(s: &str) -> bool { s.chars().any(|c| c.is_whitespace() || "'\"`;|&$<>".contains(c)) }
fn s(v: &Value) -> String { js::text(v) }
fn str_max(v: &Value, max: usize) -> String { js::cut(js::trim(&if v.is_null() { String::new() } else { js::lit(Some(v)) }), max).to_string() }

struct Active { child: Child, conf: PathBuf, tunnels: HashMap<String, u16>, used: Instant, out: Arc<Mutex<String>> }
static ACTIVE: LazyLock<Mutex<HashMap<String, Active>>> = LazyLock::new(|| { std::thread::spawn(|| loop { std::thread::sleep(Duration::from_secs(15)); let old: Vec<String> = ACTIVE.lock().unwrap().iter().filter(|(_, a)| a.used.elapsed() >= IDLE).map(|(k, _)| k.clone()).collect(); for id in old { stop_vpn(&id); } }); Default::default() });
static DOWNLOADING: Mutex<()> = Mutex::new(());

pub fn wireproxy_asset() -> (&'static str, &'static str) { if cfg!(target_os = "macos") { return ("wireproxy_darwin_arm64.tar.gz", "wireproxy") } (if cfg!(target_arch = "x86") { "wireproxy_windows_386.tar.gz" } else { "wireproxy_windows_amd64.tar.gz" }, "wireproxy.exe") }
/// One named file from a .tar.gz, without other programs.
pub fn extract_tar_gz_file(gz: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut tar = vec![]; flate2::read::GzDecoder::new(gz).read_to_end(&mut tar)?; let mut off = 0;
    while off + 512 <= tar.len() {
        let h = &tar[off..off + 512]; if h.iter().all(|b| *b == 0) { break }
        let cstr = |b: &[u8]| { let e = b.iter().position(|x| *x == 0).unwrap_or(b.len()); String::from_utf8_lossy(&b[..e]).into_owned() };
        let raw = cstr(&h[..100]); let size = usize::from_str_radix(cstr(&h[124..136]).trim(), 8).unwrap_or(0); let flag = h[156]; off += 512;
        if (flag == 0 || flag == b'0') && raw.rsplit('/').next() == Some(name) && size > 0 { return Ok(tar[off..(off + size).min(tar.len())].to_vec()) }
        off += size.div_ceil(512) * 512;
    }
    bail!("{name} was not found in archive")
}
fn verify(bin: &Path) -> Result<String> {
    let mut c = Command::new(bin).arg("-v").stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(NO_WINDOW).spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { anyhow!("binary missing") } else { anyhow!("{e}") })?;
    let end = Instant::now() + Duration::from_secs(5);
    loop { if let Some(_st) = c.try_wait()? { let o = c.wait_with_output()?; let t = js::trim(&format!("{}{}", String::from_utf8_lossy(&o.stdout), if o.stdout.is_empty() { String::from_utf8_lossy(&o.stderr).into_owned() } else { String::new() })).to_string(); return Ok(if t.is_empty() { "ok".into() } else { t }) } if Instant::now() > end { let _ = c.kill(); bail!("wireproxy timed out") } std::thread::sleep(Duration::from_millis(50)); }
}
pub fn ensure_wireproxy(data_dir: &Path, vpn_name: &str) -> Result<PathBuf> {
    let (asset, bin_name) = wireproxy_asset(); let bin_dir = data_dir.join("bin"); let bin = bin_dir.join(bin_name);
    if bin.exists() && verify(&bin).is_ok() { return Ok(bin) }
    let _g = DOWNLOADING.lock().unwrap(); if bin.exists() && verify(&bin).is_ok() { return Ok(bin) }
    (|| -> Result<PathBuf> {
        let want = SHA.iter().find(|x| x.0 == asset).map(|x| x.1).ok_or_else(|| anyhow!("No pinned SHA-256 for {asset}"))?;
        let url = format!("https://github.com/whyvl/wireproxy/releases/download/{WIREPROXY_VERSION}/{asset}");
        let a = super::net::get(&url, &[("user-agent", "dispatch")], Duration::from_secs(120))?; if !a.ok() { bail!("HTTP {} downloading {asset}", a.status) } let buf = a.body;
        let got: String = Sha256::digest(&buf).iter().map(|b| format!("{b:02x}")).collect(); if got != want { bail!("SHA-256 mismatch for {asset} (got {got})") }
        let b = extract_tar_gz_file(&buf, bin_name)?; fs::create_dir_all(&bin_dir)?; let tmp = PathBuf::from(format!("{}.tmp", bin.display())); fs::write(&tmp, b)?; fs::rename(&tmp, &bin)?; verify(&bin)?; Ok(bin.clone())
    })().map_err(|e| anyhow!("VPN {vpn_name} could not start: could not download wireproxy ({e})"))
}
/// A WireGuard .conf without its private and preshared keys, and the keys apart.
pub fn parse_wireguard_config(raw: &str) -> Result<(String, String, String)> {
    let (mut section, mut has_if, mut has_peer, mut has_pub, mut has_end) = (String::new(), false, false, false, false); let (mut pk, mut psk) = (String::new(), String::new()); let mut out: Vec<String> = vec![];
    let sec_re = Regex::new(r"^\[([^\]]+)\]$").unwrap();
    for line in raw.replace("\r\n", "\n").split('\n') {
        let t = js::trim(line); if t.is_empty() || t.starts_with('#') || t.starts_with(';') { out.push(line.into()); continue }
        if let Some(c) = sec_re.captures(t) { let n = js::trim(&c[1]).to_string(); section = n.to_lowercase(); if section == "interface" { has_if = true } else if section == "peer" { has_peer = true } out.push(format!("[{n}]")); continue }
        let Some(eq) = t.find('=') else { out.push(line.into()); continue }; let key = js::trim(&t[..eq]).to_string(); let val = js::trim(&t[eq + 1..]).to_string(); let kl = key.to_lowercase();
        if section == "interface" { if kl == "privatekey" { pk = val; continue } if WG_IGNORED.contains(&kl.as_str()) { continue } }
        else if section == "peer" { if kl == "presharedkey" { psk = val; continue } if kl == "publickey" { has_pub = !val.is_empty() } if kl == "endpoint" { has_end = !val.is_empty() } }
        out.push(format!("{key} = {val}"));
    }
    if !has_if || !has_peer { bail!("WireGuard config must have [Interface] and [Peer] sections") } if !has_pub || !has_end { bail!("WireGuard [Peer] must include PublicKey and Endpoint") }
    let red = Regex::new(r"\n{3,}").unwrap().replace_all(&out.join("\n"), "\n\n").trim().to_string(); Ok((red, pk, psk))
}
pub fn build_wireproxy_config(red: &str, pk: &str, psk: &str, tunnels: &[(String, u16, u16)]) -> String {
    let sec_re = Regex::new(r"^\[([^\]]+)\]$").unwrap(); let mut out: Vec<String> = vec![]; let (mut ip, mut is) = (false, false);
    for line in red.replace("\r\n", "\n").split('\n') {
        if let Some(c) = sec_re.captures(js::trim(line)) { let n = js::trim(&c[1]).to_lowercase(); out.push(line.into()); if n == "interface" && !pk.is_empty() && !ip { out.push(format!("PrivateKey = {pk}")); ip = true; } if n == "peer" && !psk.is_empty() && !is { out.push(format!("PresharedKey = {psk}")); is = true; } continue }
        out.push(line.into());
    }
    for (h, p, local) in tunnels { out.extend(["".into(), "[TCPClientTunnel]".into(), format!("BindAddress = 127.0.0.1:{local}"), format!("Target = {h}:{p}")]); }
    out.join("\n") + "\n"
}
fn free_port() -> Result<u16> { Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port()) }
fn tcp_probe(host: &str, port: u16, ms: u64) -> Result<()> {
    let addrs: Vec<_> = (host, port).to_socket_addrs()?.collect(); let mut last = anyhow!("Timed out connecting to {host}:{port}");
    for a in addrs { match TcpStream::connect_timeout(&a, Duration::from_millis(ms)) { Ok(_) => return Ok(()), Err(e) if e.kind() == std::io::ErrorKind::TimedOut => last = anyhow!("Timed out connecting to {host}:{port}"), Err(e) => last = e.into() } }
    Err(last)
}
pub fn stop_vpn(id: &str) { if let Some(mut a) = ACTIVE.lock().unwrap().remove(id) { let _ = a.child.kill(); let _ = fs::remove_file(&a.conf); } }
pub fn stop_all() { let ids: Vec<String> = ACTIVE.lock().unwrap().keys().cloned().collect(); for id in ids { stop_vpn(&id); } }

fn ensure_tunnel(vpn: &Value, pk: &str, psk: &str, host: &str, port: u16, data_dir: &Path, extra: &[(String, u16)]) -> Result<(String, u16)> {
    let (id, name) = (s(&vpn["id"]), s(&vpn["name"])); if pk.is_empty() { bail!("VPN {name} could not start: WireGuard private key is missing") }
    let key = format!("{host}:{port}");
    { let mut m = ACTIVE.lock().unwrap(); if let Some(a) = m.get_mut(&id) { if a.child.try_wait().ok().flatten().is_none() { if let Some(p) = a.tunnels.get(&key).copied() { a.used = Instant::now(); return Ok(("127.0.0.1".into(), p)) } } } }
    let bin = ensure_wireproxy(data_dir, &name)?; stop_vpn(&id);
    let mut seen = vec![]; let mut list: Vec<(String, u16, u16)> = vec![]; let mut map = HashMap::new();
    for (h, p) in std::iter::once((host.to_string(), port)).chain(extra.iter().cloned()) { let k = format!("{h}:{p}"); if h.is_empty() || p == 0 || seen.contains(&k) { continue } seen.push(k.clone()); let lp = free_port()?; list.push((h, p, lp)); map.insert(k, lp); }
    let run = data_dir.join("vpn-run"); fs::create_dir_all(&run)?; let conf = run.join(format!("wireproxy-{id}.conf")); fs::write(&conf, build_wireproxy_config(&s(&vpn["config"]), pk, psk, &list))?;
    let mut child = Command::new(&bin).arg("-c").arg(&conf).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(NO_WINDOW).spawn()?;
    let out = Arc::new(Mutex::new(String::new()));
    for r in [child.stdout.take().map(|x| Box::new(x) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|x| Box::new(x) as Box<dyn std::io::Read + Send>)].into_iter().flatten() { let o = out.clone(); std::thread::spawn(move || { let mut r = r; let mut b = [0u8; 4096]; while let Ok(n) = r.read(&mut b) { if n == 0 { break } let mut g = o.lock().unwrap(); g.push_str(&String::from_utf8_lossy(&b[..n])); let t = js::cut_end(&g, 2000); *g = t; } }); }
    let primary = map[&key]; ACTIVE.lock().unwrap().insert(id.clone(), Active { child, conf, tunnels: map, used: Instant::now(), out: out.clone() });
    let said = || { let t = js::trim(&out.lock().unwrap()).to_string(); t };
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end {
        let code = ACTIVE.lock().unwrap().get_mut(&id).and_then(|a| a.child.try_wait().ok().flatten());
        if let Some(c) = code { stop_vpn(&id); let t = said(); bail!("VPN {name} could not start: {}", if t.is_empty() { format!("wireproxy exited ({})", c.code().unwrap_or(-1)) } else { t }) }
        if tcp_probe("127.0.0.1", primary, 300).is_ok() { if let Some(a) = ACTIVE.lock().unwrap().get_mut(&id) { a.used = Instant::now(); } return Ok(("127.0.0.1".into(), primary)) }
        std::thread::sleep(Duration::from_millis(80));
    }
    stop_vpn(&id); let t = said(); bail!("VPN {name} could not start: {}", if t.is_empty() { "tunnel did not listen in time".into() } else { t })
}

pub struct Vpns<'a> { file: PathBuf, vault: &'a Seal, data_dir: PathBuf }
impl<'a> Vpns<'a> {
    pub fn new(file: &Path, vault: &'a Seal, data_dir: &Path) -> Self { Self { file: file.into(), vault, data_dir: data_dir.into() } }
    fn read(&self) -> Vec<Value> { js::read_json(&self.file).and_then(|v| v.as_array().cloned()).unwrap_or_default() }
    fn write(&self, l: &[Value]) -> Result<()> { if let Some(d) = self.file.parent() { fs::create_dir_all(d)?; } fs::write(&self.file, serde_json::to_string_pretty(l)?)?; Ok(()) }
    /// WireGuard: (private key, preshared key); a proxy: (password, "").
    pub fn open_secrets(&self, v: &Value) -> (String, String) {
        let sec = s(&v["secret"]); if sec.is_empty() { return Default::default() } let Ok(raw) = self.vault.open(&sec) else { return Default::default() };
        if v["type"] == "wireguard" { match serde_json::from_str::<Value>(&raw) { Ok(j) if j.is_object() => (s(&j["privateKey"]), s(&j["presharedKey"])), _ => (raw, String::new()) } } else { (raw, String::new()) }
    }
    fn clean(&self, v: &Value, old: Option<&Value>) -> Result<Value> {
        let id = { let i = str_max(&v["id"], 40); if i.is_empty() { js::uuid() } else { i } }; let name = str_max(&v["name"], 40); let ty = s(&v["type"]);
        if name.is_empty() { bail!("Give the VPN a name") } if !VPN_TYPES.contains(&ty.as_str()) { bail!("Choose a VPN type") }
        let num = |x: &Value| { let n = super::vault_tools::number(x); if n.is_finite() { n as i64 } else { 0 } };
        if ty == "wireguard" {
            let (red, pk, psk) = parse_wireguard_config(&js::lit(v.get("config")))?; let old_sec = old.filter(|o| o["type"] == "wireguard").map(|o| self.open_secrets(o)).unwrap_or_default(); let clear = js::truthy(&v["clearKey"]);
            let pk = if !pk.is_empty() { pk } else if clear { String::new() } else { old_sec.0 }; let psk = if !psk.is_empty() { psk } else if clear { String::new() } else { old_sec.1 };
            if pk.is_empty() { bail!("WireGuard config must include PrivateKey") }
            let secret = self.vault.seal(&json!({ "privateKey": pk, "presharedKey": psk }).to_string())?; return Ok(json!({ "id": id, "name": name, "type": ty, "config": red, "secret": secret }))
        }
        if ty == "proxy" {
            let protocol = if PROXY_PROTOCOLS.contains(&s(&v["protocol"]).as_str()) { s(&v["protocol"]) } else { "socks5".into() }; let host = str_max(&v["host"], 255); let port = num(&v["port"]); let user = str_max(&v["user"], 64);
            if host.is_empty() || shell_bad(&host) { bail!("Enter a valid proxy host") } if !(1..=65535).contains(&port) { bail!("Proxy port must be 1-65535") }
            let secret = match v["password"].as_str() { Some(p) => if p.is_empty() { String::new() } else { self.vault.seal(p)? }, None => old.filter(|o| o["type"] == "proxy").map(|o| s(&o["secret"])).unwrap_or_default() };
            return Ok(json!({ "id": id, "name": name, "type": ty, "protocol": protocol, "host": host, "port": port, "user": user, "secret": secret }))
        }
        let host = str_max(&v["host"], 255); let port = { let p = num(&v["port"]); if p == 0 { 22 } else { p } }; let user = str_max(&v["user"], 64);
        if host.is_empty() || shell_bad(&host) || host.contains('@') || host.starts_with('-') { bail!("Enter a valid jump host") }
        if !user.is_empty() && (user.chars().any(|c| c.is_whitespace() || "'\"`;|&$<>@".contains(c)) || user.starts_with('-')) { bail!("Enter a valid jump user name") }
        if !(1..=65535).contains(&port) { bail!("Jump port must be 1-65535") }
        Ok(json!({ "id": id, "name": name, "type": ty, "host": host, "port": port, "user": user, "secret": "" }))
    }
    pub fn sanitize(v: &Value) -> Value { let mut r = v.clone(); let had = r.as_object_mut().and_then(|o| o.shift_remove("secret")).is_some_and(|x| js::truthy(&x)); if v["type"] == "wireguard" { r["hasKey"] = had.into(); } else if v["type"] == "proxy" { r["hasPassword"] = had.into(); } r }
    pub fn list(&self) -> Vec<Value> { self.read().iter().map(Self::sanitize).collect() }
    pub fn get(&self, id: &str) -> Option<Value> { self.read().into_iter().find(|v| v["id"] == id) }
    pub fn save(&self, v: &Value) -> Result<Value> {
        let mut l = self.read(); let old = l.iter().find(|x| x["id"] == v["id"]).cloned(); let item = self.clean(v, old.as_ref())?;
        match l.iter().position(|x| x["id"] == item["id"]) { Some(i) => l[i] = item.clone(), None => l.push(item.clone()) } self.write(&l)?; stop_vpn(&s(&item["id"])); Ok(Self::sanitize(&item))
    }
    pub fn remove(&self, id: &str) -> Result<Vec<Value>> { stop_vpn(id); let l: Vec<Value> = self.read().into_iter().filter(|v| v["id"] != id).collect(); self.write(&l)?; Ok(l.iter().map(Self::sanitize).collect()) }
    /// The way to a server: a WireGuard tunnel, a proxy command, or nothing to add.
    pub fn prepare(&self, server: &Value, all: &[Value]) -> Result<Way> {
        let none = Way { vpn: Value::Null, tunnel: None, proxy: String::new(), env: vec![] }; if !js::truthy(&server["vpnId"]) { return Ok(none) }
        let vpn = self.read().into_iter().find(|v| v["id"] == server["vpnId"]).ok_or_else(|| anyhow!("VPN could not start: assigned VPN was not found"))?;
        let port = |x: &Value| { let p = x["port"].as_u64().unwrap_or(0) as u16; if p == 0 { 22 } else { p } };
        if vpn["type"] == "wireguard" {
            let (pk, psk) = self.open_secrets(&vpn); let extra: Vec<(String, u16)> = all.iter().filter(|x| x["vpnId"] == vpn["id"]).map(|x| (s(&x["host"]), port(x))).collect();
            let t = ensure_tunnel(&vpn, &pk, &psk, &s(&server["host"]), port(server), &self.data_dir, &extra)?; return Ok(Way { vpn: Self::sanitize(&vpn), tunnel: Some(t), proxy: String::new(), env: vec![] })
        }
        if vpn["type"] == "proxy" {
            let (pw, _) = self.open_secrets(&vpn); let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            return Ok(Way { vpn: Self::sanitize(&vpn), tunnel: None, proxy: format!("\"{exe}\" --proxy"), env: vec![("DISPATCH_PROXY_TYPE".into(), s(&vpn["protocol"])), ("DISPATCH_PROXY_HOST".into(), s(&vpn["host"])), ("DISPATCH_PROXY_PORT".into(), js::lit(vpn.get("port"))), ("DISPATCH_PROXY_USER".into(), s(&vpn["user"])), ("DISPATCH_PROXY_PASS".into(), pw)] })
        }
        Ok(Way { vpn: Self::sanitize(&vpn), tunnel: None, proxy: String::new(), env: vec![] })
    }
    pub fn test(&self, input: &Value, target_host: &str, target_port: u16, all: &[Value]) -> Result<Value> {
        let old = if js::truthy(&input["id"]) { self.get(&s(&input["id"])) } else { None }; let item = self.clean(input, old.as_ref())?;
        let th = js::trim(target_host).to_string(); let tp = if target_port == 0 { 22 } else { target_port };
        let port = |x: &Value, d: u16| { let p = x["port"].as_u64().unwrap_or(0) as u16; if p == 0 { d } else { p } };
        if item["type"] == "wireguard" {
            let (pk, psk) = self.open_secrets(&item); let first = all.iter().find(|x| x["vpnId"] == item["id"]);
            let ph = if !th.is_empty() { th.clone() } else { first.map(|f| s(&f["host"])).unwrap_or_default() }; let pp = if !th.is_empty() { tp } else { first.map(|f| port(f, 22)).unwrap_or(22) };
            let mut temp = item.clone(); temp["id"] = format!("test-{}", s(&item["id"])).into(); let tid = s(&temp["id"]);
            if ph.is_empty() { let dummy = free_port()?; let r = ensure_tunnel(&temp, &pk, &psk, "127.0.0.1", dummy, &self.data_dir, &[]); stop_vpn(&tid); r?; return Ok(json!({ "ok": true, "output": "wireproxy started. Enter a target host:port to test TCP connectivity through the tunnel." })) }
            let r = ensure_tunnel(&temp, &pk, &psk, &ph, pp, &self.data_dir, &[]).and_then(|(h, p)| tcp_probe(&h, p, 5000)); stop_vpn(&tid); r?;
            return Ok(json!({ "ok": true, "output": format!("Connected to {ph}:{pp} via WireGuard") }))
        }
        if item["type"] == "proxy" {
            let (pw, _) = self.open_secrets(&item); let (h, p) = (s(&item["host"]), item["port"].as_u64().unwrap_or(0) as u16);
            if !th.is_empty() { let sock = proxy_tunnel::connect(&proxy_tunnel::Proxy { kind: s(&item["protocol"]), host: h, port: p, user: s(&item["user"]), pass: pw }, &th, tp, Duration::from_secs(6))?; drop(sock); return Ok(json!({ "ok": true, "output": format!("Connected to {th}:{tp} via {} proxy", s(&item["protocol"]).to_uppercase()) })) }
            tcp_probe(&h, p, 5000)?; return Ok(json!({ "ok": true, "output": format!("Proxy {h}:{p} is reachable") }))
        }
        let (h, p) = (s(&item["host"]), item["port"].as_u64().unwrap_or(22) as u16); tcp_probe(&h, p, 5000)?; Ok(json!({ "ok": true, "output": format!("SSH jump host {h}:{p} is reachable") }))
    }
}
#[allow(dead_code)] fn _keep(a: &Active) -> &Arc<Mutex<String>> { &a.out }
