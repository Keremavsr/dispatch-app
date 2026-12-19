//! Listening: the microphone at 16 kHz, a simple ear for speech and silence, and the sound of the open sentence.
//! The words themselves come from the core (Whisper); see `Chat::listen`.
use cpal::{SampleFormat, traits::{DeviceTrait, HostTrait, StreamTrait}};
use std::{sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, Ordering}, mpsc}, time::{Duration, Instant}};

pub const RATE: usize = 16_000;
const SILENCE: Duration = Duration::from_millis(650);
const LONGEST: usize = RATE * 25;
const LEAST: usize = RATE * 35 / 100;

/// What was heard so far in the open sentence. Nothing here depends on how loud the microphone is: speech is what stands out
/// from the quiet of the room, so a headset that whispers works as well as one that shouts.
pub struct Ear { samples: Vec<f32>, recent: Vec<f32>, speech: usize, last_voice: Option<Instant>, noise: f32, loud: f32, dc: f32, start: usize, pub level: f32, pub peak: f32, pub heard: usize, pub zero: usize }
impl Default for Ear { fn default() -> Self { Self { samples: vec![], recent: vec![], speech: 0, last_voice: None, noise: 0.002, loud: 0.001, dc: 0., start: 0, level: 0., peak: 0., heard: 0, zero: 0 } } }
/// What to do with the open sentence now.
#[derive(Debug, PartialEq)] pub enum Heard { Nothing, Growing(Vec<f32>), Finished(Vec<f32>) }

impl Ear {
    /// Takes a short piece (a few ms) of mono sound at 16 kHz.
    pub fn push(&mut self, piece: &[f32], now: Instant) {
        if piece.is_empty() { return }
        // Some microphones stand a little off zero: that is not sound.
        if self.heard == 0 { self.dc = piece.iter().sum::<f32>() / piece.len() as f32; }
        let piece: Vec<f32> = piece.iter().map(|v| { self.dc += (v - self.dc) * 0.002; v - self.dc }).collect(); let (n, secs) = (piece.len(), piece.len() as f32 / RATE as f32);
        let top = piece.iter().fold(0f32, |a, v| a.max(v.abs())); self.zero = if top < 1e-6 { self.zero + n } else { 0 }; self.heard += n; self.peak = self.peak.max(top);
        let rms = (piece.iter().map(|v| v * v).sum::<f32>() / n as f32).sqrt();
        // The quiet of the room: found at once when it gets quieter, believed only slowly when it gets louder.
        if self.start < RATE / 5 { self.start += n; self.noise = if self.start == n { rms } else { self.noise.min(rms) }.clamp(0.00005, 0.01); }
        else if rms < self.noise { self.noise += (rms - self.noise) * (secs / 0.08).min(1.); } else { self.noise *= 1. + secs * 0.12; }
        self.noise = self.noise.clamp(0.00005, 0.03);
        self.loud = (self.loud * (-secs / 5.).exp()).max(if self.start < RATE / 5 { 0. } else { rms }).max(self.noise * 4.).max(0.0006);
        self.level = ((rms - self.noise * 1.6) / (self.loud * 0.7 - self.noise * 1.6).max(0.0002)).clamp(0., 1.).powf(0.6);
        if rms > (self.noise * 3.).max(0.0004) { self.speech += n; self.last_voice = Some(now); }
        self.recent.extend_from_slice(&piece); let over = self.recent.len().saturating_sub(512); self.recent.drain(..over);
        self.samples.extend_from_slice(&piece);
        // Long silence before any speech: only the last half second stays, as a lead-in.
        if self.speech == 0 && self.samples.len() > RATE * 2 { self.samples.drain(..self.samples.len() - RATE / 2); }
    }
    /// The voice split into its tones, deep to high, 0 to 1 each.
    pub fn tones(&self) -> [f32; crate::sound::TONES] { if self.level <= 0.01 || self.recent.len() < 512 { return [0.; crate::sound::TONES] } let k = self.level.sqrt(); crate::sound::voice(&self.recent, RATE as f32, self.loud).map(|v| v * k) }
    /// Numbers for the log when nothing was understood. Never any sound.
    pub fn report(&self) -> String { format!("heard {:.1} s, loudest {:.5}, room {:.5}, speech {:.5}", self.heard as f32 / RATE as f32, self.peak, self.noise, self.loud) }
    pub fn check(&mut self, now: Instant) -> Heard {
        if self.speech < LEAST { return Heard::Nothing }
        if self.last_voice.is_none_or(|t| now.duration_since(t) > SILENCE) || self.samples.len() > LONGEST { return self.close() }
        Heard::Growing(self.samples.clone())
    }
    /// When a voice was last heard.
    pub fn spoke(&self) -> Option<Instant> { self.last_voice }
    /// Ends the open sentence, whatever its length.
    pub fn close(&mut self) -> Heard { let enough = self.speech >= LEAST; self.speech = 0; let s = std::mem::take(&mut self.samples); if enough { Heard::Finished(s) } else { Heard::Nothing } }
}

