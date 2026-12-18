//! What the old app's pages kept for themselves (localStorage), read from Chromium's LevelDB files as they lie there:
//! nothing is written. Gives the entries of the file:// pages; an unreadable file is skipped.
use std::{collections::HashMap, path::Path};

fn varint(b: &[u8], mut i: usize) -> Option<(u64, usize)> { let (mut v, mut m) = (0u64, 1u64); loop { let x = *b.get(i)?; i += 1; v += (x as u64 & 127) * m; m = m.checked_mul(128)?; if x & 128 == 0 { return Some((v, i)) } } }
fn le(b: &[u8], i: usize, n: usize) -> Option<u64> { let s = b.get(i..i + n)?; Some(s.iter().rev().fold(0u64, |a, x| a << 8 | *x as u64)) }
fn unsnap(b: &[u8]) -> Option<Vec<u8>> {
    let (size, mut i) = varint(b, 0)?; let mut out: Vec<u8> = Vec::with_capacity(size as usize);
    while i < b.len() {
        let t = b[i]; i += 1;
        if t & 3 == 0 { let mut len = (t >> 2) as usize; if len > 59 { let n = len - 59; len = le(b, i, n)? as usize; i += n; } len += 1; out.extend_from_slice(b.get(i..i + len)?); i += len; continue }
        let (len, off) = match t & 3 { 1 => { let l = ((t >> 2) & 7) as usize + 4; let o = ((t as usize >> 5) << 8) | *b.get(i)? as usize; i += 1; (l, o) } 2 => { let o = le(b, i, 2)? as usize; i += 2; ((t >> 2) as usize + 1, o) } _ => { let o = le(b, i, 4)? as usize; i += 4; ((t >> 2) as usize + 1, o) } };
        if off == 0 || off > out.len() { return None } for _ in 0..len { let c = out[out.len() - off]; out.push(c); }
    }
    Some(out)
}
fn block(b: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = vec![]; if b.len() < 4 { return out } let n = le(b, b.len() - 4, 4).unwrap_or(0) as usize; let Some(end) = b.len().checked_sub(4 + 4 * n) else { return out };
    let (mut i, mut key) = (0, Vec::new());
    while i < end { let Some((same, j)) = varint(b, i) else { break }; let Some((more, j)) = varint(b, j) else { break }; let Some((size, j)) = varint(b, j) else { break }; let (same, more, size) = (same as usize, more as usize, size as usize);
        let (Some(k), Some(v)) = (b.get(j..j + more), b.get(j + more..j + more + size)) else { break }; key.truncate(same); key.extend_from_slice(k); out.push((key.clone(), v.to_vec())); i = j + more + size; }
    out
}
/// (key, sequence, value or None for a deletion)
fn table(f: &[u8]) -> Vec<(Vec<u8>, u64, Option<Vec<u8>>)> {
    let at = |o: usize, n: usize| -> Option<Vec<u8>> { let raw = f.get(o..o + n)?; if *f.get(o + n)? == 1 { unsnap(raw) } else { Some(raw.to_vec()) } };
    let mut out = vec![]; if f.len() < 48 { return out } let foot = &f[f.len() - 48..];
    let Some((_, i)) = varint(foot, 0) else { return out }; let Some((_, i)) = varint(foot, i) else { return out }; let Some((o, i)) = varint(foot, i) else { return out }; let Some((n, _)) = varint(foot, i) else { return out };
    let Some(index) = at(o as usize, n as usize) else { return out };
    for (_, h) in block(&index) { let Some((bo, k)) = varint(&h, 0) else { continue }; let Some((bn, _)) = varint(&h, k) else { continue }; let Some(data) = at(bo as usize, bn as usize) else { continue };
        for (key, value) in block(&data) { if key.len() < 8 { continue } let tail = le(&key, key.len() - 8, 8).unwrap_or(0); out.push((key[..key.len() - 8].to_vec(), tail >> 8, (tail & 255 == 1).then_some(value))); } }
    out
}
fn log(f: &[u8]) -> Vec<(Vec<u8>, u64, Option<Vec<u8>>)> {
    let mut out = vec![]; let mut rest: Vec<u8> = vec![]; let mut i = 0;
    while i + 7 <= f.len() {
        let left = 32768 - i % 32768; if left < 7 { i += left; continue }
        let n = le(f, i + 4, 2).unwrap_or(0) as usize; let t = f[i + 6]; if t == 0 && n == 0 { i += left; continue }
        let Some(part) = f.get(i + 7..i + 7 + n) else { break }; i += 7 + n;
        if t == 1 || t == 2 { rest.clear(); } rest.extend_from_slice(part); if t != 1 && t != 4 { continue }
        let b = std::mem::take(&mut rest); if b.len() < 12 { continue } let (mut seq, mut k) = (le(&b, 0, 8).unwrap_or(0), 12);
        let mut c = le(&b, 8, 4).unwrap_or(0);
        while c > 0 { let Some(&put) = b.get(k) else { break }; k += 1; let Some((sz, j)) = varint(&b, k) else { break }; let Some(key) = b.get(j..j + sz as usize) else { break }; k = j + sz as usize;
            let mut value = None; if put == 1 { let Some((sz, j)) = varint(&b, k) else { break }; let Some(v) = b.get(j..j + sz as usize) else { break }; value = Some(v.to_vec()); k = j + sz as usize; }
            out.push((key.to_vec(), seq, value)); c -= 1; seq += 1; }
    }
    out
}
fn text(b: &[u8]) -> String { match b.split_first() { Some((0, r)) => String::from_utf16_lossy(&r.chunks(2).map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect::<Vec<_>>()), Some((_, r)) => r.iter().map(|&c| c as char).collect(), None => String::new() } }

pub fn read(dir: &Path) -> HashMap<String, String> {
    let head = b"_file://\0"; let mut best: HashMap<String, (u64, Option<String>)> = HashMap::new();
    let Ok(names) = std::fs::read_dir(dir) else { return HashMap::new() };
    for e in names.flatten() {
        let n = e.file_name().to_string_lossy().into_owned(); let is_log = n.ends_with(".log"); if !(n.ends_with(".ldb") || n.ends_with(".sst") || is_log) { continue }
        let Ok(f) = std::fs::read(e.path()) else { continue };
        let items = std::panic::catch_unwind(|| if is_log { log(&f) } else { table(&f) }).unwrap_or_default();
        for (key, seq, value) in items { if !key.starts_with(head) { continue } let k = text(&key[head.len()..]); if best.get(&k).is_none_or(|b| b.0 < seq) { best.insert(k, (seq, value.map(|v| text(&v)))); } }
    }
    best.into_iter().filter_map(|(k, (_, v))| Some((k, v?))).collect()
}
