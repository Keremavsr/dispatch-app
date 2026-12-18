//! Carries an ssh connection through a SOCKS5 or HTTP CONNECT proxy. ssh starts it as its ProxyCommand (`Dispatch.exe --proxy host
//! port`); the proxy itself comes in DISPATCH_PROXY_*.
use anyhow::{Result, anyhow, bail};
use std::{io::{Read, Write}, net::{Ipv4Addr, TcpStream, ToSocketAddrs}, time::{Duration, Instant}};

pub struct Proxy { pub kind: String, pub host: String, pub port: u16, pub user: String, pub pass: String }
struct Line { s: TcpStream, end: Instant, limit: Duration }
impl Line {
    fn late(&self) -> anyhow::Error { anyhow!("Proxy connection timed out after {} s", self.limit.as_secs_f64().round()) }
    fn read(&mut self, n: usize) -> Result<Vec<u8>> {
        let (mut b, mut at) = (vec![0; n], 0);
        while at < n {
            let left = self.end.saturating_duration_since(Instant::now()); if left.is_zero() { return Err(self.late()) } self.s.set_read_timeout(Some(left))?;
            match self.s.read(&mut b[at..]) { Ok(0) => bail!("The proxy closed the connection"), Ok(k) => at += k, Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err(self.late()), Err(e) => return Err(e.into()) }
        }
        Ok(b)
    }
}
fn word(b: &str, long: &str) -> Result<Vec<u8>> { let mut o = vec![u8::try_from(b.len()).map_err(|_| anyhow!("{long}"))?]; o.extend(b.as_bytes()); Ok(o) }
/// The connection, ready to carry the first byte to the target.
pub fn connect(p: &Proxy, host: &str, port: u16, limit: Duration) -> Result<TcpStream> {
    if p.kind != "http" && p.kind != "socks5" { bail!("Unsupported proxy type: {}", p.kind) }
    let end = Instant::now() + limit; let mut last = anyhow!("The proxy address {} was not found", p.host); let mut s = None;
    for a in (p.host.as_str(), p.port).to_socket_addrs()? { let left = end.saturating_duration_since(Instant::now()); if left.is_zero() { break } match TcpStream::connect_timeout(&a, left) { Ok(c) => { s = Some(c); break } Err(e) => last = e.into() } }
    let s = s.ok_or(last)?; let _ = s.set_nodelay(true); let mut l = Line { s, end, limit };
    if p.kind == "http" {
        use base64::Engine as _; let mut ask = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
        if !p.user.is_empty() || !p.pass.is_empty() { ask += &format!("Proxy-Authorization: Basic {}\r\n", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", p.user, p.pass))); }
        l.s.write_all((ask + "\r\n").as_bytes())?;
        // Byte by byte: what follows the empty line already belongs to ssh.
        let mut head = vec![]; while !head.ends_with(b"\r\n\r\n") { if head.len() > 16384 { bail!("HTTP proxy response too large") } head.extend(l.read(1)?); }
        let head: String = head.iter().map(|b| *b as char).collect(); let first = head.split("\r\n").next().unwrap_or(""); let mut w = first.split_whitespace();
        let http = w.next().is_some_and(|v| v.len() > 5 && v[..5].eq_ignore_ascii_case("http/")); let code: String = w.next().unwrap_or("").chars().take_while(char::is_ascii_digit).collect();
        if !http || code != "200" { bail!("HTTP proxy rejected CONNECT: {}", if first.is_empty() { "invalid response" } else { first }) }
    } else {
        l.s.write_all(if p.user.is_empty() && p.pass.is_empty() { &[5, 1, 0] } else { &[5, 2, 0, 2] })?; let a = l.read(2)?; if a[0] != 5 { bail!("Unexpected SOCKS version: {}", a[0]) }
        match a[1] {
            0 => {}
            2 => { let mut o = vec![1]; o.extend(word(&p.user, "Proxy credentials too long")?); o.extend(word(&p.pass, "Proxy credentials too long")?); l.s.write_all(&o)?; if l.read(2)? != [1, 0] { bail!("SOCKS5 authentication failed") } }
            255 => bail!("SOCKS5 proxy rejected authentication methods"),
            m => bail!("Unsupported SOCKS5 auth method: {m}"),
        }
        let mut o = vec![5, 1, 0]; match host.parse::<Ipv4Addr>() { Ok(ip) => { o.push(1); o.extend(ip.octets()); } Err(_) => { o.push(3); o.extend(word(host, "Target hostname too long for SOCKS5")?); } } o.extend(port.to_be_bytes()); l.s.write_all(&o)?;
        let a = l.read(4)?; if a[0] != 5 { bail!("Unexpected SOCKS5 reply version: {}", a[0]) }
        if a[1] != 0 { bail!("SOCKS5 connect failed: {}", match a[1] { 1 => "general SOCKS server failure", 2 => "connection not allowed by ruleset", 3 => "network unreachable", 4 => "host unreachable", 5 => "connection refused", 6 => "TTL expired", 7 => "command not supported", 8 => "address type not supported", n => return Err(anyhow!("SOCKS5 connect failed: error {n}")) }) }
        let more = match a[3] { 1 => 4, 4 => 16, 3 => l.read(1)?[0] as usize, t => bail!("Unsupported SOCKS5 address type: {t}") }; l.read(more + 2)?;
    }
    l.s.set_read_timeout(None)?; Ok(l.s)
}
/// `--proxy host port`: ssh talks over stdin and stdout. The exit code, or None when this was not asked.
pub fn run() -> Option<i32> {
    let a: Vec<String> = std::env::args().skip(1).take(3).collect(); if a.first().map(String::as_str) != Some("--proxy") { return None } let env = |k: &str| std::env::var(format!("DISPATCH_PROXY_{k}")).unwrap_or_default();
    let kind = env("TYPE"); let p = Proxy { kind: if kind.is_empty() { "socks5".into() } else { kind }, host: env("HOST"), port: env("PORT").parse().unwrap_or(0), user: env("USER"), pass: env("PASS") }; let (host, port) = (a.get(1).cloned().unwrap_or_default(), a.get(2).and_then(|p| p.parse().ok()).unwrap_or(0));
    if host.is_empty() || port == 0 || p.host.is_empty() || p.port == 0 { eprintln!("Missing proxy or target host/port"); return Some(1) }
    let s = match connect(&p, &host, port, Duration::from_secs(10)) { Ok(s) => s, Err(e) => { eprintln!("{e}"); return Some(1) } };
    if let Ok(mut to) = s.try_clone() { std::thread::spawn(move || { let mut i = std::io::stdin().lock(); let mut b = [0u8; 32768]; while let Ok(n) = i.read(&mut b) { if n == 0 || to.write_all(&b[..n]).is_err() { break } } let _ = to.shutdown(std::net::Shutdown::Write); }); }
    let (mut s, mut o, mut b) = (s, std::io::stdout().lock(), [0u8; 32768]); loop { match s.read(&mut b) { Ok(0) => return Some(0), Ok(n) => if o.write_all(&b[..n]).and_then(|_| o.flush()).is_err() { return Some(0) }, Err(e) => { eprintln!("{e}"); return Some(1) } } }
}
