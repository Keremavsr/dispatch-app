//! Saved passwords, sealed as they always were, so everything stored before opens as it is: "v10", 12 bytes of nonce, then
//! AES-256-GCM. The key lies in "Local State" in Dispatch's data folder, itself sealed by Windows for this user (DPAPI).
use aes_gcm::{Aes256Gcm, KeyInit as _, aead::Aead as _};
use anyhow::{Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::{fs, io, path::{Path, PathBuf}, sync::Mutex};
use windows::Win32::{Foundation::{HLOCAL, LocalFree}, Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData}};

fn dpapi(bytes: &[u8], open: bool) -> Result<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 }; let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if open { CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to)?; } else { CryptProtectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to)?; }
        let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec(); let _ = LocalFree(Some(HLOCAL(to.pbData.cast()))); Ok(out)
    }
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
