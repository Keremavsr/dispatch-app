#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
extern crate gpui_kit as gpui;
mod assets; mod back; mod brain; mod core; mod desk; mod mic; mod media; mod sound; mod model; mod motion; mod native; mod pic; mod term; mod theme; mod shell; mod lang; mod ui; mod zoom;
use gpui_kit::*;
use std::time::Instant;

fn main() {
    if back::fake::answer() { return }
    #[cfg(feature = "ui-driver")] if back::answer() { return }
    if let Some(code) = back::proxy_tunnel::run().or_else(back::pty::end_console).or_else(back::mcp::run) { std::process::exit(code) }
    if let Some(code) = desk::picture() { std::process::exit(code) }
    if let Some(code) = shell::as_node() { std::process::exit(code) }
    let start = Instant::now(); if !shell::first() { return } lang::load();
    // What went wrong is written down before the window is gone: the last ten, in crash.log next to the settings.
    let usual = std::panic::take_hook(); std::panic::set_hook(Box::new(move |p| {
        let f = core::own_files().join("crash.log"); let old = std::fs::read_to_string(&f).unwrap_or_default(); let new = format!("{} {} {p}\n{}\n=====\n", jiff::Zoned::now(), env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture());
        let kept: Vec<&str> = old.split("=====\n").filter(|x| !x.trim().is_empty()).collect(); let kept = kept[kept.len().saturating_sub(9)..].iter().map(|x| format!("{x}=====\n")).collect::<String>(); let _ = std::fs::write(&f, kept + &new); usual(p);
    }));
    gpui_kit::application().with_assets(assets::Source).run(move |cx| {
        gpui_kit::init(cx); theme::load(cx).expect("the built-in theme is valid");
        cx.bind_keys([KeyBinding::new("ctrl-b", ui::ToggleSide, None), KeyBinding::new("ctrl-t", ui::ToggleTerminal, None), KeyBinding::new("ctrl-k", ui::ToggleSearch, None), KeyBinding::new("ctrl-q", ui::Quit, None)]);
        cx.on_action(|_: &ui::Quit, cx| cx.quit()); cx.on_app_quit(|_| { desk::close(); async {} }).detach(); cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit() }).detach();
        // Tests open the window off screen and leave the keyboard with whatever the user is doing.
        let quiet = std::env::var_os("DISPATCH_NATIVE_QUIET").is_some();
        let options = WindowOptions { focus: !quiet, window_bounds: if quiet { Some(WindowBounds::Windowed(Bounds::new(point(px(-4000.), px(100.)), size(px(1440.), px(900.))))) } else { Some(WindowBounds::centered(None, size(px(1440.), px(900.)), cx)) }, window_min_size: Some(size(px(900.), px(600.))), titlebar: Some(TitlebarOptions { title: Some("Dispatch".into()), appears_transparent: true, traffic_light_position: None }), ..Default::default() };
        gpui_kit::open_window(options, cx, move |window, cx| {
            window.on_next_frame(move |_, _| { let ms = start.elapsed().as_millis(); let _ = std::fs::write(core::own_files().join("first-frame-ms"), ms.to_string()); });
            let ui: serde_json::Value = std::fs::read(core::home().join(".dispatch/ui.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default(); shell::begin(window, cx); zoom::begin(window, zoom::known(ui["zoom"].as_f64().unwrap_or(1.)));
            cx.new(|cx| ui::Shell::new(window, cx))
        }).detach_and_log_err(cx);
    });
}
