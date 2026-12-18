// Saved passwords, sealed the way the old Electron core did it, so everything stored before opens as it is:
// "v10", 12 bytes of nonce, then AES-256-GCM. The key lies in "Local State", itself sealed by Windows for this user (DPAPI).
const crypto = require('node:crypto'), fs = require('node:fs'), path = require('node:path'), { execFileSync } = require('node:child_process');
const dpapi = (bytes, what) => Buffer.from(execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
  `Add-Type -AssemblyName System.Security; [Convert]::ToBase64String([Security.Cryptography.ProtectedData]::${what}([Convert]::FromBase64String([Console]::In.ReadLine()), $null, 'CurrentUser'))`], { input: bytes.toString('base64') + '\n', windowsHide: true, encoding: 'utf8', stdio: ['pipe', 'pipe', 'ignore'] }).trim(), 'base64');
module.exports = function seal(dir) {
  const file = path.join(dir, 'Local State'); let key = null;
  const load = () => {
    if (key) return key;
    let state = {}, text = ''; try { text = fs.readFileSync(file, 'utf8'); } catch (e) { if (e.code !== 'ENOENT') throw e; }
    if (text) state = JSON.parse(text); // a broken file must stop here: a new key would make every saved password unreadable
    const kept = state.os_crypt?.encrypted_key;
    if (kept) { const b = Buffer.from(kept, 'base64'); if (b.subarray(0, 5).toString() !== 'DPAPI') throw new Error('Unknown key format in Local State'); key = dpapi(b.subarray(5), 'Unprotect'); }
    else { const made = crypto.randomBytes(32); state.os_crypt = { ...state.os_crypt, encrypted_key: Buffer.concat([Buffer.from('DPAPI'), dpapi(made, 'Protect')]).toString('base64') }; fs.mkdirSync(dir, { recursive: true }); fs.writeFileSync(file + '.part', JSON.stringify(state)); fs.renameSync(file + '.part', file); key = made; }
    if (key.length !== 32) { key = null; throw new Error('Unexpected key length'); } return key;
  };
  return {
    isEncryptionAvailable() { try { load(); return true; } catch { return false; } },
    encryptString(text) { const iv = crypto.randomBytes(12), c = crypto.createCipheriv('aes-256-gcm', load(), iv); return Buffer.concat([Buffer.from('v10'), iv, c.update(String(text), 'utf8'), c.final(), c.getAuthTag()]); },
    decryptString(bytes) { const b = Buffer.from(bytes); if (b.subarray(0, 3).toString() !== 'v10') throw new Error('Not a sealed value'); const d = crypto.createDecipheriv('aes-256-gcm', load(), b.subarray(3, 15)); d.setAuthTag(b.subarray(-16)); return Buffer.concat([d.update(b.subarray(15, -16)), d.final()]).toString('utf8'); },
  };
};
