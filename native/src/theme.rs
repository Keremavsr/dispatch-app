//! Themes are data: one JSON file holds every colour, font, radius and timing. The interface only asks for tokens
//! (`t(cx).surface`), so a new look is a new file in assets/themes or in ~/.dispatch/themes, not new code.
use gpui_kit::*;
use serde::Deserialize;
use std::{collections::HashMap, sync::Arc, time::Duration};

#[derive(Deserialize)]
struct File { id: String, name: String, colors: HashMap<String, String>, cards: Vec<String>, agents: Vec<String>, ansi: Vec<String>, fonts: Fonts, shape: Shape, motion: Motion }
#[derive(Deserialize, Clone)]
pub struct Fonts { pub ui: SharedString, pub mono: SharedString, pub display: SharedString }
#[derive(Deserialize, Clone, Copy)]
pub struct Shape { pub sm: f32, pub md: f32, pub lg: f32, pub gutter: f32 }
#[derive(Deserialize, Clone, Copy)]
pub struct Motion { pub fast: u64, pub base: u64, pub slow: u64, pub curve: [f32; 4], pub spring: [f32; 3] }

macro_rules! tokens { ($($name:ident),* $(,)?) => {
    #[derive(Clone)]
    pub struct Theme { pub id: String, pub name: String, $(pub $name: Hsla,)* pub cards: Vec<Hsla>, pub agents: Vec<Hsla>, pub ansi: Vec<Hsla>, pub fonts: Fonts, pub shape: Shape, pub motion: Motion }
    impl Theme {
        pub fn parse(json: &str) -> anyhow::Result<Self> {
            let f: File = serde_json::from_str(json)?;
            Ok(Self { $($name: hex(f.colors.get(stringify!($name)).ok_or_else(|| anyhow::anyhow!("theme {}: colour {} is missing", f.id, stringify!($name)))?)?,)*
                cards: list(&f.cards)?, agents: list(&f.agents)?, ansi: list(&f.ansi)?, id: f.id, name: f.name, fonts: f.fonts, shape: f.shape, motion: f.motion })
        }
    }
} }
tokens!(bg, surface, raised, overlay, hover, selected, line, line_strong, text, text_2, text_3, on_primary, primary, danger, focus, working, waiting, idle, diff_add, diff_del, link, term_bg, term_fg, term_cursor, term_selection, card_ink, card_front, switch_on);

fn hex(s: &str) -> anyhow::Result<Hsla> { let v = u32::from_str_radix(s.trim_start_matches('#'), 16).map_err(|_| anyhow::anyhow!("not a colour: {s}"))?; Ok(rgb(v).into()) }
fn list(v: &[String]) -> anyhow::Result<Vec<Hsla>> { v.iter().map(|s| hex(s)).collect() }

#[derive(Clone)]
pub struct Active(pub Arc<Theme>);
impl Global for Active {}
pub fn t(cx: &App) -> Arc<Theme> { cx.global::<Active>().0.clone() }

impl Theme {
    pub fn agent(&self, name: &str) -> Hsla { if name == "you" { return self.text } let h = name.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)); self.agents[h % self.agents.len()] }
    pub fn fast(&self) -> Duration { Duration::from_millis(self.motion.fast) }
    pub fn base(&self) -> Duration { Duration::from_millis(self.motion.base) }
    pub fn slow(&self) -> Duration { Duration::from_millis(self.motion.slow) }
}

/// Makes a theme the active one and hands its colours to the GPUI Kit components (inputs, scrollbars, markdown).
pub fn apply(theme: Theme, cx: &mut App) {
    use gpui_kit::component::{Theme as Kit, ThemeMode};
    Kit::change(ThemeMode::Dark, None, cx);
    let k = theme.clone();
    Kit::update(cx, move |kit| {
        kit.font_family = k.fonts.ui.clone(); kit.mono_font_family = k.fonts.mono.clone(); kit.font_size = px(14.);
        kit.radius = px(k.shape.sm); kit.radius_lg = px(k.shape.md);
        { let mut h = (*kit.highlight_theme).clone(); h.style.editor_background = Some(k.bg); h.style.editor_gutter_background = Some(k.bg); h.style.editor_foreground = Some(k.text); h.style.editor_active_line = Some(k.surface); h.style.editor_line_number = Some(k.text_3); h.style.editor_active_line_number = Some(k.text_2); kit.highlight_theme = Arc::new(h); }
        let c = &mut kit.colors;
        c.background = k.surface; c.foreground = k.text; c.muted = k.raised; c.muted_foreground = k.text_2; c.border = k.line_strong; c.input = k.line_strong;
        c.primary = k.primary; c.primary_foreground = k.on_primary; c.caret = k.text; c.selection = k.focus.opacity(0.45); c.link = k.link; c.ring = k.line_strong;
        c.popover = k.overlay; c.popover_foreground = k.text; c.accent = k.hover; c.accent_foreground = k.text; c.secondary = k.raised; c.secondary_foreground = k.text;
        c.scrollbar = transparent_black(); c.scrollbar_thumb = k.selected; c.scrollbar_thumb_hover = k.text_3;
    });
    cx.set_global(Active(Arc::new(theme)));
    cx.refresh_windows();
}

pub fn load(cx: &mut App) -> anyhow::Result<()> {
    cx.text_system().add_fonts(crate::assets::Files::fonts())?;
    apply(Theme::parse(include_str!("../assets/themes/courier.json"))?, cx);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test] fn the_default_theme_has_every_token() { let t = Theme::parse(include_str!("../assets/themes/courier.json")).unwrap(); assert_eq!(t.ansi.len(), 16); assert_eq!(t.id, "courier"); }
    #[::core::prelude::v1::test] fn a_missing_colour_is_named() { let e = Theme::parse(&include_str!("../assets/themes/courier.json").replace("\"bg\"", "\"xx\"")).err().unwrap().to_string(); assert!(e.contains("bg"), "{e}"); }
}
