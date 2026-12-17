// The program carries its icon itself, so a build started by hand shows it in the taskbar too (the installer sets it as well).
fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() { let mut r = winresource::WindowsResource::new(); r.set_icon_with_id("assets/app.ico", "1"); if let Err(e) = r.compile() { println!("cargo:warning=no icon: {e}"); } }
}
