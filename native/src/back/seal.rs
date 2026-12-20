//! Saved passwords, sealed as they always were, so everything stored before opens as it is: "v10", 12 bytes of nonce, then
//! AES-256-GCM. The key lies in "Local State" in Dispatch's data folder, itself sealed by Windows for this user (DPAPI).
use aes_gcm::{Aes256Gcm, KeyInit as _, aead::Aead as _};
use anyhow::{Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::{fs, io, path::{Path, PathBuf}, sync::Mutex};
#[cfg(windows)] use windows::Win32::{Foundation::{HLOCAL, LocalFree}, Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData}};

#[cfg(windows)]
fn dpapi(bytes: &[u8], open: bool) -> Result<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 }; let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if open { CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to)?; } else { CryptProtectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to)?; }
        let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec(); let _ = LocalFree(Some(HLOCAL(to.pbData.cast()))); Ok(out)
    }
}
/// On the mac the key of Local State is sealed with a key the login Keychain keeps for this user ("Dispatch Safe Storage").
#[cfg(target_os = "macos")]
fn dpapi(bytes: &[u8], open: bool) -> Result<Vec<u8>> {
    let find = || std::process::Command::new("/usr/bin/security").args(["find-generic-password", "-s", "Dispatch Safe Storage", "-a", "Dispatch", "-w"]).output().ok().filter(|o| o.status.success()).and_then(|o| B64.decode(String::from_utf8_lossy(&o.stdout).trim()).ok()).filter(|k| k.len() == 32);
    let wrap = match find() { Some(k) => k, None if !open => {
        let k = super::js::random(32); let ok = std::process::Command::new("/usr/bin/security").args(["add-generic-password", "-U", "-s", "Dispatch Safe Storage", "-a", "Dispatch", "-w", &B64.encode(&k)]).status().map(|s| s.success()).unwrap_or(false);
        if !ok { bail!("The Keychain did not keep the key") } k }
        None => bail!("The key is not in the Keychain") };
    let c = Aes256Gcm::new_from_slice(&wrap).map_err(|_| anyhow!("Bad key"))?;
    if open { if bytes.len() < 12 { bail!("Bad sealed key") } c.decrypt(bytes[..12].into(), &bytes[12..]).map_err(|_| anyhow!("The key could not be opened")) }
    else { let n: [u8; 12] = super::js::random(12).try_into().unwrap_or_default(); let mut out = n.to_vec(); out.extend(c.encrypt(&n.into(), bytes).map_err(|_| anyhow!("The key could not be sealed"))?); Ok(out) }
}
pub struct Seal { dir: PathBuf, key: Mutex<Option<[u8; 32]>> }
impl Seal {
    /// dir: %APPDATA%\Dispatch
    pub fn new(dir: &Path) -> Self { Self { dir: dir.into(), key: Mutex::new(None) } }
    fn key(&self) -> Result<[u8; 32]> {
        let mut kept = self.key.lock().unwrap(); if let Some(k) = *kept { return Ok(k) }
        let file = self.dir.join("Local State"); let text = match fs::read(&file) { Ok(b) => b, Err(e) if e.kind() == io::ErrorKind::NotFound => vec![], Err(e) => return Err(e.into()) };
        // A broken file must stop here: a new key would make every saved password unreadable.
        let mut state: Value = if text.is_empty() { json!({}) } else { serde_json::from_slice(&text)? }; if !state.is_object() { bail!("Local State is not readable") }
        let key = match state["os_crypt"]["encrypted_key"].as_str().filter(|k| !k.is_empty()) {
            Some(k) => { let b = B64.decode(k)?; dpapi(b.strip_prefix(b"DPAPI").ok_or_else(|| anyhow!("Unknown key format in Local State"))?, true)? }
            None => {
                let made = super::js::random(32); if made.iter().all(|b| *b == 0) { bail!("No random key") } let mut sealed = b"DPAPI".to_vec(); sealed.extend(dpapi(&made, false)?);
                if !state["os_crypt"].is_object() { state["os_crypt"] = json!({}); } state["os_crypt"]["encrypted_key"] = B64.encode(sealed).into(); super::js::write_over(&file, state.to_string().as_bytes())?; made
            }
        };
        let key: [u8; 32] = key.try_into().map_err(|_| anyhow!("Unexpected key length"))?; *kept = Some(key); Ok(key)
    }
    pub fn ready(&self) -> bool { self.key().is_ok() }
    /// Text to what the settings files hold (base64).
    pub fn seal(&self, text: &str) -> Result<String> {
        let key = self.key().map_err(|_| anyhow!("This computer cannot store passwords securely"))?; let nonce: [u8; 12] = super::js::random(12).try_into().unwrap_or_default();
        let body = Aes256Gcm::new(&key.into()).encrypt(&nonce.into(), text.as_bytes()).map_err(|_| anyhow!("The password could not be sealed"))?;
        let mut out = b"v10".to_vec(); out.extend(nonce); out.extend(body); Ok(B64.encode(out))
    }
    pub fn open(&self, sealed: &str) -> Result<String> {
        let b = B64.decode(sealed.trim())?; let b = b.strip_prefix(b"v10").filter(|b| b.len() >= 28).ok_or_else(|| anyhow!("Not a sealed value"))?; let nonce: [u8; 12] = b[..12].try_into()?;
        let out = Aes256Gcm::new(&self.key()?.into()).decrypt(&nonce.into(), &b[12..]).map_err(|_| anyhow!("The saved password does not open on this computer"))?; Ok(String::from_utf8_lossy(&out).into_owned())
    }
}