/// Any rate and number of channels to 16 kHz mono: every output sample is the mean of the input it covers, of one channel.
struct Down { step: f32, at: f32, sum: f32, n: f32, channels: usize, power: Vec<f32> }
impl Down {
    fn new(rate: u32, channels: u16) -> Self { Self { step: RATE as f32 / rate as f32, at: 0., sum: 0., n: 0., channels: channels.max(1) as usize, power: vec![0.; channels.max(1) as usize] } }
    fn run(&mut self, data: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(data.len() / self.channels);
        // The channel that carries the voice: a mean of both loses it when one is empty or turned round.
        for frame in data.chunks(self.channels) { for (p, v) in self.power.iter_mut().zip(frame) { *p += (v * v - *p) * 0.0002; } }
        let best = (1..self.channels).fold(0, |b, i| if self.power[i] > self.power[b] * 1.5 { i } else { b });
        for frame in data.chunks(self.channels) { self.sum += frame.get(best).copied().unwrap_or(0.); self.n += 1.; self.at += self.step; while self.at >= 1. { self.at -= 1.; out.push(if self.n > 0. { self.sum / self.n } else { *out.last().unwrap_or(&0.) }); self.sum = 0.; self.n = 0.; } }
        out
    }
}

/// Notices a microphone that no longer gives sound: `look` says why it should be opened again.
struct Watch { heard: usize, moved: Instant, asked: bool }
impl Watch {
    fn new(now: Instant) -> Self { Self { heard: 0, moved: now, asked: false } }
    fn look(&mut self, heard: usize, zero: usize, broke: bool, now: Instant) -> Option<&'static str> {
        if heard != self.heard { self.heard = heard; self.moved = now; } if zero == 0 { self.asked = false; }
        if broke { return Some("stopped") } if now.duration_since(self.moved) > Duration::from_millis(1500) { return Some("went quiet") }
        // Nothing but zeros: worth one new try. A muted headset gives zeros too, so not again until there was sound.
        if zero > RATE * 2 && !self.asked { self.asked = true; return Some("gave only silence") } None
    }
}
/// Open while it lives; dropping it closes the microphone.
pub struct Mic { pub ear: Arc<Mutex<Ear>>, _open: Option<mpsc::Sender<()>>, _play: Option<Arc<()>>, level: Arc<std::sync::atomic::AtomicU32> }
/// How loud a piece is, 0 to 1, on the scale a person hears.
fn loudness(d: &[f32]) -> f32 { if d.is_empty() { return 0. } let rms = (d.iter().map(|v| v * v).sum::<f32>() / d.len() as f32).sqrt(); ((20. * rms.max(1e-6).log10() + 60.) / 50.).clamp(0., 1.) }
fn name_of(d: &cpal::Device) -> Option<String> { d.description().ok().map(|d| d.name().to_string()) }
/// The microphones that are connected, by name. Asks Windows: call it off the UI thread.
pub fn names() -> Vec<String> { let mut out: Vec<String> = cpal::default_host().input_devices().map(|l| l.filter_map(|d| name_of(&d)).collect()).unwrap_or_default(); out.sort(); out.dedup(); out }
impl Mic {
    pub fn level(&self) -> f32 { f32::from_bits(self.level.load(std::sync::atomic::Ordering::Relaxed)) }
    /// The chosen microphone, or the system default when there is none or it is not connected.
    pub fn open(wanted: &str) -> anyhow::Result<Self> {
        let ear = Arc::new(Mutex::new(Ear::default()));
        // Tests speak from a file, so they never open the real microphone.
        if let Some(f) = std::env::var_os("DISPATCH_NATIVE_MIC_FILE") { return Self::play(std::fs::read(f)?, ear) }
        let level = Arc::new(AtomicU32::new(0)); let (closed, over) = mpsc::channel::<()>(); let (ready, is_ready) = mpsc::channel(); let (e, l, wanted) = (ear.clone(), level.clone(), wanted.to_string());
        std::thread::spawn(move || Self::keep(&wanted, &e, &l, ready, over));
        is_ready.recv_timeout(Duration::from_secs(8)).map_err(|_| anyhow::anyhow!("it did not answer. Is another program using it?"))??; Ok(Self { ear, _open: Some(closed), _play: None, level })
    }
    /// Holds the microphone open until `over` hangs up. Windows may end a stream (the headset reconnects, another program takes it, the
    /// default changes) or leave it open and silent: then it is opened again, so nobody has to switch the microphone off and on.
    fn keep(wanted: &str, ear: &Arc<Mutex<Ear>>, level: &Arc<AtomicU32>, ready: mpsc::Sender<anyhow::Result<()>>, over: mpsc::Receiver<()>) {
        let bad = Arc::new(AtomicBool::new(false)); let mut stream = match Self::connect(wanted, ear, level, &bad) { Ok(s) => { if ready.send(Ok(())).is_err() { return } Some(s) } Err(e) => { let _ = ready.send(Err(e)); return } };
        let mut watch = Watch::new(Instant::now()); let mut told = 0;
        while let Err(mpsc::RecvTimeoutError::Timeout) = over.recv_timeout(Duration::from_millis(200)) {
            let (heard, zero) = ear.lock().map(|e| (e.heard, e.zero)).unwrap_or_default(); let Some(why) = watch.look(heard, zero, bad.swap(false, Ordering::Relaxed), Instant::now()) else { continue };
            drop(stream.take()); let r = Self::connect(wanted, ear, level, &bad); if told < 5 { told += 1; log(&format!("the microphone {why}, opened again{}", r.as_ref().err().map(|e| format!(": {e}")).unwrap_or_default())); }
            stream = r.ok(); bad.store(false, Ordering::Relaxed); watch.moved = Instant::now();
        }
    }
    fn connect(wanted: &str, ear: &Arc<Mutex<Ear>>, level: &Arc<AtomicU32>, bad: &Arc<AtomicBool>) -> anyhow::Result<cpal::Stream> {
        let device = { let h = cpal::default_host(); let own = if wanted.is_empty() { None } else { h.input_devices().ok().and_then(|mut l| l.find(|d| name_of(d).as_deref() == Some(wanted))) }; own.or_else(|| h.default_input_device()) }.ok_or_else(|| anyhow::anyhow!("no microphone was found"))?;
        let found = device.default_input_config()?; let format = found.sample_format(); let config: cpal::StreamConfig = found.into(); let mut down = Down::new(config.sample_rate, config.channels); let e = ear.clone();
        let l2 = level.clone(); let broke = bad.clone();
        let mut take = move |d: &[f32]| { let s = down.run(d); l2.store(loudness(&s).to_bits(), std::sync::atomic::Ordering::Relaxed); if let Ok(mut e) = e.lock() { e.push(&s, Instant::now()); } }; let bad = move |e: cpal::Error| if !matches!(e.kind(), cpal::ErrorKind::Xrun) { log(&format!("the microphone stopped: {e}")); broke.store(true, Ordering::Relaxed); };
        let stream = match format {
            SampleFormat::F32 => device.build_input_stream(config, move |d: &[f32], _: &_| take(d), bad, None)?,
            SampleFormat::I16 => device.build_input_stream(config, move |d: &[i16], _: &_| take(&d.iter().map(|v| *v as f32 / 32768.).collect::<Vec<_>>()), bad, None)?,
            SampleFormat::I32 => device.build_input_stream(config, move |d: &[i32], _: &_| take(&d.iter().map(|v| *v as f32 / 2147483648.).collect::<Vec<_>>()), bad, None)?,
            f => anyhow::bail!("this microphone's sound format ({f}) is not supported"),
        };
        stream.play()?; Ok(stream)
    }
    fn play(file: Vec<u8>, ear: Arc<Mutex<Ear>>) -> anyhow::Result<Self> {
        let at = file.windows(4).position(|w| w == b"data").ok_or_else(|| anyhow::anyhow!("not a WAV file"))? + 8; let sound: Vec<f32> = file[at..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.).collect();
        let level = Arc::new(std::sync::atomic::AtomicU32::new(0)); let l2 = level.clone(); let (e, on) = (ear.clone(), Arc::new(())); let alive = Arc::downgrade(&on);
        std::thread::spawn(move || { let mut i = 0; while alive.upgrade().is_some() { let end = (i + 320).min(sound.len()); let piece = if i < end { sound[i..end].to_vec() } else { vec![0.; 320] }; i = end; l2.store(loudness(&piece).to_bits(), std::sync::atomic::Ordering::Relaxed); if let Ok(mut e) = e.lock() { e.push(&piece, Instant::now()); } std::thread::sleep(Duration::from_millis(20)); } });
        Ok(Self { ear, _open: None, _play: Some(on), level })
    }
}

