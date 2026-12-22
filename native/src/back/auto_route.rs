//! The planner only ranks observed subscription windows. It cannot purchase usage,
// enable a provider or grant a tool. No task contents are logged.
use super::*;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const PROVIDERS: [&str; 3] = ["claude", "codex", "antigravity"];

const TEN_MIN: i64 = 600_000;
/// The workers started lately, for each settings folder. Every open project has an engine of its own, but they all use the same
/// limits: a worker of one project counts for the next one of another too.
static SPAWNS: std::sync::Mutex<Vec<(PathBuf, i64, String)>> = std::sync::Mutex::new(Vec::new());
fn automatic(levels: &[String], want: &str) -> Option<String> {
    let order = match want {
        "xhigh" => ["xhigh", "high", "medium", "low"],
        "high" => ["high", "medium", "xhigh", "low"],
        "medium" => ["medium", "low", "high", "xhigh"],
        _ => ["low", "medium", "high", "xhigh"],
    };
    order
        .into_iter()
        .find(|x| levels.iter().any(|s| s == x))
        .map(str::to_string)
}

fn effort(level: u8, kind: &str, mode: &str, tight: bool) -> &'static str {
    match level {
        1 => "low",
        2 if mode == "economy" => "low",
        4 if mode != "economy" && !tight => "high",
        3 if matches!(kind, "analysis" | "code") && !tight && mode == "maximum" => "high",
        _ => "medium",
    }
}

#[derive(Debug, Clone)]
struct Pick {
    provider: String,
    model: String,
    effort: String,
    score: f64,
    remaining: f64,
    hours: f64,
}
impl Pick {
    fn label(&self) -> String {
        if crate::lang::turkish() {
            let effort = if self.effort.is_empty() {
                "varsayılan"
            } else {
                &self.effort
            };
            return format!(
                "{} · {} · kalan %{:.1}, {:.1} saat sonra yenilenir",
                self.model, effort, self.remaining, self.hours
            );
        }
        format!(
            "{} · {} · {:.1}% left, resets in {:.1}h",
            self.model,
            if self.effort.is_empty() {
                "default"
            } else {
                &self.effort
            },
            self.remaining,
            self.hours,
        )
    }
}

fn family<'a>(p: &str, m: &'a str) -> Option<(&'a str, u8)> {
    let words = m.split(|c: char| !c.is_ascii_alphanumeric());
    for w in words {
        let cost = match (p, w) {
            ("claude", "haiku") | ("codex", "luna") => 1,
            ("codex", "terra") => 2,
            ("claude", "sonnet") | ("codex", "sol") => 3,
            ("claude", "opus" | "fable" | "mythos") | ("codex", "astra") => 4,
            ("antigravity", "sonnet" | "opus") if m.starts_with("claude-") => {
                let tier = if w == "opus" { 4 } else { 3 };
                tier - u8::from(m.ends_with("-low"))
            }
            ("antigravity", "neon" | "hydrogen" | "flash" | "lite") if m.starts_with("gemini-") => {
                let high = u8::from(m.ends_with("-high") || m.ends_with("-xhigh"));
                match w {
                    "hydrogen" | "lite" => 1 + high,
                    "flash" if m.split('-').any(|part| part == "lite") => 1 + high,
                    "flash" => 2 + high,
                    _ if m.ends_with("-low") => 2,
                    _ => 3 + high,
                }
            }
            _ => continue,
        };
        return Some((w, cost));
    }
    None
}

fn target(level: u8, mode: &str) -> u8 {
    match mode {
        "economy" => level.saturating_sub(1).max(1),
        "maximum" => 4,
        _ => level,
    }
}

fn third_party(w: &Value) -> bool {
    w["id"].as_str().is_some_and(|id| id.starts_with("3p-")) || w["group"] == "Claude/GPT"
}

fn third_party_weekly(w: &Value) -> bool {
    third_party(w)
        && (w["id"].as_str().is_some_and(|id| id.ends_with("weekly"))
            || w["windowMinutes"] == 10080)
}

