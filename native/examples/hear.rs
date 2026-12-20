//! What Windows plays now, in numbers: cargo run --example hear
#[cfg(windows)] use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(windows)] use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as M;
#[cfg(windows)] fn main() -> windows::core::Result<()> {
    let h = cpal::default_host(); let d = h.default_output_device().unwrap(); println!("out: {:?} {:?}", d.description().map(|x| x.name().to_string()), d.default_output_config());
    for o in h.output_devices().unwrap() { println!("  {:?} {:?}", o.description().map(|x| x.name().to_string()), o.default_output_config().map(|c| (c.channels(), c.sample_rate(), c.sample_format()))); }
    let m = M::RequestAsync()?.join()?; for s in m.GetSessions()? { let t = s.GetTimelineProperties()?; println!("{} {:?} start {} end {} pos {} max {} upd {}", s.SourceAppUserModelId()?, s.GetPlaybackInfo()?.PlaybackStatus()?, t.StartTime()?.Duration, t.EndTime()?.Duration, t.Position()?.Duration, t.MaxSeekTime()?.Duration, t.LastUpdatedTime()?.UniversalTime); }
    for o in h.output_devices().unwrap() {
        let c = o.default_output_config().unwrap(); let got = std::sync::Arc::new(std::sync::Mutex::new((0usize, 0f32, 0f32, vec![])));  let g = got.clone(); let e = std::sync::Arc::new(std::sync::Mutex::new(String::new())); let e2 = e.clone();
        let s = o.build_input_stream(c.into(), move |x: &[f32], _: &_| { let mut g = g.lock().unwrap(); g.0 += 1; g.1 = x.iter().fold(g.1, |a, v| a.max(v.abs())); g.2 = x.len() as f32; g.3.push(std::time::Instant::now()); }, move |x| *e2.lock().unwrap() = x.to_string(), None);
        match s { Ok(s) => { println!("play {:?}", s.play()); std::thread::sleep(std::time::Duration::from_secs(2)); let g = got.lock().unwrap(); let gap = g.3.windows(2).map(|w| (w[1] - w[0]).as_millis()).max(); println!("{:?}: {} pieces of {} peak {} longest gap {gap:?} ms err {:?}", o.description().map(|x| x.name().to_string()), g.0, g.2, g.1, e.lock().unwrap()); } Err(x) => println!("no: {x}") }
    }
    Ok(())
}

#[cfg(not(windows))] fn main() { eprintln!("Windows only."); }
