//! What the computer plays right now, as bars. It listens to the speakers only while the music panel is open and keeps nothing
//! but the last moment: the last 256 samples become 64 bars, from the deepest tones at the left to the highest at the right.
use cpal::{SampleFormat, traits::{DeviceTrait, HostTrait, StreamTrait}};
use std::{f32::consts::TAU, sync::{Arc, Mutex}, time::{Duration, Instant}};

const N: usize = 256;
pub const STEPS: usize = N / 2;
pub const BARS: usize = 64;
struct Heard { last: Vec<f32>, at: Instant, rate: f32, broken: bool }
/// Listens in a thread of its own for as long as it lives. Windows ends such a stream whenever the speakers change, a headset
/// comes back or its microphone opens; then it is simply opened again.
pub struct Sound { heard: Arc<Mutex<Heard>> }
impl Sound {
    pub fn new() -> Self {
        let heard = Arc::new(Mutex::new(Heard { last: vec![0.; N], at: Instant::now(), rate: 48_000., broken: false })); let weak = Arc::downgrade(&heard);
        std::thread::spawn(move || {
            let name = |d: &cpal::Device| d.description().ok().map(|d| d.name().to_string()); let (mut stream, mut on, mut opened): (Option<cpal::Stream>, Option<String>, Instant) = (None, None, Instant::now());
            loop {
                let Some(h) = weak.upgrade() else { return }; let device = cpal::default_host().default_output_device(); let now = device.as_ref().and_then(name);
                let (quiet, broken) = h.lock().map(|h| (h.at.elapsed(), h.broken)).unwrap_or_default();
                if stream.is_none() || broken || now != on || (quiet > Duration::from_secs(3) && opened.elapsed() > Duration::from_secs(3)) {
                    drop(stream.take()); if let Ok(mut h) = h.lock() { h.broken = false; } stream = device.and_then(|d| open(&d, &h).ok()); on = now; opened = Instant::now();
                }
                drop(h); std::thread::sleep(Duration::from_millis(600));
            }
        });
        Self { heard }
    }
    /// How strong each of 128 steps of tone is now, as the browser's analyser gives them.
    pub fn tones(&self) -> [f32; STEPS] {
        // Windows says nothing at all while nothing plays: old samples are silence then.
        let now = self.heard.lock().ok().filter(|b| b.at.elapsed() < Duration::from_millis(120) && b.last.len() == N).map(|b| b.last.clone()); now.map_or([0.; STEPS], |x| tones(&x))
    }
}
fn open(d: &cpal::Device, heard: &Arc<Mutex<Heard>>) -> anyhow::Result<cpal::Stream> {
    let found = d.default_output_config()?; let format = found.sample_format(); let config: cpal::StreamConfig = found.into(); let ch = config.channels.max(1) as usize; if let Ok(mut h) = heard.lock() { h.rate = config.sample_rate as f32; }
    // At 96 kHz every second sample is enough: the same stretch of time, the same deep tones.
    let skip = (config.sample_rate as usize / 48_000).max(1); if let Ok(mut h) = heard.lock() { h.rate /= skip as f32; }
    let h = Arc::downgrade(heard); let take = move |mono: &mut dyn Iterator<Item = f32>| if let Some(h) = h.upgrade() && let Ok(mut b) = h.lock() { b.last.extend(mono.step_by(skip)); let over = b.last.len().saturating_sub(N); b.last.drain(..over); b.at = Instant::now(); };
    let h = Arc::downgrade(heard); let fail = move |e: cpal::Error| if !matches!(e.kind(), cpal::ErrorKind::Xrun) && let Some(h) = h.upgrade() && let Ok(mut h) = h.lock() { h.broken = true; };
    let stream = match format {
        SampleFormat::F32 => d.build_input_stream(config, move |x: &[f32], _: &_| take(&mut x.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32)), fail, None)?,
        SampleFormat::I16 => d.build_input_stream(config, move |x: &[i16], _: &_| take(&mut x.chunks(ch).map(|c| c.iter().map(|v| *v as f32 / 32768.).sum::<f32>() / ch as f32)), fail, None)?,
        SampleFormat::I32 => d.build_input_stream(config, move |x: &[i32], _: &_| take(&mut x.chunks(ch).map(|c| c.iter().map(|v| *v as f32 / 2147483648.).sum::<f32>() / ch as f32)), fail, None)?,
        f => anyhow::bail!("sound format {f}"),
    };
    stream.play()?; Ok(stream)
}
/// The usual fast Fourier transform, in place.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len(); let mut j = 0; for i in 1..n { let mut bit = n >> 1; while j & bit != 0 { j ^= bit; bit >>= 1; } j |= bit; if i < j { re.swap(i, j); im.swap(i, j); } }
    let mut len = 2; while len <= n { let a = -TAU / len as f32; for s in (0..n).step_by(len) { for k in 0..len / 2 { let (sin, cos) = (a * k as f32).sin_cos(); let (p, q) = (s + k, s + k + len / 2); let (x, y) = (re[q] * cos - im[q] * sin, re[q] * sin + im[q] * cos); re[q] = re[p] - x; im[q] = im[p] - y; re[p] += x; im[p] += y; } } len <<= 1; }
}
fn tones(x: &[f32]) -> [f32; STEPS] {
    let n = x.len() as f32; let mut re: Vec<f32> = x.iter().enumerate().map(|(i, v)| { let a = TAU * i as f32 / n; v * (0.42 - 0.5 * a.cos() + 0.08 * (2. * a).cos()) }).collect(); let mut im = vec![0.; x.len()]; fft(&mut re, &mut im); std::array::from_fn(|k| (re[k] * re[k] + im[k] * im[k]).sqrt() / n)
}
/// The height of every bar, the same picture as in the old app: from -100 to -30 dB, more bars for the deep tones.
pub fn bars(t: &[f32; STEPS]) -> [f32; BARS] { std::array::from_fn(|i| { let k = ((i as f32 / BARS as f32).powf(1.6) * 100.) as usize + 1; ((20. * t[k].max(1e-9).log10() + 100.) / 70.).clamp(0., 1.) }) }
pub const TONES: usize = 20;
/// A voice as tones from 90 to 4500 Hz, measured against how loud the speaker is (`loud`), so every voice fills the height.
pub fn voice(x: &[f32], rate: f32, loud: f32) -> [f32; TONES] {
    let n = x.len(); let mut re: Vec<f32> = x.iter().enumerate().map(|(i, v)| v * (0.5 - 0.5 * (TAU * i as f32 / n as f32).cos())).collect(); let mut im = vec![0.; n]; fft(&mut re, &mut im);
    let size = |k: usize| (re[k] * re[k] + im[k] * im[k]).sqrt() * 4. / n as f32; let edge = |i: f32| 90. * 50f32.powf(i / TONES as f32) * n as f32 / rate;
    std::array::from_fn(|i| { let (a, b) = (edge(i as f32), edge(i as f32 + 1.)); let m = (a.round() as usize..=b.round() as usize).map(|k| size(k.clamp(1, n / 2 - 1))).fold(0., f32::max); let db = 20. * (m / loud).max(1e-6).log10() + 16. * i as f32 / TONES as f32; ((db + 24.) / 24.).clamp(0., 1.) })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_tone_lifts_its_own_bar() {
        let of = |hz: f32| bars(&tones(&(0..N).map(|i| 0.5 * (TAU * hz * i as f32 / 48_000.).sin()).collect::<Vec<_>>())); let best = |hz| { let b = of(hz); (0..BARS).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap() };
        assert!(best(200.) < 6 && (8..20).contains(&best(2000.)) && best(12_000.) > 40, "{} {} {}", best(200.), best(2000.), best(12_000.)); assert!(bars(&tones(&[0.; N])).iter().all(|v| *v == 0.));
    }
}