// A short window due to reset can be spent, but never overrides a tight
// weekly window. Percentages are pacing signals, not comparable token prices.
fn rank(
    p: &str,
    m: &str,
    v: &Value,
    now_ms: i64,
    work: u8,
    recent: usize,
    load: usize,
) -> Option<Pick> {
    let lower = m.to_ascii_lowercase();
    let (word, cost) = family(p, &lower)?;
    // Even Save quota must not promote a lightweight Gemini model to hard work.
    if work == 4 && matches!(word, "hydrogen" | "flash" | "lite") {
        return None;
    }
    let fable = word == "fable";
    let age = now_ms - js::from_iso(v["updatedAt"].as_str()?)?;
    if age < -60_000
        || (p != "antigravity" && (age > TEN_MIN || v["stale"] == true))
        || js::truthy(&v["error"])
    {
        return None;
    }
    let mut tight = 1.0_f64;
    let mut minimum = 101.0;
    let mut reset = 0.;
    let mut urgency = 0.0_f64;
    let mut pressure = 0.0;
    let windows = v["windows"].as_array()?;
    let agy_claude = p == "antigravity" && lower.starts_with("claude-");
    for w in windows {
        let id = w["id"].as_str().unwrap_or_default();
        let label = s(&w["label"]).to_lowercase();
        if p == "antigravity" && third_party(w) != agy_claude {
            continue;
        }
        if p == "antigravity"
            && id.starts_with("gemini-")
            && !matches!(id, "gemini-weekly" | "gemini-5h" | "gemini-session")
            && id.split('-').nth(1).is_some_and(|k| !lower.contains(k))
        {
            continue;
        }
        if p == "antigravity"
            && !agy_claude
            && !s(&w["group"]).to_lowercase().contains("gemini")
            && !id.starts_with("gemini")
        {
            continue;
        }

        if p == "claude"
            && id.starts_with("weekly-")
            && !label.contains(word)
            && !id.ends_with(word)
        {
            continue;
        }
        if p == "codex"
            && (id.ends_with("-primary") || id.ends_with("-secondary"))
            && !label.contains(word)
        {
            continue;
        }
        let used = w["usedPercent"].as_f64()?;
        if !(0.0..=100.).contains(&used) {
            return None;
        }
        // Before the first turn an idle session can lack a clock. Require
        // a dated weekly cap in the same pool, checked below like every window.
        if used == 0. && w["resetsAt"].is_null() {
            let idle = if agy_claude {
                !third_party_weekly(w)
                    && windows
                        .iter()
                        .any(|x| third_party_weekly(x) && x["resetsAt"].is_string())
            } else {
                p == "claude"
                    && id == "session"
                    && windows
                        .iter()
                        .any(|x| x["id"] == "weekly" && x["resetsAt"].is_string())
            };
            if idle {
                continue;
            }
        }
        let remaining = 100. - used;
        let hours = (js::from_iso(w["resetsAt"].as_str()?)? - now_ms) as f64 / 3600_000.;
        if hours <= 0. {
            return None;
        }
        let period = w["windowMinutes"]
            .as_f64()
            .filter(|n| *n > 0.)
            .map(|n| n / 60.)
            .unwrap_or(if label.contains("week") || id.contains("week") {
                168.
            } else {
                5.
            });
        let until = (hours / period).clamp(0., 1.);
        let reserve = if period >= 100. { 1. } else { 0. };
        let budget = (remaining - reserve) / (1. + load as f64);
        if budget <= 0. {
            return None;
        }
        let need = (0.25 + 0.13 * (work as f64).powi(2))
            * (cost as f64 / 2.5)
            * if fable { 1.5 } else { 1. };
        if budget < need {
            return None;
        }
        let pace = (budget / 100. - until).clamp(-1., 1.);
        tight = tight.min(pace);
        pressure += (-pace).max(0.) * 0.25;
        urgency = urgency.max((1. - hours / 2.).max(0.) * (budget / (need * 3.)).min(1.));
        if remaining < minimum {
            minimum = remaining;
            reset = hours;
        }
    }

    if minimum > 100. {
        return None;
    }
    let staleness = if p == "antigravity" {
        (age.max(0) as f64 / 3600000.).min(4.)
    } else {
        age.max(0) as f64 / TEN_MIN as f64 * 6.
    };
    let score = 32. * tight - 24. * pressure + 30. * urgency * (1. + tight.min(0.))
        - load as f64 * 5.
        - recent as f64 * 5.
        - staleness;
    Some(Pick {
        provider: p.into(),
        model: m.into(),
        effort: String::new(),
        score,
        remaining: minimum,
        hours: reset,
    })
}

