//! Pages that list something the core knows. A page is a description (`Spec`): which call, and how one item reads.
use super::kit::*;
use crate::{model::Store, motion::{self, Soft as _}, theme::t};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde_json::Value;

pub struct Line { pub title: String, pub note: String, pub meta: String, pub icon: Option<String> }
pub struct Section { pub title: &'static str, pub channel: &'static str, pub items: fn(&Value) -> Vec<Line> }
pub struct Spec { pub id: &'static str, pub label: &'static str, pub art: &'static str, pub title: &'static str, pub sections: &'static [Section] }

pub fn provider_name(id: &str) -> &'static str { match id { "claude" => "Claude Code", "codex" => "Codex", "antigravity" => "Antigravity", "opencode" => "OpenCode", "qoder" => "Qoder", "gemini" => "Gemini CLI", "copilot" => "GitHub Copilot", _ => "Local AI" } }
fn s(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn many(v: &Value, f: impl Fn(&Value) -> Line) -> Vec<Line> { v.as_array().map(|a| a.iter().map(f).collect()).unwrap_or_default() }
fn line(title: String, note: String, meta: String) -> Line { Line { title, note, meta, icon: None } }
fn group(v: &Value, key: &str, f: impl Fn(&Value) -> Line) -> Vec<Line> { many(if v.is_array() { v } else { &v[key] }, f) }

pub static PAGES: &[Spec] = &[
    Spec { id: "home", label: "Home", art: "home", title: "Operations", sections: &[Section { title: "Continue", channel: "operations:list", items: |v| many(v, |o| line(s(o, "name"), o["agents"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default(), s(o, "created").chars().take(10).collect())) }] },
    Spec { id: "chat", label: "Chat", art: "chat", title: "Chat", sections: &[] },
    Spec { id: "overview", label: "Overview", art: "overview", title: "Overview", sections: &[Section { title: "Tasks", channel: "tasks:list", items: |v| many(v, |x| line(s(x, "title"), format!("{} for {}", s(x, "agent"), s(x, "lead")), s(x, "status"))) }, Section { title: "Schedules", channel: "schedules:list", items: |v| many(v, |x| line(s(x, "title"), s(x, "why"), format!("{} {}", s(x, "time"), s(x, "status")))) }] },
    Spec { id: "providers", label: "Providers", art: "providers", title: "Providers", sections: &[Section { title: "Installed", channel: "providers:list", items: |v| group(v, "providers", |x| Line { icon: Some(s(x, "id")), ..line(s(x, "name"), String::new(), if crate::native::installed(&s(x, "id")) { "Installed".into() } else { "Not installed".into() }) }) }, Section { title: "Your own AI", channel: "local-ai:list", items: |v| many(v, |x| line(s(x, "name"), s(x, "url"), String::new())) }] },
    Spec { id: "extensions", label: "Extensions", art: "extensions", title: "Extensions", sections: &[Section { title: "Tools", channel: "custom-tools:list", items: |v| many(v, |x| line(s(x, "name"), s(x, "note"), if x["running"] == Value::Bool(true) { "Running".into() } else { "Stopped".into() })) }, Section { title: "Plugins", channel: "connectors:list", items: |v| group(v, "connections", |x| line(s(x, "name"), s(x, "url"), s(x, "status"))) }, Section { title: "Market", channel: "market:list", items: |v| many(v, |x| line(s(x, "name"), s(x, "description"), if x["installed"] == Value::Bool(true) { "Installed".into() } else { String::new() })) }] },
    Spec { id: "agents", label: "Agents", art: "agents", title: "Agent templates", sections: &[Section { title: "Agents", channel: "templates:list", items: |v| group(v, "items", |x| Line { icon: Some(s(x, "provider")), ..line(s(x, "name"), s(x, "description"), s(x, "scope")) }) }, Section { title: "Teams", channel: "teams:list", items: |v| many(v, |x| line(s(x, "name"), s(x, "description"), s(x, "scope"))) }, Section { title: "Workflows", channel: "workflows:list", items: |v| many(v, |x| line(s(x, "name"), s(x, "description"), s(x, "scope"))) }] },
    Spec { id: "brain", label: "Brain", art: "brain", title: "Brain", sections: &[Section { title: "Memory", channel: "memory:get", items: |v| ["project", "global"].into_iter().flat_map(|k| many(&v["scopes"][k]["entities"], |x| line(s(x, "name"), s(x, "summary"), k.into()))).collect() }, Section { title: "Skills", channel: "skills:list", items: |v| group(v, "skills", |x| line(s(x, "name"), s(x, "description"), s(x, "scope"))) }] },
    Spec { id: "share", label: "Share", art: "share", title: "Export and import", sections: &[Section { title: "What a pack can hold", channel: "packs:inventory", items: |v| v.as_object().map(|o| o.iter().filter(|(_, x)| x.is_array()).map(|(k, x)| line(k.clone(), String::new(), x.as_array().map(|a| a.len().to_string()).unwrap_or_default())).collect()).unwrap_or_default() }] },
    Spec { id: "servers", label: "Servers", art: "servers", title: "Servers", sections: &[Section { title: "SSH", channel: "servers:list", items: |v| many(v, |x| line(s(x, "name"), format!("{}@{}", s(x, "user"), s(x, "host")), s(x, "access"))) }, Section { title: "VPN", channel: "vpns:list", items: |v| many(v, |x| line(s(x, "name"), s(x, "type"), String::new())) }] },
    Spec { id: "settings", label: "Settings", art: "settings", title: "Settings", sections: &[Section { title: "Saved settings", channel: "ui:get", items: |v| v.as_object().map(|o| o.iter().filter(|(_, x)| !x.is_object()).map(|(k, x)| line(k.clone(), String::new(), x.to_string().trim_matches('"').chars().take(60).collect())).collect()).unwrap_or_default() }] },
];
pub fn spec(id: &str) -> &'static Spec { PAGES.iter().find(|p| p.id == id).unwrap_or(&PAGES[0]) }

pub fn render(id: &str, store: &Store, cx: &App) -> AnyElement {
    let th = t(cx); let p = spec(id);
    let body = p.sections.iter().enumerate().map(|(n, sec)| {
        let items: AnyElement = match store.pages.get(sec.channel) {
            None => col().gap(px(8.)).children((0..3usize).map(|i| motion::pulse(div().h(px(56.)).rounded(px(th.shape.md)).bg(th.raised), (sec.channel, i), 0.45, 1400))).into_any_element(),
            Some(Err(e)) => div().text_color(th.danger).text_size(px(13.)).child(e.clone()).into_any_element(),
            Some(Ok(v)) => { let l = (sec.items)(v); if l.is_empty() { div().text_color(th.text_3).text_size(px(13.)).child(crate::lang::literal("Nothing here yet")).into_any_element() } else { let rows = l.into_iter().enumerate().map(|(i, x)| {
                let r = row().id((sec.channel, i)).gap(px(14.)).px(px(16.)).py(px(11.)).rounded(px(th.shape.md)).bg(th.raised).soft(th.hover).when_some(x.icon, |d, ic| d.child(provider(&ic, 20.)))
                    .child(col().flex_1().min_w_0().gap(px(2.)).child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(x.title)).when(!x.note.is_empty(), |d| d.child(div().text_size(px(12.5)).text_color(th.text_2).truncate().child(x.note)))).child(mono(x.meta, 11.5, cx).text_color(th.text_3).flex_none());
                if i < 14 { motion::rise(r, ("in", (n * 1000 + i) as u64), 10., (n * 60 + i * 26) as u64, cx).into_any_element() } else { r.into_any_element() } }).collect::<Vec<_>>(); col().gap(px(6.)).children(rows).into_any_element() } }
        };
        row().items_start().gap(px(32.)).child(display(sec.title, 22., cx).w(px(180.)).flex_none().pt(px(12.))).child(div().flex_1().min_w_0().child(items))
    });
    div().id(SharedString::from(format!("page-{id}"))).size_full().overflow_y_scroll().child(col().w_full().max_w(px(1080.)).mx_auto().px(px(32.)).py(px(32.)).gap(px(40.)).child(motion::rise(display(p.title, 46., cx), SharedString::from(format!("t-{id}")), 16., 0, cx)).children(body)).into_any_element()
}
