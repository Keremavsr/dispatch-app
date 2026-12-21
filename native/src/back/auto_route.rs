//! The planner only ranks observed subscription windows. It cannot purchase usage,
// enable a provider or grant a tool. No task contents are logged.
use super::*;
#[path = "route_evidence.rs"]
mod evidence;
use evidence::{Field, History};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const PROVIDERS: [&str; 3] = ["claude", "codex", "antigravity"];

#[derive(Clone, Debug)]
struct Job {
    creative: bool,
    deep: bool,
    verification: bool,
    field: Field,
    level: u8,
    role: Option<&'static str>,
    pinned: bool,
    continuation: bool,
}
fn job(text: &str) -> Job {
    let lower = text.to_lowercase().replace("i\u{307}", "i");
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>();
    let any = |a: &[&str]| a.iter().any(|x| words.contains(x));
    let phrase = |a: &[&str]| a.iter().any(|x| lower.contains(x));
    let social = any(&[
        "social",
        "sosyal",
        "instagram",
        "linkedin",
        "tweet",
        "bluesky",
        "tiktok",
        "caption",
        "threads",
    ]);
    let analysis = any(&[
        "analiz",
        "karşılaştır",
        "kıyasla",
        "compare",
        "analysis",
        "analyze",
        "analyse",
        "research",
        "araştır",
        "benchmark",
    ]);
    let operations = any(&[
        "test", "testleri", "kontrol", "doğrula", "verify", "check", "logs", "logları", "health",
        "durumunu", "ops",
    ]);
    let code = any(&[
        "kod",
        "kodu",
        "code",
        "refactor",
        "debug",
        "implement",
        "bug",
        "uygula",
        "düzelt",
        "geliştir",
        "hata",
        "build",
        "compile",
        "derle",
    ]);
    let high = any(&[
        "mimari",
        "architecture",
        "güvenlik",
        "security",
        "production",
        "migration",
        "kritik",
        "critical",
        "ödeme",
        "payment",
        "rollback",
        "race",
        "concurrency",
        "denetim",
        "kapsamlı",
        "ayrıntılı",
        "audit",
    ]);
    let level = if high || words.len() > 180 || (code && (analysis || operations)) {
        4
    } else if code || analysis || social || operations || words.len() > 50 {
        3
    } else if words.len() < 14 {
        1
    } else {
        2
    };
    let continuation = text.trim_start().starts_with(['/', '!', '@'])
        || phrase(&[
            "devam et",
            "kaldığın yer",
            "buna göre",
            "bunu da",
            "bir önceki",
            "az önce",
            "tekrar dene",
            "aynı şekilde",
            "same as",
            "pick up where",
            "as above",
            "try again",
        ])
        || any(&[
            "it",
            "this",
            "that",
            "bunu",
            "buna",
            "şunu",
            "bunun",
            "onu",
            "onları",
            "önceki",
            "yukarıdaki",
            "devam",
            "continue",
            "resume",
            "evet",
            "hayır",
            "tamam",
            "yes",
            "no",
        ])
        || (words.len() < 4 && !code && !analysis && !operations && !social);
    let pinned = any(&[
        "claude",
        "codex",
        "antigravity",
        "opus",
        "sonnet",
        "haiku",
        "gemini",
        "gpt",
        "copilot",
        "qoder",
        "hermes",
        "fable",
        "astra",
        "terra",
        "deepseek",
        "evren",
        "opencode",
        "local",
        "yerel",
    ]) || (any(&["sol"])
        && !phrase(&[
            "sol üst",
            "sol alt",
            "sol kenar",
            "sol taraf",
            "sol köşe",
            "sol panel",
            "sol çizgi",
        ]))
        || phrase(&[
            "model değiştirme",
            "do not switch",
            "aynı model",
            "no agents",
            "without agents",
            "ajan açma",
            "ajan kullanma",
            "kendin yap",
            "tek başına",
            "alt ajan istemiyorum",
        ]);
    let sensitive = any(&[
        "send",
        "publish",
        "postala",
        "yayınla",
        "yayımla",
        "gönder",
        "sil",
        "delete",
        "satın",
        "buy",
        "deploy",
        "install",
        "kur",
        "müşteri",
        "customer",
        "password",
        "şifre",
        "parola",
        "token",
        "secret",
        "login",
        "giriş",
        "paylaş",
        "mail",
        "dm",
        "push",
        "approve",
        "onayla",
    ]);
    let role = if sensitive
        || pinned
        || continuation
        || text.trim_end().ends_with('?')
        || text.contains("://")
        || text.contains("```")
        || words.len() < 3
    {
        None
    } else if social
        && any(&[
            "taslağı",
            "taslak",
            "taslağını",
            "draft",
            "caption",
            "metni",
            "yaz",
            "hazırla",
        ])
    {
        Some("social")
    } else if analysis && !code && !social {
        Some("analysis")
    } else if operations
        && !code
        && !analysis
        && !social
        && any(&[
            "servis",
            "sunucu",
            "service",
            "health",
            "log",
            "logları",
            "test",
            "testleri",
            "tests",
            "dosyaları",
            "files",
        ])
    {
        Some("operations")
    } else {
        None
    };
    let field = Field::detect(&lower, &words, code, social, analysis, operations);
    let level = if phrase(&[
        "from figma",
        "referans görselden",
        "from screenshot",
        "formal proof",
        "matematiksel ispat",
        "matematiksel kanıt",
        "complex data pipeline",
        "karmaşık veri hattı",
        "çelişkili gereksinim",
        "çok aşamalı veri",
    ]) {
        4
    } else {
        level.max(field.floor())
    };
    let creative = matches!(field, Field::Creative)
        || any(&[
            "yaratıcı",
            "yaratıcılık",
            "özgün",
            "tasarla",
            "ikon",
            "logo",
            "creative",
            "design",
            "illustrate",
            "concept",
            "slogan",
            "typography",
            "tipografi",
            "minimalist",
        ]);
    let deep = phrase(&[
        "formal proof",
        "matematiksel ispat",
        "distributed consensus",
        "impossible constraints",
        "çoklu kısıt",
        "çelişen şart",
        "birden fazla çelişki",
        "multi-stage migration",
        "çok aşamalı geçiş",
    ]) || (high && words.len() > 180);
    let verification = any(&[
        "kritik",
        "critical",
        "security",
        "güvenlik",
        "production",
        "audit",
        "ödeme",
        "payment",
        "concurrency",
        "race",
    ]) || matches!(field, Field::Repair | Field::Migration);
    let level = if creative { level.max(3) } else { level };
    Job {
        creative,
        deep,
        verification,
        field,
        level,
        role,
        pinned,
        continuation,
    }
}