// Choose a tier within each provider before comparing their pacing scores.
fn provider_pick(
    p: &str,
    models: &Value,
    v: &Value,
    stamp: i64,
    level: u8,
    mode: &str,
    load: usize,
    recent: usize,
    unknown: &mut Vec<String>,
) -> Option<Pick> {
    let mut best: Option<(u8, Pick)> = None;
    for m in models.as_array()?.iter().filter_map(Value::as_str) {
        if m == "default" {
            continue;
        }
        let Some(tier) = family(p, &m.to_ascii_lowercase()).map(|(_, t)| t) else {
            unknown.push(m.into());
            continue;
        };
        if tier < target(level, mode) {
            continue;
        }
        if let Some(pick) = rank(p, m, v, stamp, level, recent, load)
            && best
                .as_ref()
                .is_none_or(|(cost, b)| tier < *cost || tier == *cost && pick.score > b.score)
        {
            best = Some((tier, pick));
        }
    }
    best.map(|(_, pick)| pick)
}

fn merge(mut cfg: Value, patch: &Value) -> Result<Value> {
    for (k, v) in patch
        .as_object()
        .ok_or_else(|| anyhow!("Invalid routing options"))?
    {
        if !(matches!(
            k.as_str(),
            "auto" | "hints" | "coordination" | "claude" | "codex" | "antigravity"
        ) && v.is_boolean()
            || k == "mode" && matches!(v.as_str(), Some("balanced" | "economy" | "maximum")))
        {
            bail!("Invalid routing option")
        }
        cfg[k] = v.clone();
    }
    // Old configurations allowed both: preserve automatic selection.
    if patch["auto"] == true {
        cfg["hints"] = json!(false);
    } else if patch["hints"] == true {
        cfg["auto"] = json!(false);
    }
    Ok(cfg)
}
fn apply_pick(mut t: Value, p: &Pick) -> Value {
    t["provider"] = json!(p.provider);
    t["model"] = json!(p.model);
    t["effort"] = json!(p.effort);
    t
}
impl Engine {
    pub(crate) fn routing_file(&self) -> PathBuf {
        let workspace =
            fs::canonicalize(&self.workspace).unwrap_or_else(|_| PathBuf::from(&self.workspace));
        let path = workspace.to_string_lossy();
        #[cfg(windows)]
        let path = path
            .strip_prefix(r"\\?\UNC\")
            .map(|unc| format!(r"\\{unc}"))
            .unwrap_or_else(|| path.trim_start_matches(r"\\?\").to_string())
            .to_lowercase();
        self.global_dir()
            .join("routing")
            .join(format!("{:x}.json", Sha256::digest(path.as_bytes())))
    }
    pub(crate) fn load_routing(&self) -> Value {
        let defaults = json!({"auto":false,"hints":false,"coordination":false,"mode":"balanced"});
        let old = self.global_dir().join("routing").join(format!(
            "{:x}.json",
            Sha256::digest(self.workspace.as_bytes())
        ));
        let mut v = js::read_json(&self.routing_file())
            .or_else(|| js::read_json(&old))
            .unwrap_or_default();
        if let Some(o) = v.as_object_mut() {
            o.shift_remove("teams");
        }
        merge(defaults.clone(), &v).unwrap_or(defaults)
    }
    pub(crate) fn set_routing(&mut self, patch: &Value) -> Result<Value> {
        if patch["auto"] == true && patch["hints"] == true {
            bail!("Choose one selection mode")
        }
        let c = merge(self.routing_config.clone(), patch)?;
        if ["claude", "codex", "antigravity"]
            .iter()
            .all(|k| c[*k] == false)
        {
            bail!("Keep at least one provider enabled")
        }
        let f = self.routing_file();
        fs::create_dir_all(f.parent().unwrap())?;
        js::write_over(&f, c.to_string().as_bytes())?;
        self.routing_config = c.clone();
        self.notify("routing:update", c.clone());
        Ok(c)
    }

    pub(crate) fn spawned(&self, provider: &str) {
        SPAWNS.lock().unwrap().push((self.global_dir(), now(), provider.into()));
    }
    fn recent(&self, provider: &str) -> usize {
        let (dir, stamp) = (self.global_dir(), now());
        let mut all = SPAWNS.lock().unwrap();
        all.retain(|(_, at, _)| stamp - *at < TEN_MIN);
        all.iter().filter(|(d, _, p)| *d == dir && p == provider).count()
    }
    fn choose_route(&mut self, t: &Value, unknown: &mut Vec<String>) -> Option<Pick> {
        let c = self.routing_config.clone();
        let mode = s(&c["mode"]);
        let level = t["level"]
            .as_u64()
            .filter(|v| (1..=4).contains(v))
            .unwrap_or(3) as u8;
        let active = s(&t["provider"]);
        let tools = crate::back::mcp_presets::selected(t).ok()?;
        let cache = js::read_json(&self.global_dir().join("usage.json")).unwrap_or_default();
        // Claude and Codex keep per-account catalogs even when Dispatch has
        // never refreshed providers.json. Never run a provider to fill a gap.
        let ctx = providers::Ctx {
            cache: self.global_dir().join("providers.json"),
            home: self.user_home(),
            vars: Default::default(),
        };
        let catalog = js::read_json(&ctx.cache).unwrap_or_default();
        let mut best: Option<Pick> = None;
        let stamp = now();


        for p in PROVIDERS {
            if c[p] == false || !self.provider_enabled(p) || !self.provider_installed(p) {
                continue;
            }
            // All three adapters support ordinary Dispatch MCP presets.
            if active != p
                && (js::truthy(&t["permission"])
                    || tools.iter().any(|x| x == "bellyflop")
                    || matches!(t["extra"]["codex_fast"].as_str(), Some("on" | "ultra")))
            {
                continue;
            }
            let acct = self.account_for(p, None);
            let key = acct
                .as_ref()
                .and_then(|a| a["id"].as_str())
                .unwrap_or("default");
            let v = &cache[format!("{p}:{key}")];
            let v = if v.is_null() && key == "default" {
                &cache[p]
            } else {
                v
            };
            let live = crate::back::engine_ipc2::USAGE
                .get()
                .and_then(|u| u.latest_reading(p, key));
            let v = live.as_ref().unwrap_or(v);

            if v["provider"].as_str().is_some_and(|id| id != p) {
                continue;
            }
            let load = self
                .processes
                .iter()
                .filter(|(name, a)| {
                    a.provider == p && (self.is_working(name) || !a.queue.is_empty())
                })
                .count();
            let recent = self.recent(p);
            let account_dir = acct.as_ref().and_then(|a| a["dir"].as_str());
            #[cfg(test)]
            let test_dir = ctx.home.join(format!(".{p}"));
            #[cfg(test)]
            let account_dir = if self.demo {
                test_dir.to_str()
            } else {
                account_dir
            };
            let models = match p {
                "codex" => ctx.codex_cached_models(account_dir),
                "claude" => ctx.claude_catalog_models(Some(vec![
                    account_dir
                        .map(PathBuf::from)
                        .unwrap_or_else(|| ctx.home.join(".claude")),
                ])),
                _ => Vec::new(),
            };
            let models = if models.is_empty() {
                &catalog[p]["models"]
            } else {
                &Value::Array(models)
            };
            let Some(mut pick) =
                provider_pick(p, models, v, stamp, level, &mode, load, recent, unknown)
            else {
                continue;
            };
            if p != "antigravity" {
                let table = crate::back::effort::catalog(p, account_dir);
                let options = crate::back::effort::levels(&table, p, &pick.model);
                let want = effort(
                    level,
                    &s(&t["kind"]),
                    &mode,
                    pick.remaining < 10. && pick.hours > 0.5,
                );
                pick.effort = automatic(&options, want).unwrap_or_default();
            }
            if best.as_ref().is_none_or(|b| pick.score > b.score) {
                best = Some(pick)
            }
        }
        best
    }
    pub(crate) fn route_worker(&mut self, t: Value) -> Value {
        if self.demo && !cfg!(test) {
            return t;
        }
        let mut unknown = vec![];
        let pick = self.choose_route(&t, &mut unknown);
        if self.routing_config["hints"] == true {
            let mut note = pick.map(|p| p.label()).unwrap_or_else(|| {
                crate::lang::literal("No eligible worker model with current limits").into()
            });
            if !unknown.is_empty() {
                note.push_str(&format!(
                    " · {}: {}",
                    crate::lang::literal("unclassified model"),
                    unknown.join(", ")
                ));
            }
            self.notify(
                "routing:decision",
                json!(format!("{} · {note}", s(&t["name"]))),
            );
        } else if let Some(p) = pick {
            return apply_pick(t, &p);
        } else {
            self.notify(
                "routing:decision",
                json!(crate::lang::literal(
                    "No eligible worker model with current limits · kept requested model"
                )),
            );
        }
        t
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn usage(at: i64, left: f64, hours: f64, weekly: f64) -> Value {
        json!({"updatedAt":js::iso(at),"windows":[
 {"id":"primary","usedPercent":100.-left,"resetsAt":js::iso(at+(hours*3600000.)as i64),"windowMinutes":300},
 {"id":"secondary","usedPercent":100.-weekly,"resetsAt":js::iso(at+100*3600000),"windowMinutes":10080}]})
    }
    #[test]
    fn claude_idle_session_needs_an_independent_weekly_limit() {
        let at = now();
        let mut v = usage(at, 100., 3., 78.);
        v["windows"][0]["id"] = json!("session");
        v["windows"][0]["resetsAt"] = Value::Null;
        v["windows"][1]["id"] = json!("weekly");
        let pick = |v: &Value| rank("claude", "claude-sonnet-5-5", v, at, 3, 0, 0);
        assert!(pick(&v).is_some());
        v["windows"][1]["usedPercent"] = json!(100);
        assert!(pick(&v).is_none());
        v["windows"][1]["usedPercent"] = json!(20);
        v["windows"][0]["usedPercent"] = json!(1);
        assert!(pick(&v).is_none());
        v["windows"][0]["usedPercent"] = json!(0);
        v["windows"].as_array_mut().unwrap().pop();
        assert!(pick(&v).is_none());
    }

    /// With the same limits everywhere nobody is preferred: not by its place in the list, nor by how hard the work is.
    #[test]
    fn equal_limits_are_shared_equally() {
        let at = now();
        let models = [
            json!(["claude-haiku-5-5", "claude-sonnet-5-6", "claude-opus-5-6"]),
            json!(["gpt-luna", "gpt-terra", "gpt-sol", "gpt-astra"]),
            json!(["gemini-4-hydrogen-low", "gemini-flash-low", "gemini-neon", "gemini-neon-high"]),
        ];
        for level in 1..=4 {
            for still_working in [false, true] {
                let mut got = [0usize; 3];
                for _ in 0..9 {
                    let mut best: Option<(usize, f64)> = None;
                    for (i, p) in PROVIDERS.iter().enumerate() {
                        let v = if *p == "antigravity" { agy(at) } else { usage(at, 85., 4., 85.) };
                        let load = if still_working { got[i] } else { 0 };
                        let Some(x) = provider_pick(p, &models[i], &v, at, level, "balanced", load, got[i], &mut vec![]) else { continue };
                        if best.is_none_or(|(_, score)| x.score > score) {
                            best = Some((i, x.score));
                        }
                    }
                    got[best.expect("somebody has room").0] += 1;
                }
                assert_eq!(got, [3, 3, 3], "level {level}, still working: {still_working}");
            }
        }
    }
    /// The one with more left gets more, and one that is nearly empty gets nothing.
    #[test]
    fn more_room_means_more_work() {
        let at = now();
        let left = [97., 60., 3.];
        let mut got = [0usize; 3];
        for _ in 0..9 {
            let best = (0..3)
                .filter_map(|i| rank("codex", "gpt-sol", &usage(at, left[i], 4., left[i]), at, 3, got[i], 0).map(|x| (i, x.score)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            got[best.unwrap().0] += 1;
        }
        assert!(got[0] > got[1] && got[1] > 0 && got[2] == 0, "{got:?}");
    }
    #[test]
    fn excludes_invalid_readings_and_charges_concurrent_work() {
        let at = now();
        let mut v = usage(at, 80., 2., 85.);
        let pick = |v: &Value, load| rank("codex", "gpt-7-sol", v, at, 3, 0, load);
        assert!(pick(&v, 1).unwrap().score < pick(&v, 0).unwrap().score);
        v["windows"][1]["usedPercent"] = 101.into();
        assert!(pick(&v, 0).is_none());
        v = usage(at, 80., 2., 85.);
        v["windows"].as_array_mut().unwrap().push(json!({"id":"astra-secondary","label":"Astra weekly","usedPercent":100,"windowMinutes":10080,"resetsAt":js::iso(at+3600000)}));
        assert!(pick(&v, 0).is_some());
        assert!(rank("codex", "gpt-7-astra", &v, at, 4, 0, 0).is_none());
        v["updatedAt"] = js::iso(at - TEN_MIN - 1).into();
        assert!(pick(&v, 0).is_none());
        v["updatedAt"] = js::iso(at).into();
        v["error"] = "failed".into();
        assert!(pick(&v, 0).is_none());
    }

    #[test]
    fn tier_floor_and_unknown_models() {
        let at = now();
        let models = json!([
            "gpt-future",
            "gpt-7-astra",
            "gpt-7-sol",
            "gpt-7-terra",
            "gpt-7-luna"
        ]);
        for (level, mode, want) in [
            (1, "balanced", "luna"),
            (4, "balanced", "astra"),
            (3, "economy", "terra"),
            (1, "maximum", "astra"),
        ] {
            let mut skipped = vec![];
            let pick = provider_pick(
                "codex",
                &models,
                &usage(at, 80., 4., 85.),
                at,
                level,
                mode,
                0,
                0,
                &mut skipped,
            )
            .unwrap();
            assert!(pick.model.ends_with(want));
            assert_eq!(skipped, ["gpt-future"]);
        }
        for (id, tier) in [
            ("claude-fable-5-3", 4),
            ("claude-mythos-9", 4),
            ("claude-haiku", 1),
        ] {
            assert_eq!(family("claude", id).unwrap().1, tier);
        }
        for (id, tier) in [
            ("gemini-4-flash", 2),
            ("gemini-hydrogen", 1),
            ("gemini-neon-xhigh", 4),
            ("gemini-4-hydrogen-high", 2),
            ("gemini-4-hydrogen-xhigh", 2),
            ("gemini-4-flash-high", 3),
            ("gemini-4-flash-lite", 1),
            ("gemini-4-flash-lite-xhigh", 2),
            ("gemini-4-neon-low", 2),
            ("gemini-4-neon-medium", 3),
            ("gemini-4-neon-high", 4),
        ] {
            assert_eq!(family("antigravity", id).unwrap().1, tier);
        }
        assert!(family("codex", "gpt-solstice").is_none());
        for id in [
            "gemini-4-carbon-high",
            "gemini-helium-xhigh",
            "gemini-pro-high",
        ] {
            assert!(family("antigravity", id).is_none());
        }
    }

    #[test]
    fn gemini_high_suffix_stays_in_the_family_band() {
        let at = now();
        let mut models = json!([
            "gemini-4-hydrogen-high",
            "gemini-4-flash-xhigh",
            "gemini-4-hydrogen"
        ]);
        let pick = |models: &Value, level, mode: &str| {
            provider_pick(
                "antigravity",
                models,
                &agy(at),
                at,
                level,
                mode,
                0,
                0,
                &mut vec![],
            )
        };
        assert_eq!(
            pick(&models, 1, "balanced").unwrap().model,
            "gemini-4-hydrogen"
        );
        for mode in ["balanced", "economy", "maximum"] {
            assert!(pick(&models, 4, mode).is_none());
        }
        models
            .as_array_mut()
            .unwrap()
            .push(json!("gemini-4-neon-high"));
        assert_eq!(
            pick(&models, 4, "balanced").unwrap().model,
            "gemini-4-neon-high"
        );
    }

    fn agy(at: i64) -> Value {
        let mut v = usage(at, 85., 4., 85.);
        v["windows"][0]["id"] = "gemini-5h".into();
        v["windows"][1]["id"] = "gemini-weekly".into();
        v
    }
    fn agy_with_claude(at: i64) -> Value {
        let mut v = agy(at);
        v["windows"].as_array_mut().unwrap().extend([
            json!({"id":"3p-5h","group":"Claude/GPT","usedPercent":0,"resetsAt":null,"windowMinutes":300}),
            json!({"id":"3p-weekly","group":"Claude/GPT","usedPercent":40,"resetsAt":js::iso(at+100*3600000),"windowMinutes":10080}),
        ]);
        v
    }

    #[test]
    fn antigravity_pools_are_independent() {
        for (family_id, tier) in [("sonnet", 3), ("opus", 4)] {
            for suffix in ["low", "medium", "high"] {
                let id = format!("claude-{family_id}-5-5-{suffix}");
                assert_eq!(
                    family("antigravity", &id).unwrap().1,
                    tier - u8::from(suffix == "low")
                );
            }
        }
        let at = now();
        let opus = |v: &Value| rank("antigravity", "claude-opus-5-5-high", v, at, 4, 0, 0);
        let neon = |v: &Value| rank("antigravity", "gemini-4-neon-high", v, at, 4, 0, 0);
        let mut v = agy_with_claude(at);
        assert_eq!(opus(&v).unwrap().remaining, 60.);
        v["windows"][3]["usedPercent"] = 100.into();
        assert!(opus(&v).is_none() && neon(&v).is_some());
        v["windows"][3]["usedPercent"] = 40.into();
        v["windows"][2]["usedPercent"] = 1.into();
        assert!(opus(&v).is_none());
        v["windows"][2]["usedPercent"] = 0.into();
        v["windows"].as_array_mut().unwrap().pop();
        assert!(
            opus(&v).is_none(),
            "Gemini's weekly cap cannot cover an undated 3p session"
        );
        assert!(opus(&agy(at)).is_none());
    }

    #[test]
    fn hard_work_uses_antigravity_opus_when_claude_weekly_is_95_percent_used() {
        let at = now();
        let root = std::env::temp_dir().join(js::uuid());
        let (mut e, _) = crate::back::engine::isolated_test_engine(&root, PathBuf::new());
        e.demo = true;
        e.routing_config = json!({"auto":true,"codex":false});
        let dir = e.global_dir();
        let model = "claude-opus-5-5-high";
        write_pretty(
            &dir.join("providers.json"),
            &json!({
                "claude":{"models":["claude-opus-5-5"]},
                "antigravity":{"models":["gemini-4-neon-high",model]}
            }),
        )
        .unwrap();
        let mut agy = agy_with_claude(at);
        agy["windows"][1]["usedPercent"] = 100.into();
        let mut claude = usage(at, 85., 4., 5.);
        claude["windows"][1]["id"] = "weekly".into();
        assert!(rank("claude", "claude-opus-5-5", &claude, at, 4, 0, 0).is_some());
        write_pretty(
            &dir.join("usage.json"),
            &json!({"claude":claude,"antigravity":agy}),
        )
        .unwrap();
        let picked =
            e.route_worker(json!({"provider":"claude","model":"claude-opus-5-5","level":4}));
        assert_eq!(picked["provider"], "antigravity");
        assert_eq!(picked["model"], model);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manual_until_reset_and_weekly_veto() {
        let at = now();
        let mut v = agy(at);
        v["stale"] = true.into();
        let score = |v: &Value, h| {
            rank(
                "antigravity",
                "gemini-neon",
                v,
                at + h * 3600000i64,
                3,
                0,
                0,
            )
        };
        assert!(score(&v, 3).is_some());
        assert!(score(&v, 4).is_none());
        v["windows"][1]["usedPercent"] = json!(99.8);
        assert!(score(&v, 3).is_none());
        assert!(rank("codex", "gpt-sol", &usage(at, 99., 0.1, 1.), at, 3, 0, 0).is_none());
        assert!(
            rank(
                "claude",
                "claude-sonnet",
                &usage(at, 99., 0.1, 1.),
                at,
                3,
                0,
                0
            )
            .is_none()
        );
    }

    #[test]
    fn project_settings_survive_path_aliases_and_retired_options() {
        let root = std::env::temp_dir().join(js::uuid());
        fs::create_dir_all(root.join("sub")).unwrap();
        let (mut e, _) = crate::back::engine::isolated_test_engine(&root, PathBuf::new());
        let path = e.routing_file();
        write_pretty(&path, &json!({"teams":true,"auto":true,"codex":false})).unwrap();
        e.workspace = root.join("sub").join("..").to_string_lossy().into_owned();
        #[cfg(windows)]
        {
            e.workspace = e.workspace.to_uppercase();
        }
        assert_eq!(e.routing_file(), path);
        e.routing_config = e.load_routing();
        assert!(e.routing_enabled());
        assert_eq!(e.routing_config["codex"], false);
        assert_eq!(e.routing_config["coordination"], false);
        assert!(e.set_routing(&json!({"auto":true,"hints":true})).is_err());
        assert!(
            e.set_routing(&json!({"claude":false,"antigravity":false}))
                .is_err()
        );
        let result = e
            .set_routing(&json!({"hints":true,"coordination":true}))
            .unwrap();
        assert_eq!(result["auto"], false);
        assert_eq!(result, e.load_routing());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn automatic_workers_spread_without_changing_the_boss() {
        let root = std::env::temp_dir().join(js::uuid());
        let (mut e, _) = crate::back::engine::isolated_test_engine(&root, PathBuf::new());
        e.demo = true;
        let dir = e.global_dir();
        fs::create_dir_all(&dir).unwrap();
        e.routing_config = e.load_routing();
        assert!(!e.routing_enabled());
        assert_eq!(e.routing_config["coordination"], false);
        let requested = json!({"provider":"claude","model":"claude-opus","effort":"high"});
        let boss =
            json!({"name":"boss","provider":"claude","template":requested,"chatId":"original"});
        e.operation = Some(json!({"agents":[boss]}));
        write_pretty(&dir.join("ui.json"), &json!({"usageTracking":true})).unwrap();
        write_pretty(&dir.join("providers.json"),&json!({"claude":{"models":["claude-sonnet"]},"codex":{"models":["gpt-sol"]},"antigravity":{"models":["gemini-neon"]}})).unwrap();
        write_pretty(
            &root.join(".codex/models_cache.json"),
            &json!({"models":[{"slug":"gpt-7-sol"}]}),
        )
        .unwrap();
        let at = now();
        let set = |claude: f64| {
            write_pretty(&dir.join("usage.json"),&json!({"claude":usage(at,claude,4.,claude),"codex":usage(at,85.,4.,85.),"antigravity":agy(at)})).unwrap()
        };
        set(25.);
        e.routing_config = merge(e.routing_config.clone(), &json!({"hints":true})).unwrap();
        assert_eq!(e.route_worker(requested.clone()), requested);
        e.routing_config = merge(e.routing_config.clone(), &json!({"auto":true})).unwrap();
        assert_ne!(e.route_worker(requested.clone())["provider"], "claude");
        set(85.);
        for _ in 0..3 {
            let picked = e.route_worker(requested.clone());
            if picked["provider"] == "codex" {
                assert_eq!(picked["model"], "gpt-7-sol");
            }
            e.spawned(&s(&picked["provider"]));
        }
        // Another project of the same user has an engine of its own; it goes on where this one is.
        let other = root.join("other");
        fs::create_dir_all(&other).unwrap();
        let (mut e2, _) = crate::back::engine::isolated_test_engine(&root, PathBuf::new());
        e2.demo = true;
        e2.routing_config = e.routing_config.clone();
        for _ in 0..3 {
            let picked = e2.route_worker(requested.clone());
            e2.spawned(&s(&picked["provider"]));
        }
        for p in PROVIDERS {
            assert_eq!((e.recent(p), e2.recent(p)), (2, 2), "{p}")
        }
        e.routing_config["codex"] = false.into();
        e.routing_config["claude"] = false.into();
        assert_eq!(e.route_worker(requested.clone())["provider"], "antigravity");
        let mut restricted = requested.clone();
        restricted["permission"] = "plan".into();
        assert_eq!(e.route_worker(restricted.clone()), restricted);
        e.routing_config["claude"] = true.into();
        assert_eq!(e.route_worker(restricted)["provider"], "claude");

        assert_eq!(e.saved("boss"), Some(&boss));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn automatic_keeps_request_and_notifies_once_without_eligible_limits() {
        use std::sync::{Arc, Mutex};
        #[derive(Default)]
        struct Notices(Mutex<Vec<Value>>);
        impl crate::back::engine::Host for Notices {
            fn send(&self, channel: &str, value: Value) {
                assert_eq!(channel, "routing:decision");
                self.0.lock().unwrap().push(value);
            }
        }
        let root = std::env::temp_dir().join(js::uuid());
        let (mut e, _) = crate::back::engine::isolated_test_engine(&root, PathBuf::new());
        let notices = Arc::new(Notices::default());
        e.host = notices.clone();
        e.demo = true;
        e.routing_config = json!({"auto":true,"claude":false,"antigravity":false});
        let dir = e.global_dir();
        write_pretty(
            &dir.join("providers.json"),
            &json!({"codex":{"models":["gpt-sol"]}}),
        )
        .unwrap();
        let requested = json!({"provider":"claude","model":"claude-opus","effort":"high","body":"test","extra":{"dispatch_mcp":"ddgs"}});
        for reading in [
            usage(now() - TEN_MIN - 1, 85., 4., 85.),
            usage(now(), 85., 4., 0.),
        ] {
            write_pretty(&dir.join("usage.json"), &json!({"codex":reading})).unwrap();
            assert_eq!(e.route_worker(requested.clone()), requested);
            assert_eq!(
                std::mem::take(&mut *notices.0.lock().unwrap()),
                vec![json!(
                    "No eligible worker model with current limits · kept requested model"
                )]
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
}