/// One line per use in ~/.dispatch/voice.log: only how loud it was, never what was said.
pub fn log(line: &str) { use std::io::Write as _; let f = crate::core::own_files().join("voice.log"); if std::fs::metadata(&f).is_ok_and(|m| m.len() > 100_000) { let _ = std::fs::remove_file(&f); } if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) { let _ = writeln!(f, "{} {line}", jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S")); } }

/// The sound as a WAV file, the way the core takes it.
pub fn wav(samples: &[f32]) -> Vec<u8> {
    let n = samples.len() as u32 * 2; let top = samples.iter().fold(0f32, |a, v| a.max(v.abs())); let gain = if top > 0.00005 { (0.8 / top).clamp(1., 400.) } else { 1. }; // a quiet voice is turned up for the one who writes it down
    let mut v = Vec::with_capacity(44 + n as usize); let r = RATE as u32;
    v.extend(b"RIFF"); v.extend((36 + n).to_le_bytes()); v.extend(b"WAVEfmt "); v.extend(16u32.to_le_bytes()); v.extend(1u16.to_le_bytes()); v.extend(1u16.to_le_bytes()); v.extend(r.to_le_bytes()); v.extend((r * 2).to_le_bytes()); v.extend(2u16.to_le_bytes()); v.extend(16u16.to_le_bytes()); v.extend(b"data"); v.extend(n.to_le_bytes());
    for s in samples { v.extend((((s * gain).clamp(-1., 1.) * 32767.) as i16).to_le_bytes()); } v
}
/// Spoken words put into the text at a byte position, with a space where one is missing. Returns the text and the new position.
pub fn put(base: &str, at: usize, add: &str) -> (String, usize) {
    let at = (0..=at.min(base.len())).rev().find(|i| base.is_char_boundary(*i)).unwrap_or(0); let add = add.trim(); if add.is_empty() { return (base.into(), at) } let (a, b) = base.split_at(at); let gap = if a.is_empty() || a.ends_with(char::is_whitespace) { "" } else { " " };
    let head = format!("{a}{gap}{add}"); let n = head.len(); (head + b, n)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(a: f32, n: usize) -> Vec<f32> { (0..n).map(|i| a * 1.41 * (i as f32 * std::f32::consts::TAU / 32.).sin()).collect() }
    #[test] fn speech_then_silence_makes_a_sentence() {
        let mut e = Ear::default(); let t = Instant::now(); let loud = tone(0.3, 320); let quiet = vec![0.; 320];
        for _ in 0..300 { e.push(&quiet, t); } assert_eq!(e.check(t), Heard::Nothing); assert!(e.samples.len() <= RATE * 2, "silence is not kept");
        for _ in 0..30 { e.push(&loud, t); } assert!(matches!(e.check(t + Duration::from_millis(100)), Heard::Growing(_)));
        let Heard::Finished(s) = e.check(t + Duration::from_millis(900)) else { panic!("silence ends it") }; assert!(s.len() > 30 * 320); assert_eq!(e.check(t + Duration::from_secs(2)), Heard::Nothing);
    }
    #[test] fn a_quiet_voice_moves_the_wave() { for loud in [0.0015f32, 0.01, 0.3] { let mut e = Ear::default(); let t = Instant::now(); for _ in 0..200 { e.push(&tone(loud / 30., 160), t); } assert!(e.level < 0.15, "{}", e.level); for _ in 0..20 { e.push(&tone(loud, 160), t); } assert!(e.level > 0.8, "{}", e.level); } }
    #[test] fn a_very_quiet_microphone_is_understood_too() { for (voice, room) in [(0.0012f32, 0.0001f32), (0.2, 0.01)] { let mut e = Ear::default(); let t = Instant::now(); let wave = |a: f32| (0..160).map(|i| 0.01 + a * 1.4 * (i as f32 * std::f32::consts::TAU / 32.).sin()).collect::<Vec<_>>(); for _ in 0..300 { e.push(&wave(room), t); } assert_eq!(e.check(t), Heard::Nothing, "a room is not speech"); for _ in 0..60 { e.push(&wave(voice), t); } assert!(matches!(e.check(t), Heard::Growing(_))); assert!(e.tones().iter().any(|v| *v > 0.5)); for _ in 0..90 { e.push(&wave(room), t + Duration::from_secs(1)); } assert!(matches!(e.check(t + Duration::from_secs(1)), Heard::Finished(_))); } }
    #[test] fn the_channel_with_the_voice_is_taken() { let mut d = Down::new(16_000, 2); let x: Vec<f32> = (0..32_000).map(|i| if i % 2 == 0 { 0. } else { 0.4 }).collect(); assert!(*d.run(&[x.clone(), x].concat()).last().unwrap() > 0.39); }
    #[test] fn any_microphone_becomes_16_khz_mono() { let mut d = Down::new(48_000, 2); let out = d.run(&vec![0.5; 96_000]); assert!((out.len() as i32 - 16_000).abs() <= 1, "{}", out.len()); assert!(out.iter().all(|v| (v - 0.5).abs() < 1e-5)); let mut d = Down::new(44_100, 1); assert!((d.run(&vec![0.1; 44_100]).len() as i32 - 16_000).abs() <= 2); }
    #[test] fn a_microphone_that_stops_is_opened_again() {
        let t = Instant::now(); let mut w = Watch::new(t); let at = |ms| t + Duration::from_millis(ms); assert_eq!(w.look(100, 0, false, at(200)), None); assert_eq!(w.look(100, 0, false, at(1000)), None); assert_eq!(w.look(100, 0, false, at(1800)), Some("went quiet"));
        let mut w = Watch::new(t); assert_eq!(w.look(1, 0, true, t), Some("stopped")); assert_eq!(w.look(2, RATE * 3, false, t), Some("gave only silence")); assert_eq!(w.look(3, RATE * 9, false, t), None, "a muted headset is left alone"); w.look(4, 0, false, t); assert!(w.look(5, RATE * 3, false, t).is_some());
    }
    #[test] fn words_go_where_the_cursor_was() { assert_eq!(put("", 0, " merhaba "), ("merhaba".into(), 7)); assert_eq!(put("şu dosya", 3, "eski"), ("şu eski dosya".into(), 8)); assert_eq!(put("bak", 3, "şuna").0, "bak şuna"); assert_eq!(put("bak", 3, " "), ("bak".into(), 3)); }
    #[test] fn the_wav_has_a_right_header() { let w = wav(&[0., 1., -1.]); assert_eq!(w.len(), 50); assert_eq!(&w[..4], b"RIFF"); assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 6); }
}