impl Job {
    fn effort(&self, mode: &str, tight: bool) -> (&'static str, &'static str, &'static str) {
        if self.creative && !self.verification && !self.deep && self.level <= 3 {
            return ("medium", "medium", "high");
        }
        if self.deep && mode != "economy" && !tight {
            return ("xhigh", "high", "xhigh");
        }
        if self.verification || self.deep {
            return ("high", "high", "high");
        }
        if self.level >= 4 {
            return (
                if mode == "economy" || tight {
                    "medium"
                } else {
                    "high"
                },
                "medium",
                if tight { "medium" } else { "high" },
            );
        }
        if self.level == 1 || (self.level == 2 && mode == "economy") {
            return ("low", "low", "medium");
        }
        (
            "medium",
            "low",
            if tight || mode == "economy" {
                "medium"
            } else {
                "high"
            },
        )
    }
}

#[derive(Debug, Clone)]
struct Pick {
    evidence: String,
    provider: String,
    model: String,
    effort: String,
    score: f64,
    remaining: f64,
    hours: f64,
}
impl Pick {
    fn label(&self) -> String {
        format!(
            "{} · {} · {:.1}% left, resets in {:.1}h{}",
            self.model,
            if self.effort.is_empty() {
                "default"
            } else {
                &self.effort
            },
            self.remaining,
            self.hours,
            self.evidence
        )
    }
}

fn tier(p: &str, m: &str) -> Option<u8> {
    let m = m.to_ascii_lowercase();
    Some(match p {
        "claude" if m.starts_with("claude-haiku-") => 1,
        "claude" if m.starts_with("claude-sonnet-") => 3,
        "claude" if m.starts_with("claude-opus-") => 4,
        "claude" if m == "claude-fable-5-2" => 4,
        "codex" if m.starts_with("gpt-") && m.ends_with("-terra") => 2,
        "codex" if m.starts_with("gpt-") && m.ends_with("-sol") => 3,
        "codex" if m.starts_with("gpt-") && m.ends_with("-astra") => 4,
        "antigravity" if m.starts_with("gemini-") => {
            if m.contains("hydrogen") {
                1
            } else if m.ends_with("-low") {
                2
            } else if m.ends_with("-high") || m.ends_with("-xhigh") {
                4
            } else {
                3
            }
        }
        _ => return None,
    })
}

