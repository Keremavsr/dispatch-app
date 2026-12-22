//! Small ZIP writer and reader (deflate or stored, no ZIP64, no encryption) for .dispatch packs; any unzip tool opens them.
use anyhow::{Result, anyhow, bail};
use std::io::{Read as _, Write as _};
pub fn crc32(b: &[u8]) -> u32 { let mut c = flate2::Crc::new(); c.update(b); c.sum() }
pub fn write(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let n = jiff::Zoned::now(); let time = (n.hour() as u16) << 11 | (n.minute() as u16) << 5 | (n.second() as u16) >> 1; let date = ((n.year() - 1980) as u16) << 9 | (n.month() as u16) << 5 | n.day() as u16; let (mut out, mut dir) = (vec![], vec![]);
    for (name, raw) in entries {
        let name = name.replace('\\', "/"); let mut z = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::best()); z.write_all(raw)?; let z = z.finish()?; let (method, body): (u16, &[u8]) = if z.len() < raw.len() { (8, &z) } else { (0, raw) }; let at = out.len() as u32;
        let mut same = vec![]; for v in [20u16, 0x0800, method, time, date] { same.extend(v.to_le_bytes()); } for v in [crc32(raw), body.len() as u32, raw.len() as u32] { same.extend(v.to_le_bytes()); } same.extend((name.len() as u16).to_le_bytes());
        out.extend(0x04034b50u32.to_le_bytes()); out.extend(&same); out.extend([0; 2]); out.extend(name.as_bytes()); out.extend(body);
        dir.extend(0x02014b50u32.to_le_bytes()); dir.extend(20u16.to_le_bytes()); dir.extend(&same); dir.extend([0; 12]); dir.extend(at.to_le_bytes()); dir.extend(name.as_bytes());
    }
    let at = out.len() as u32; let size = dir.len() as u32; out.extend(dir); out.extend(0x06054b50u32.to_le_bytes()); out.extend([0; 4]); for _ in 0..2 { out.extend((entries.len() as u16).to_le_bytes()); } out.extend(size.to_le_bytes()); out.extend(at.to_le_bytes()); out.extend([0; 2]); Ok(out)
}
/// Refuses unsafe names and archives that unpack to more than `most` bytes.
pub fn read(b: &[u8], files: usize, most: u64) -> Result<Vec<(String, Vec<u8>)>> {
    let bad = || anyhow!("The pack is damaged."); let u16_at = |i: usize| b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as usize).ok_or_else(bad); let u32_at = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize).ok_or_else(bad);
    let end = (b.len().saturating_sub(65557)..(b.len() + 1).saturating_sub(22)).rev().find(|i| b[*i..].starts_with(&0x06054b50u32.to_le_bytes())).ok_or_else(|| anyhow!("This is not a Dispatch pack (no ZIP directory found)."))?;
    let count = u16_at(end + 10)?; let mut p = u32_at(end + 16)?; if count > files { bail!("This pack has too many files.") } let (mut out, mut total) = (vec![], 0u64);
    for _ in 0..count {
        if u32_at(p)? != 0x02014b50 { return Err(bad()) } let (method, crc, packed, size, n, x, c, at) = (u16_at(p + 10)?, u32_at(p + 16)?, u32_at(p + 20)?, u32_at(p + 24)?, u16_at(p + 28)?, u16_at(p + 30)?, u16_at(p + 32)?, u32_at(p + 42)?);
        let name = String::from_utf8_lossy(b.get(p + 46..p + 46 + n).ok_or_else(bad)?).replace('\\', "/"); p += 46 + n + x + c; if name.ends_with('/') { continue } if !safe_name(&name) { bail!("The pack contains an unsafe path: {name}") }
        total += size as u64; if total > most { bail!("The pack is too large to open.") } let start = at + 30 + u16_at(at + 26)? + u16_at(at + 28)?; let body = b.get(start..start + packed).ok_or_else(bad)?;
        let data = match method { 0 => body.to_vec(), 8 => { let mut d = vec![]; flate2::read::DeflateDecoder::new(body).take(size as u64 + 1).read_to_end(&mut d).map_err(|_| anyhow!("The pack is damaged ({name})."))?; d } _ => bail!("Unsupported compression in {name}.") };
        if crc32(&data) as usize != crc { bail!("The pack is damaged ({name}).") } out.push((name, data));
    } Ok(out)
}
pub fn safe_name(n: &str) -> bool { let b = n.as_bytes(); !(b.len() > 1 && b[0].is_ascii_alphabetic() && b[1] == b':') && n.split(['/', '\\']).all(|s| !s.is_empty() && s != "..") && !n.chars().any(|c| c < ' ' || "<>:\"|?*".contains(c)) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn what_goes_in_comes_out() { let e = vec![("a.txt".to_string(), "çok ".repeat(5000).into_bytes()), ("b/c.bin".to_string(), (0..=255).collect()), ("boş".to_string(), vec![])]; assert_eq!(read(&write(&e).unwrap(), 10, 1 << 20).unwrap(), e); }
    /// A pack comes from other people: nothing in it may land outside the folder it is unpacked to, nor fill the disk.
    #[test] fn a_pack_cannot_reach_out_of_its_folder() {
        for n in ["../x", "a/../../x", "/etc/x", "C:/x", "c:x", "a\\..\\x", "a//b", ""] { assert!(!safe_name(n), "{n}"); assert!(!read(&write(&[(n.to_string(), b"x".to_vec())]).unwrap_or_default(), 10, 1000).is_ok_and(|l| l.iter().any(|e| e.0 == n)), "{n}"); }
        assert!(safe_name("skills/çeviri/SKILL.md")); let big = write(&[("a".into(), vec![0; 100_000])]).unwrap(); assert!(read(&big, 10, 50_000).is_err()); assert!(read(&write(&[("a".into(), vec![1]), ("b".into(), vec![1])]).unwrap(), 1, 1000).is_err()); for cut in [0, 10, big.len() / 2, big.len() - 5] { assert!(read(&big[..cut], 10, 1 << 20).is_err()); }
    }
}
