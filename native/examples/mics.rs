//! The microphones Windows knows and their formats. Nothing is recorded: cargo run --example mics
use cpal::traits::{DeviceTrait, HostTrait};
fn main() {
    let h = cpal::default_host(); let name = |d: &cpal::Device| d.description().map(|d| format!("{} | {:?}", d.name(), d)).unwrap_or_default();
    println!("default: {}", h.default_input_device().map(|d| name(&d)).unwrap_or_default());
    for d in h.input_devices().unwrap() { println!("{}\n   {:?}", name(&d), d.default_input_config()); }
}