// A short window due to reset can be spent, but never overrides a tight
// weekly window. Percentages are pacing signals, not comparable token prices.
fn rank(
    p: &str,
    m: &str,
    v: &Value,
    now_ms: i64,
    work: u8,
    mode: &str,
    active: bool,
    load: usize,
) -> Option<Pick> {
    let cost = tier(p, m)?;
    let fable = m == "claude-fable-5-2";
    if fable && work < 4 && mode != "maximum" {
        return None;
    }
    let mut specific = false;
    let age = now_ms - js::from_iso(v["updatedAt"].as_str()?)?;
    let ttl = if p == "antigravity" {
        2 * 3600_000
    } else {
        10 * 60_000
    };
    if age < -60_000 || age > ttl || v["stale"] == true || js::truthy(&v["error"]) {
        return None;
    }
    let mut tight = 1.0_f64;
    let mut minimum = 101.0;
    let mut reset = 0.;
    let mut urgency = 0.0_f64;
    let mut pressure = 0.0;
    for w in v["windows"].as_array()? {
        let id = w["id"].as_str().unwrap_or_default();
        let label = s(&w["label"]).to_lowercase();
        if p == "antigravity"
            && id.starts_with("gemini-")
            && !matches!(id, "gemini-weekly" | "gemini-5h" | "gemini-session")
            && id.split('-').nth(1).is_some_and(|k| !m.contains(k))
        {
            continue;
        }
        if p == "antigravity"
            && !s(&w["group"]).to_lowercase().contains("gemini")
            && !id.starts_with("gemini")
        {
            continue;
        }
        if p == "claude"
            && (id == "weekly-fable" || id == "weekly-opus" || id == "weekly-sonnet")
            && !m.split('-').nth(1).is_some_and(|k| id.ends_with(k))
        {
            continue;
        }
        if p == "claude"
            && (id == "weekly-fable"
                || (id.starts_with("weekly-scoped-") && label.contains("fable")))
        {
            specific = true
        }
        if p == "claude"
            && id.starts_with("weekly-scoped-")
            && !m
                .split('-')
                .skip(1)
                .next()
                .is_some_and(|k| label.contains(k))
        {
            continue;
        }
        if p == "codex"
            && (id.ends_with("-primary") || id.ends_with("-secondary"))
            && !m.split('-').last().is_some_and(|x| label.contains(x))
        {
            continue;
        }
        let used = w["usedPercent"].as_f64()?;
        if !(0.0..=100.).contains(&used) {
            return None;
        }
        // Claude may not start its rolling session clock until the first turn.
        // Ignore only that empty window, and require a dated shared weekly cap.
        if p == "claude"
            && id == "session"
            && used == 0.
            && w["resetsAt"].is_null()
            && v["windows"]
                .as_array()?
                .iter()
                .any(|x| x["id"] == "weekly" && x["resetsAt"].is_string())
        {
            continue;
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
            .unwrap_or(if label.contains("week") { 168. } else { 5. });
        let until = (hours / period).clamp(0., 1.);
        let reserve = if p == "claude" && period >= 100. {
            1.
        } else {
            0.
        };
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
    if minimum > 100. || (fable && !specific) {
        return None;
    }
    let target = match mode {
        "economy" => work.saturating_sub(1).max(if work >= 4 { 3 } else { 1 }),
        "maximum" => 4,
        _ => work,
    };
    let short = target.saturating_sub(cost) as f64;
    let excess = cost.saturating_sub(target) as f64;
    let quality = -short * (if work >= 4 { 49. } else { 29. })
        - excess * if mode == "economy" { 24. } else { 11. };
    let score = quality + 32. * tight - 24. * pressure
        + 30. * urgency * (1. + tight.min(0.))
        + if active { 3. } else { 0. }
        - if fable {
            if mode == "economy" { 7. } else { 3. }
        } else {
            0.
        }
        - load as f64 * 5.
        - age.max(0) as f64 / ttl as f64 * 6.;
    Some(Pick {
        evidence: String::new(),
        provider: p.into(),
        model: m.into(),
        effort: String::new(),
        score,
        remaining: minimum,
        hours: reset,
    })
}

fn merge(mut cfg: Value, patch: &Value) -> Result<Value> {
    for (k, v) in patch
        .as_object()
        .ok_or_else(|| anyhow!("Invalid routing options"))?
    {
        if !(matches!(
            k.as_str(),
            "auto" | "hints" | "teams" | "claude" | "codex" | "antigravity"
        ) && v.is_boolean()
            || k == "mode" && matches!(v.as_str(), Some("balanced" | "economy" | "maximum")))
        {
            bail!("Invalid routing option")
        }
        cfg[k] = v.clone();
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
    fn routing_file(&self) -> PathBuf {
        self.global_dir().join("routing").join(format!(
            "{:x}.json",
            Sha256::digest(self.workspace.as_bytes())
        ))
    }
    pub(super) fn routing(&self) -> Value {
        let d = json!({"auto":false,"hints":false,"teams":false,"mode":"balanced"});
        js::read_json(&self.routing_file())
            .and_then(|v| merge(d.clone(), &v).ok())
            .unwrap_or(d)
    }
    pub(super) fn set_routing(&mut self, patch: &Value) -> Result<Value> {
        let c = merge(self.routing(), patch)?;
        let f = self.routing_file();
        fs::create_dir_all(f.parent().unwrap())?;
        js::write_over(&f, c.to_string().as_bytes())?;
        self.notify("routing:update", c.clone());
        Ok(c)
    }
    pub(super) fn manual_route(&mut self) -> Result<()> {
        if self.routing()["auto"] == true {
            self.set_routing(&json!({"auto":false}))?;
        }
        Ok(())
    }
    fn choose_route(&mut self, c: &Value, j: &Job, t: &Value, boss: bool) -> Option<Pick> {
        if !self.usage_tracking() || (self.demo && !cfg!(test)) || j.pinned || j.continuation {
            return None;
        }
        let active = s(&t["provider"]);
        if !PROVIDERS.contains(&active.as_str()) {
            return None;
        }
        let cache = js::read_json(&self.global_dir().join("usage.json")).unwrap_or_default();
        let catalog = js::read_json(&self.global_dir().join("providers.json")).unwrap_or_default();
        let mut best: Option<Pick> = None;
        let stamp = now();
        let history = History::load(&self.dot(), self.board.routing_cards(), j, stamp);
        let seed = js::uuid();
        for p in PROVIDERS {
            if c[p] == false || !self.provider_enabled(p) || !self.provider_installed(p) {
                continue;
            }
            if active != p
                && (js::truthy(&t["permission"])
                    || s(&t["extra"]["dispatch_mcp"])
                        .split(',')
                        .any(|x| x.trim() == "bellyflop"))
            {
                continue;
            }
            let id = if boss && active == p {
                self.saved("boss").and_then(|b| b["accountId"].as_str())
            } else {
                None
            };
            let acct = self.account_for(p, id);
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
            if v.is_null() || v["provider"].as_str().is_some_and(|id| id != p) {
                continue;
            }
            let load = self
                .processes
                .keys()
                .iter()
                .filter(|n| {
                    (!boss || *n != "boss")
                        && self.saved(n).is_some_and(|a| a["provider"] == p)
                        && self.is_working(n)
                })
                .count();
            let mut models: Vec<&str> = catalog[p]["models"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !boss && c["manualDepartment"] == true {
                if p != active {
                    continue;
                }
                models.retain(|m| t["model"] == *m);
            }
            if models.is_empty() && p == active && (boss || c["manualDepartment"] == true) {
                models.push(t["model"].as_str().unwrap_or(""));
            }
            let levels =
                crate::back::effort::catalog(p, acct.as_ref().and_then(|a| a["dir"].as_str()));
            for m in models {
                if let Some(mut pick) = rank(
                    p,
                    m,
                    v,
                    stamp,
                    j.level,
                    &s(&c["mode"]),
                    boss && active == p && t["model"] == m,
                    load,
                ) {
                    if p == "claude" || p == "codex" {
                        let options = crate::back::effort::levels(&levels, p, m);
                        let (want, min, max) =
                            j.effort(&s(&c["mode"]), pick.remaining < 10. && pick.hours > 0.5);
                        if let Some(base) = crate::back::effort::automatic(&options, want) {
                            pick.effort = history.adjust(p, m, &base, &options, min, max);
                        } else if options.is_empty() {
                            pick.effort.clear()
                        } else {
                            continue;
                        }
                    }
                    let (learned, n) = history.bonus(p, m);
                    let prior = evidence::prior(j, m, &s(&c["mode"]));
                    pick.score += learned + prior;
                    if n >= 3 {
                        pick.evidence = format!(" · {n} reviewed ({learned:+.1})")
                    } else if prior > 0. {
                        pick.evidence = " · task fit".into()
                    }
                    if best
                        .as_ref()
                        .is_none_or(|b| evidence::wins(&pick, b, &seed))
                    {
                        best = Some(pick)
                    }
                }
            }
        }
        best
    }
    pub(crate) fn route_worker(&mut self, t: Value, task: &str) -> Value {
        let c = self.routing();
        if c["auto"] != true && c["hints"] != true {
            return t;
        }
        if let Some(p) = self.choose_route(&c, &job(task), &t, false) {
            if c["hints"] == true {
                self.notify(
                    "routing:decision",
                    json!(format!("{} · {}", s(&t["name"]), p.label())),
                )
            }
            if c["auto"] == true {
                return apply_pick(t, &p);
            }
        }
        t
    }
    fn department(&mut self, role: &str, text: &str, c: &Value, j: &Job) -> Result<String> {
        let fingerprint = format!("{:x}", Sha256::digest(text.trim().as_bytes()));
        for name in self.processes.keys() {
            if let Some(a) = self.agent(&name)
                && a.template["extra"]["routing_job"] == fingerprint
            {
                return Ok(name);
            }
        }
        let all = templates::list(Path::new(&self.workspace));
        let mut t = templates::for_spawn(all, &format!("built-in:{role}+routine=once"))?;
        if let Some(Value::Array(sel)) =
            js::read_json(&self.dot().join("boss-visible-templates.json"))
            && !sel.contains(&t["file"])
        {
            bail!("Hidden department")
        }
        let p = self
            .choose_route(
                &{
                    let mut cfg = c.clone();
                    cfg["manualDepartment"] = json!(c["auto"] != true);
                    cfg
                },
                j,
                &t,
                false,
            )
            .ok_or_else(|| anyhow!("No available quota"))?;
        if c["auto"] == true {
            t = apply_pick(t, &p)
        } else if p.provider != s(&t["provider"]) || p.model != s(&t["model"]) {
            bail!("Manual department model unavailable")
        }
        t["extra"]["routing_job"] = json!(fingerprint);
        let name = format!("{role}-{}", &js::uuid()[..8]);
        let task = format!(
            "Independent {role} assignment. Read-only or draft only. Do not delegate, publish, send externally, change accounts or approve actions. Return evidence and a concise result to boss.\n{text}"
        );
        self.start_agent(&name, &t, Some("boss"), false, true)?;
        self.notify(
            "enlisted",
            json!({"name":name,"template":t,"enlistedBy":"boss"}),
        );
        let who = name.clone();
        self.send_message(&name, &task, "boss", "", move |e, r| {
            if r.is_err() {
                let _ = e.agent_action(&who, "dismiss");
                e.send_message(
                    "boss",
                    &format!("Assignment to {who} failed. Handle the original task yourself."),
                    "orchestrator",
                    "",
                    |_, _| {},
                );
            }
        });
        Ok(name)
    }
    // Only a local composer send can authorize routing. Consume its short-lived
    // ticket once, before recording the message in the selected chat.
    fn ticket(&self, text: &str) -> String {
        format!(
            "{:x}",
            Sha256::digest(
                format!(
                    "{}\0{}\0{}",
                    self.workspace,
                    self.op_id().unwrap_or_default(),
                    text.trim()
                )
                .as_bytes()
            )
        )
    }
    pub(super) fn queue_routing(&mut self, text: &str) -> Option<String> {
        let c = self.routing();
        if !["auto", "teams", "hints"].iter().any(|k| c[*k] == true) {
            return None;
        }
        let t = now();
        self.pending_routes.retain(|_, until| *until > t);
        let key = self.ticket(text);
        self.pending_routes.insert(key.clone(), t + 60000);
        Some(key)
    }
    pub(crate) fn consume_routing(&mut self, text: &str) -> Option<String> {
        let key = self.ticket(text);
        if self.pending_routes.remove(&key)? < now() {
            return None;
        }
        self.plan_turn(text)
    }
    pub(super) fn plan_turn(&mut self, text: &str) -> Option<String> {
        let c = self.routing();
        let auto = c["auto"] == true;
        let hints = c["hints"] == true;
        if !auto && !hints && c["teams"] != true || text.trim().is_empty() {
            return None;
        }
        let j = job(text);
        if j.pinned
            || j.continuation
            || self.is_working("boss")
            || self.agent("boss").is_none_or(|a| {
                a.blocked
                    || a.held
                    || a.compacting
                    || a.question.is_some()
                    || a.attention.is_some()
                    || !a.queue.is_empty()
                    || a.in_flight.is_some()
                    || a.submitting
                    || a.awaiting_answer
                    || a.answering
            })
        {
            return None;
        }
        let prev = self.saved("boss")?["template"].clone();
        let Some(p) = self.choose_route(&c, &j, &prev, true) else {
            if hints || auto || c["teams"] == true {
                self.notify(
                    "routing:decision",
                    json!("Kept current model · check available models and refresh usage."),
                )
            }
            return None;
        };
        let changed = prev["provider"] != p.provider
            || prev["model"] != p.model
            || s(&prev["effort"]) != p.effort;
        let workers_busy = self.processes.keys().iter().any(|n| {
            n != "boss"
                && (self.is_working(n)
                    || self.agent(n).is_some_and(|a| {
                        a.question.is_some()
                            || !a.queue.is_empty()
                            || a.template["extra"]["dispatch_routine"] == "once"
                    }))
        });
        if auto && changed && !workers_busy {
            let t = apply_pick(prev, &p);
            if self
                .switch_to(&json!({"provider":p.provider}), Some(&t))
                .is_err()
            {
                self.notify(
                    "routing:decision",
                    json!("Automatic switch failed · check the active model."),
                );
                return None;
            }
        }
        if hints {
            self.notify(
                "routing:decision",
                json!(format!(
                    "{} · {}",
                    if auto && !workers_busy {
                        "Selected"
                    } else {
                        "Suggested"
                    },
                    p.label()
                )),
            )
        }
        if c["teams"] == true
            && let Some(role) = j.role
            && let Ok(name) = self.department(role, text, &c, &j)
        {
            return Some(format!(
                "{text}\n\n[Dispatch] {name} already has this independent assignment. Do not duplicate it. Review its evidence when it reports, mark the task via dispatch tasks --id <id> --review accepted, rework or rejected, and report only results, changes and decisions needed."
            ));
        }
        None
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
        let pick = |v: &Value| {
            rank(
                "claude",
                "claude-sonnet-5-5",
                v,
                at,
                3,
                "balanced",
                false,
                0,
            )
        };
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
    #[test]
    #[ignore = "fresh temporary DISPATCH_HOME and benchmark fixture required"]
    fn isolated_workload_matrix() {
        let root = PathBuf::from(std::env::var_os("DISPATCH_HOME").unwrap());
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("dispatch-bench-")
        );
        fs::create_dir(&root).unwrap();
        let ws = root.join("ws");
        fs::create_dir(&ws).unwrap();
        let (mut e, _) = crate::back::engine::isolated_test_engine(&ws, PathBuf::new());
        e.demo = true;
        let dir = e.global_dir();
        assert!(dir.starts_with(&root));
        write_pretty(&dir.join("ui.json"), &json!({"usageTracking":true})).unwrap();
        let t = json!({"provider":"codex","model":"gpt-6.3-astra"});
        let cfg = json!({"mode":"balanced","claude":false,"antigravity":false});
        let key = e
            .account_for("codex", None)
            .map(|v| s(&v["id"]))
            .unwrap_or("default".into());
        write_pretty(
            &dir.join("usage.json"),
            &json!({(format!("codex:{key}")):usage(now(),80.,2.,60.)}),
        )
        .unwrap();
        write_pretty(
            &dir.join("providers.json"),
            &json!({"codex":{"models":["gpt-6.1-terra","gpt-6.2-sol","gpt-6.3-astra"]}}),
        )
        .unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("../../tools/effort-workload.json")).unwrap();
        let mut result = vec![];
        for row in cases.as_array().unwrap() {
            let choice = e
                .choose_route(&cfg, &job(row[1].as_str().unwrap()), &t, true)
                .expect("eligible task");
            result.push(json!({"case":row[0],"model":choice.model,"effort":choice.effort}));
        }
        write_pretty(&root.join("choices.json"), &json!(result)).unwrap();
    }
    #[test]
    fn effort_depends_on_creativity_risk_and_quota() {
        let creative = job("Sol üst köşeye özgün bir kalem ikonu tasarla");
        assert!(!creative.pinned);
        assert_eq!(creative.effort("balanced", false).0, "medium");
        assert_eq!(
            job("Satırdaki boşluğu kaldır lütfen")
                .effort("balanced", false)
                .0,
            "low"
        );
        assert_eq!(
            job("Fix the production regression")
                .effort("balanced", false)
                .0,
            "high"
        );
        let deep = job("Çelişen şartnameleri uzlaştır ve yeni mimari tasarla");
        assert_eq!(deep.effort("balanced", false).0, "xhigh");
        assert_eq!(deep.effort("balanced", true).0, "high");
        assert_eq!(deep.effort("economy", false).0, "high");
    }
    #[test]
    fn reset_changes_choice_but_weekly_pressure_wins() {
        let at = now();
        let score = |left, hours, weekly| {
            rank(
                "codex",
                "gpt-6.2-sol",
                &usage(at, left, hours, weekly),
                at,
                3,
                "balanced",
                false,
                0,
            )
            .unwrap()
            .score
        };
        let alt = score(65., 3., 80.);
        assert!(score(5., 0.1, 90.) > alt);
        assert!(score(5., 4., 90.) < alt);
        assert!(score(5., 0.1, 3.) < alt);
    }
    #[test]
    fn expired_missing_and_exhausted_windows_are_not_budget() {
        let at = now();
        for v in [
            Value::Null,
            usage(at, 0., 3., 80.),
            usage(at, 30., 0., 90.),
            usage(at, 60., 1., 0.),
            usage(at - 601000, 80., 2., 80.),
        ] {
            assert!(rank("codex", "gpt-6.2-sol", &v, at, 2, "balanced", false, 0).is_none())
        }
        assert!(
            rank(
                "claude",
                "claude-sonnet-5-5",
                &usage(at, 90., 1., 1.),
                at,
                1,
                "balanced",
                false,
                0
            )
            .is_none()
        );
    }
    #[test]
    fn cost_quality_and_concurrent_load() {
        let at = now();
        let v = usage(at, 80., 2., 85.);
        let score = |m, level, mode, load| {
            rank("codex", m, &v, at, level, mode, false, load)
                .unwrap()
                .score
        };
        let small = "gpt-6.1-terra";
        let big = "gpt-6.3-astra";
        assert!(score(small, 2, "balanced", 0) > score(big, 2, "balanced", 0));
        assert!(score(big, 4, "balanced", 0) > score(small, 4, "balanced", 0));
        assert!(score(big, 2, "maximum", 0) > score(small, 2, "maximum", 0));
        assert!(score(small, 3, "economy", 0) > score(small, 3, "economy", 2));
    }
    #[test]
    fn scopes_and_usage_errors() {
        let at = now();
        let mut v = usage(at, 45., 3., 40.);
        v["windows"][0]["id"] = json!("gemini-5h");
        v["windows"][1]["id"] = json!("gemini-weekly");
        v["windows"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"gemini-argon-wtu-weekly","usedPercent":100}));
        let pick = |m: &str, v: &Value| rank("antigravity", m, v, at, 3, "balanced", false, 0);
        assert!(pick("gemini-4-neon-high", &v).is_some());
        assert!(pick("gemini-4-argon-high", &v).is_none());
        v["error"] = json!("offline");
        assert!(pick("gemini-4-neon-high", &v).is_none());
    }
    #[test]
    fn opt_in_and_independent_jobs() {
        let cfg = merge(json!({"auto":false}), &json!({"hints":true})).unwrap();
        assert_eq!(cfg["auto"], false);
        assert!(merge(cfg, &json!({"auto":"true"})).is_err());
        assert_eq!(job("Instagram metni hazırla").role, Some("social"));
        assert_eq!(job("İki raporu karşılaştır").role, Some("analysis"));
        assert_eq!(job("Sunucu logları kontrol et").role, Some("operations"));
        for text in [
            "Instagram metni yaz ve yayınla",
            "Bunu analiz et",
            "Codex ile analiz et",
            "/test sunucu kontrol",
            "tek başına analiz et",
        ] {
            assert_eq!(job(text).role, None)
        }
    }
    #[test]
    #[ignore = "requires isolated temporary DISPATCH_HOME and Node"]
    fn isolated_routing() {
        let home = PathBuf::from(std::env::var_os("DISPATCH_HOME").unwrap());
        assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
        assert!(
            home.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("dispatch-route-")
        );
        fs::create_dir(&home).unwrap();
        let ws = home.join("ws");
        fs::create_dir(&ws).unwrap();
        let script = home.join("terminal.cjs");
        fs::write(
            &script,
            "process.stdin.resume();setTimeout(()=>process.exit(),20000)",
        )
        .unwrap();
        let cli = PathBuf::from(
            std::env::var_os("ROUTING_TEST_CLI").expect("path to built dispatch CLI"),
        );
        assert!(cli.is_file());
        let (mut e, mut pump) = crate::back::engine::isolated_test_engine(&ws, cli);
        e.demo = true;
        e.opts.demo_script = Some(script);
        let t = json!({"provider":"codex","model":"gpt-6.1-terra","body":"test","extra":{"dispatch_mcp":"ddgs"}});
        e.start_agent("boss", &t, None, false, false).unwrap();
        let dir = e.global_dir();
        assert!(dir.starts_with(&home));
        write_pretty(&dir.join("ui.json"), &json!({"usageTracking":true})).unwrap();
        write_pretty(
            &dir.join("providers.json"),
            &json!({"claude":{"models":["claude-sonnet-5-5"]},"codex":{"models":["gpt-6.2-sol"]}}),
        )
        .unwrap();
        let mut readings = json!({});
        for p in ["claude", "codex"] {
            let key = e
                .account_for(p, None)
                .map(|v| s(&v["id"]))
                .unwrap_or("default".into());
            readings[format!("{p}:{key}")] =
                usage(now(), if p == "codex" { 0. } else { 85. }, 2., 80.);
        }
        write_pretty(&dir.join("usage.json"), &readings).unwrap();
        let task = "İki arşivi karşılaştır";
        e.set_routing(&json!({"hints":true})).unwrap();
        e.plan_turn(task);
        assert_eq!(e.saved("boss").unwrap()["provider"], "codex");
        e.set_routing(&json!({"auto":true})).unwrap();
        assert!(e.consume_routing(task).is_none());
        assert_eq!(e.saved("boss").unwrap()["provider"], "codex");
        e.set_routing(&json!({"teams":true})).unwrap();
        e.send_call(
            json!(["boss", task]),
            Box::new(|r| {
                r.unwrap();
            }),
        );
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            pump(&mut e);
            for file in fs::read_dir(e.dot().join("inbox/boss"))
                .into_iter()
                .flatten()
                .flatten()
            {
                if file.path().extension().is_some_and(|ext| ext == "json") {
                    e.inbox_file(&file.path().to_string_lossy())
                }
            }
            if e.pending_routes.is_empty() {
                break;
            }
        }
        assert!(
            e.processes
                .keys()
                .iter()
                .any(|n| n.starts_with("analysis-"))
        );
        assert!(e.pending_routes.is_empty());
        assert_eq!(e.saved("boss").unwrap()["provider"], "claude");
        assert_eq!(
            e.saved("boss").unwrap()["template"]["extra"]["dispatch_mcp"],
            "ddgs"
        );
        assert_eq!(e.route_worker(t.clone(), task)["provider"], "claude");
        e.set_routing(&json!({"teams":true})).unwrap();
        let cfg = e.routing();
        let mut running = vec![];
        for (role, brief) in [
            ("analysis", task),
            ("social", "Instagram metni hazırla"),
            ("operations", "Test logları kontrol et"),
        ] {
            let name = e.department(role, brief, &cfg, &job(brief)).unwrap();
            assert_eq!(e.department(role, brief, &cfg, &job(brief)).unwrap(), name);
            assert_eq!(
                e.saved(&name).unwrap()["template"]["extra"]["dispatch_routine"],
                "once"
            );
            assert_eq!(e.saved(&name).unwrap()["provider"], "claude");
            running.push(name);
        }
        let mut seen = std::collections::HashSet::new();
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            pump(&mut e);
            for n in &running {
                for msg in fs::read_dir(e.dot().join("inbox").join(n))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let path = msg.path();
                    if path.extension().is_some_and(|ext| ext == "json")
                        && seen.insert(path.clone())
                    {
                        e.inbox_file(&path.to_string_lossy())
                    }
                }
            }
            if js::read_json(&e.dot().join("tasks.json"))
                .is_some_and(|board| running.iter().all(|n| board.to_string().contains(n)))
            {
                break;
            }
        }
        let board = js::read_json(&e.dot().join("tasks.json")).unwrap();
        for n in running {
            assert!(board.to_string().contains(&n));
            assert!(e.processes.has(&n));
            e.kill_agent(&n);
        }
        e.set_routing(&json!({"claude":false})).unwrap();
        assert_eq!(e.route_worker(t.clone(), task), t);
        e.set_routing(&json!({"claude":true})).unwrap();
        let at = now();
        for (key, v) in readings.as_object_mut().unwrap() {
            *v = usage(at, 70., 3., 90.);
            if key.starts_with("claude:") {
                v["windows"].as_array_mut().unwrap().push(json!({"id":"weekly-scoped-0","label":"Weekly Fable","windowMinutes":10080,"resetsAt":js::iso(at+36000000),"usedPercent":3}));
            }
        }
        write_pretty(&dir.join("usage.json"), &readings).unwrap();
        write_pretty(&dir.join("providers.json"),&json!({"claude":{"models":["claude-sonnet-5-5","claude-opus-5-5","claude-fable-5-2"]},"codex":{"models":["gpt-6.2-sol","gpt-6.3-astra"]}})).unwrap();
        let architecture = "Çelişen şartnameler için yeni mimari tasarla";
        let migration = "Implement code migration to Rust";
        let f = e.route_worker(t.clone(), architecture);
        assert_eq!(f["model"], "claude-fable-5-2");
        assert_eq!(f["effort"], "xhigh");
        let astra = e.route_worker(f.clone(), migration);
        assert_eq!(astra["model"], "gpt-6.3-astra");
        assert_eq!(astra["effort"], "high");
        e.switch_to(&json!({"provider":"claude"}), Some(&f))
            .unwrap();
        assert_eq!(
            e.agent("boss").unwrap().template["model"],
            "claude-fable-5-2"
        );
        assert!(
            e.agent("boss")
                .unwrap()
                .args
                .windows(2)
                .any(|a| a == ["--effort", "xhigh"])
        );
        e.switch_to(&json!({"provider":"codex"}), Some(&astra))
            .unwrap();
        assert_eq!(e.agent("boss").unwrap().template["model"], "gpt-6.3-astra");
        assert!(
            e.agent("boss")
                .unwrap()
                .args
                .windows(2)
                .any(|a| a == ["-c", "model_reasoning_effort=\"high\""])
        );
        e.manual_route().unwrap();
        assert_eq!(e.routing()["auto"], false);
        assert_eq!(e.routing()["hints"], true);
        e.kill_agent("boss");
    }
}
