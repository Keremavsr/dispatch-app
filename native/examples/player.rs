//! A muted player with two songs and two covers, for testing the music panel without touching the user's own music:
//! cargo run --example player -- <folder with s1.wav c1.png s2.wav c2.png>
#[cfg(windows)] use std::time::{Duration, Instant, SystemTime};
#[cfg(windows)] use windows::{Media::{Core::MediaSource, MediaPlaybackType, Playback::{MediaPlaybackItem, MediaPlaybackList, MediaPlayer}}, Storage::{StorageFile, Streams::RandomAccessStreamReference}, core::HSTRING};
#[cfg(windows)] fn main() -> windows::core::Result<()> {
    let dir = std::fs::canonicalize(std::env::args().nth(1).expect("a folder")).unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string(); let list = MediaPlaybackList::new()?;
    for n in 1..=2 {
        let file = |x: String| StorageFile::GetFileFromPathAsync(&HSTRING::from(format!("{dir}\\{x}")))?.join(); let i = MediaPlaybackItem::Create(&MediaSource::CreateFromStorageFile(&file(format!("s{n}.wav"))?)?)?;
        let p = i.GetDisplayProperties()?; p.SetType(MediaPlaybackType::Music)?; p.MusicProperties()?.SetTitle(&HSTRING::from(format!("Deneme {n}")))?; p.MusicProperties()?.SetArtist(&HSTRING::from(format!("Sanatçı {n}")))?; p.SetThumbnail(&RandomAccessStreamReference::CreateFromFile(&file(format!("c{n}.png"))?)?)?; i.ApplyDisplayProperties(&p)?; list.Items()?.Append(&i)?;
    }
    let m = MediaPlayer::new()?; m.SetIsMuted(true)?; m.SetSource(&list)?; let (start, mut was) = (Instant::now(), String::new());
    while start.elapsed() < Duration::from_secs(100) {
        let now = format!("{:?} {}", m.PlaybackSession()?.PlaybackState()?.0, list.CurrentItemIndex()?); if now != was { println!("{} {now}", SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis()); was = now; } std::thread::sleep(Duration::from_millis(4));
    }
    Ok(())
}

#[cfg(not(windows))] fn main() { eprintln!("Windows only."); }
