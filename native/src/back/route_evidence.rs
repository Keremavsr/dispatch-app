//! Weak, version-specific starting preferences. Only comparable lead-reviewed
//! work from the current operation can change them. No prompt leaves the board.
use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Field {
    Constraints,
    DataEngineering,
    Migration,
    Interface,
    Repair,
    Synthesis,
    Finance,
    Legal,
    Quantitative,
    Education,
    Creative,
    Media,
    Operations,
    Programming,
    General,
}
impl Field {
    pub(super) fn detect(
        lower: &str,
        words: &[&str],
        code: bool,
        social: bool,
        analysis: bool,
        ops: bool,
    ) -> Self {
        use Field::*;
        let any = |items: &[&str]| items.iter().any(|x| words.contains(x));
        let has = |items: &[&str]| items.iter().any(|x| lower.contains(x));
        if has(&[
            "conflicting requirements",
            "conflicting constraints",
            "çelişen şart",
            "çelişkili şart",
            "çelişen gereksinim",
            "tutarlılık kural",
            "distributed consensus",
            "new architecture",
            "yeni mimari",
            "architecture tradeoff",
            "multiple constraints",
            "çoklu kısıt",
        ]) {
            Constraints
        } else if any(&["migration", "porting", "taşı", "göç", "migrate", "rewrite"])
            && (code
                || any(&["rust", "python", "golang", "typescript", "java", "csharp"])
                || has(&["code migration", "davranışı koru"]))
        {
            Migration
        } else if any(&["etl", "dbt", "warehouse", "airflow"])
            || has(&[
                "data pipeline",
                "veri hattı",
                "data engineering",
                "veri ambarı",
                "schema evolution",
                "şema evrimi",
                "data lineage",
            ])
        {
            DataEngineering
        } else if any(&[
            "frontend",
            "ui",
            "arayüz",
            "arayüzü",
            "figma",
            "css",
            "responsive",
            "dashboard",
        ]) || has(&["ön yüz", "front-end", "landing page", "pixel perfect"])
        {
            Interface
        } else if any(&[
            "blender", "unreal", "3d", "video", "audio", "kurgu", "gameplay",
        ]) {
            Media
        } else if any(&[
            "debug",
            "regression",
            "stacktrace",
            "terminal",
            "crash",
            "segfault",
        ]) || has(&[
            "hata ayıkla",
            "kök neden",
            "root cause",
            "build failure",
            "derleme hatası",
        ]) {
            Repair
        } else if any(&[
            "finance",
            "forecast",
            "financial",
            "finans",
            "finansal",
            "bilanço",
            "spreadsheet",
            "excel",
            "muhasebe",
            "accounting",
        ]) {
            Finance
        } else if any(&[
            "legal",
            "hukuk",
            "sözleşme",
            "sözleşmeyi",
            "contract",
            "mevzuat",
            "hukuki",
        ]) {
            Legal
        } else if any(&[
            "statistics",
            "istatistik",
            "matematik",
            "matematiksel",
            "ispat",
            "theorem",
            "proof",
            "equation",
            "denklem",
        ]) {
            Quantitative
        } else if any(&[
            "education",
            "müfredat",
            "lesson",
            "curriculum",
            "sınav",
            "eğitim",
            "ders",
        ]) {
            Education
        } else if social
            || any(&[
                "novel",
                "story",
                "kurgu",
                "roman",
                "senaryo",
                "copywriting",
                "essay",
                "öykü",
            ])
        {
            Creative
        } else if analysis
            || any(&[
                "synthesis",
                "documents",
                "belgeleri",
                "literatür",
                "sources",
                "kaynakları",
                "rapor",
            ])
        {
            Synthesis
        } else if code {
            Programming
        } else if ops {
            Operations
        } else {
            General
        }
    }
    pub(super) fn floor(self) -> u8 {
        use Field::*;
        match self {
            Constraints | Migration => 4,
            DataEngineering | Interface | Repair | Synthesis | Media | Finance | Legal
            | Quantitative => 3,
            _ => 1,
        }
    }
}
pub(super) fn prior(j: &Job, m: &str, mode: &str) -> f64 {
    use Field::*;
    let weight = match (j.field, m) {
        (Constraints | DataEngineering, "claude-fable-5-2") => 8.,
        (Migration | Interface, "gpt-6.3-astra") => 7.,
        (Repair, "gpt-6.3-astra") => 4.,
        (Finance, "gpt-6.3-astra") => 2.,
        (Synthesis, "claude-opus-5-5") => 3.,
        _ => 0.,
    };
    weight * if mode == "economy" { 0.5 } else { 1. }
}

// Break exact ties by provider first so a larger catalog buys no more chances.
pub(super) fn wins(a: &Pick, b: &Pick, seed: &str) -> bool {
    let key = |p: &Pick| {
        (
            Sha256::digest(format!("{seed}/{}", p.provider)),
            Sha256::digest(format!("{seed}/{}", p.model)),
        )
    };
    a.score > b.score || (a.score == b.score && key(a) > key(b))
}

// Use a measured session-window difference only for an isolated assignment.
// Snapshots and account identifiers never enter the board.
fn snapshot(v: &Value, at: i64) -> Option<(i64, i64, f64)> {
    let read = js::from_iso(v["updatedAt"].as_str()?)?;
    if !(0..=60000).contains(&(at - read)) || v["stale"] == true || js::truthy(&v["error"]) {
        return None;
    }
    let w = v["windows"].as_array()?.iter().find(|w| {
        matches!(w["id"].as_str(), Some("session" | "primary" | "gemini-5h"))
            && w["windowMinutes"].as_f64() == Some(300.)
    })?;
    let reset = js::from_iso(w["resetsAt"].as_str()?)?;
    let used = w["usedPercent"].as_f64()?;
    (reset > at && (0.0..=100.).contains(&used)).then_some((read, reset, used))
}
fn delta(first: (i64, i64, f64), last: (i64, i64, f64)) -> Option<f64> {
    (last.0 > first.0 && first.1 == last.1 && last.2 > first.2).then_some(last.2 - first.2)
}
impl Engine {
    pub(crate) fn observe_route_card(&mut self, msg: &Value, at: i64) {
        let Some(c) = self
            .board
            .routing_cards()
            .iter()
            .rev()
            .find(|c| c["id"] == msg["id"] || c["finalMessageId"] == msg["id"])
        else {
            return;
        };
        let id = s(&c["id"]);
        let name = s(&c["agent"]);
        let p = s(&c["assignedProvider"]);
        if !PROVIDERS.contains(&p.as_str()) || id.is_empty() {
            return;
        }
        let start = c["status"] == "working";
        let before = self.quota_starts.remove(&id);
        if !start && before.is_none() {
            return;
        }
        if !self.usage_tracking() {
            self.quota_starts.clear();
            return;
        }
        let cfg = self.routing();
        if cfg["auto"] != true && cfg["teams"] != true && cfg["hints"] != true {
            return;
        }
        if self
            .processes
            .keys()
            .iter()
            .any(|n| n != &name && self.agent(n).is_some_and(|a| a.template["provider"] == p))
        {
            self.quota_starts
                .retain(|_, (provider, _, _)| provider != &p);
            return;
        }
        let Some(sv) = self.saved(&name) else { return };
        if sv["provider"] != p || sv["model"] != c["assignedModel"] {
            return;
        }
        let account = sv["accountId"].as_str().unwrap_or("default").to_owned();
        let Some(v) = crate::back::engine_ipc2::USAGE
            .get()
            .and_then(|u| u.latest_reading(&p, &account))
        else {
            return;
        };
        let Some(sample) = snapshot(&v, at) else {
            return;
        };
        if start {
            self.quota_starts.retain(|_, (_, _, snap)| snap.1 > at);
            self.quota_starts.insert(id, (p, account, sample));
        } else if let Some((old, key, first)) = before
            && old == p
            && key == account
            && let Some(points) = delta(first, sample)
        {
            self.board.record_session_delta(&id, points);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn candidate(p: &str, m: &str, brief: &str) -> Option<Pick> {
        let at = 1700000000000_i64;
        let j = job(brief);
        let mut v = json!({"updatedAt":js::iso(at),"windows":[{"id":"session","usedPercent":30,"resetsAt":js::iso(at+10800000),"windowMinutes":300}]});
        if p == "claude" {
            v["windows"].as_array_mut()?.push(json!({"id":"weekly-scoped-0","label":"Weekly Fable","usedPercent":5,"resetsAt":js::iso(at+36000000),"windowMinutes":10080}))
        }
        let mut choice = rank(p, m, &v, at, j.level, "balanced", false, 0)?;
        choice.score += prior(&j, m, "balanced");
        Some(choice)
    }
    #[test]
    fn needs_change_the_result() {
        for (brief, fable) in [
            ("Çelişen şartnameler için yeni mimari tasarla", true),
            (
                "Design new architecture with conflicting requirements",
                true,
            ),
            ("Complex data pipeline architecture", true),
            ("Code migration to Rust preserving behavior", false),
            ("Build production frontend from Figma", false),
        ] {
            let f = candidate("claude", "claude-fable-5-2", brief).unwrap();
            let a = candidate("codex", "gpt-6.3-astra", brief).unwrap();
            assert_eq!(f.score > a.score, fable, "{brief}");
        }
        assert!(
            candidate(
                "claude",
                "claude-fable-5-2",
                "Summarize the following three lines"
            )
            .is_none()
        );
    }
    #[test]
    fn separate_non_code_profiles() {
        for (brief, field) in [
            ("Finansal tabloları analiz et", Field::Finance),
            ("Sözleşmeyi analiz et", Field::Legal),
            ("Matematiksel ispat hazırla", Field::Quantitative),
            ("Ders planı hazırla", Field::Education),
            ("Create a Blender video", Field::Media),
            ("Write a short story", Field::Creative),
        ] {
            assert_eq!(job(brief).field, field);
        }
        assert_eq!(
            prior(&job("Write a short story"), "gpt-6.3-astra", "balanced"),
            0.
        );
    }
    #[test]
    fn ties_ignore_catalog_order_and_model_count() {
        let brief = "Implement a simple service";
        let sol = candidate("codex", "gpt-6.2-sol", brief).unwrap();
        let sonnet = candidate("claude", "claude-sonnet-5-5", brief).unwrap();
        assert_eq!(sol.score, sonnet.score);
        let mut duplicate = sol.clone();
        duplicate.model = "gpt-6.1-sol".into();
        let mut count = 0;
        for i in 0..512 {
            let seed = i.to_string();
            let chosen = wins(&sol, &sonnet, &seed);
            assert_ne!(chosen, wins(&sonnet, &sol, &seed));
            assert_eq!(chosen, wins(&duplicate, &sonnet, &seed));
            count += chosen as usize
        }
        assert!((200..312).contains(&count));
    }
    #[test]
    fn fable_limits_are_scoped() {
        let at = 1700000000000_i64;
        let mut v = json!({"updatedAt":js::iso(at),"windows":[{"id":"weekly","windowMinutes":10080,"usedPercent":10,"resetsAt":js::iso(at+3600000)}]});
        let pick = |m, v: &Value| rank("claude", m, v, at, 4, "balanced", false, 0);
        assert!(pick("claude-fable-5-2", &v).is_none());
        v["windows"].as_array_mut().unwrap().push(json!({"id":"weekly-scoped-0","label":"Weekly Fable","usedPercent":100,"resetsAt":js::iso(at+3600000),"windowMinutes":10080}));
        assert!(pick("claude-fable-5-2", &v).is_none());
        assert!(pick("claude-opus-5-5", &v).is_some());
        v["windows"][1]["usedPercent"] = json!(10);
        assert!(pick("claude-fable-5-2", &v).is_some());
        v["windows"][0]["usedPercent"] = json!(99);
        assert!(pick("claude-fable-5-2", &v).is_none());
    }
    #[test]
    fn session_samples_require_fresh_matching_windows() {
        let at = 1700000000000_i64;
        let v = json!({"updatedAt":js::iso(at),"windows":[{"id":"primary","windowMinutes":300,"usedPercent":10,"resetsAt":js::iso(at+3600000)}]});
        let a = snapshot(&v, at).unwrap();
        assert!(snapshot(&v, at + 61000).is_none());
        assert_eq!(delta(a, a), None);
        assert_eq!(delta(a, (at + 30000, a.1, 12.)), Some(2.));
        assert_eq!(delta(a, (at + 30000, a.1 + 1, 12.)), None);
    }
    #[test]
    fn resource_costs_only_compare_valid_samples() {
        let mut h = History::default();
        for (p, m, x) in [
            ("codex", "a", 1.),
            ("codex", "b", 4.),
            ("claude", "c", 100.),
        ] {
            h.0.insert(
                format!("{p}/{m}"),
                Stats {
                    n: 6,
                    quality: 6.,
                    times: vec![5.; 6],
                    quota: vec![x; 3],
                    tokens: vec![x; 3],
                },
            );
        }
        assert!(h.bonus("codex", "a").0 > h.bonus("claude", "c").0);
        assert!(h.bonus("codex", "b").0 < h.bonus("claude", "c").0);
        assert!(median(&[1., 2.]).is_none());
        assert_eq!(median(&[1., 2., 1000.]), Some(2.));
    }
    #[test]
    fn blanket_acceptance_never_buys_quality_points() {
        let mut h = History::default();
        for (m, n) in [("a", 3), ("b", 60)] {
            h.0.insert(
                format!("demo/{m}"),
                Stats {
                    n,
                    quality: n as f64,
                    ..Default::default()
                },
            );
        }
        assert_eq!(h.bonus("demo", "a").0, 0.);
        assert_eq!(h.bonus("demo", "b").0, 0.);
    }
    #[test]
    fn effort_history_needs_both_levels_and_respects_floor() {
        let mut h = History::default();
        let allowed = ["medium".to_string(), "high".to_string()];
        let add = |h: &mut History, level: &str, n: usize, q: f64| {
            h.1.entry("p/m".into()).or_default().insert(
                level.into(),
                Stats {
                    n,
                    quality: q,
                    ..Default::default()
                },
            );
        };
        add(&mut h, "medium", 3, 3.);
        add(&mut h, "high", 2, -2.);
        assert_eq!(
            h.adjust("p", "m", "high", &allowed, "medium", "high"),
            "high"
        );
        add(&mut h, "high", 3, -3.);
        assert_eq!(
            h.adjust("p", "m", "high", &allowed, "medium", "high"),
            "medium"
        );
        assert_eq!(h.adjust("p", "m", "high", &allowed, "high", "high"), "high");
    }
    #[test]
    fn learning_requires_matching_reviews_and_comparable_tasks() {
        let root = std::env::temp_dir().join(js::uuid());
        let at = now();
        let mut cards = vec![];
        let start = js::iso(at - 120000);
        let end = js::iso(at - 3000);
        let text = "Build production frontend from Figma";
        for i in 0..10 {
            let id = format!("fixture-{i}");
            let model = if i < 5 {
                "gpt-6.3-astra"
            } else {
                "gpt-6.2-astra"
            };
            let verdict = if i < 5 { "rejected" } else { "accepted" };
            let key = Sha256::digest([&*id, &start, "worker", "boss"].join("\0"));
            let f = root.join("task-reviews").join(format!("{key:x}.json"));
            write_pretty(&f,&json!({"Review":verdict,"Decisions":[{"Actor":if i==0{"worker"}else{"boss"},"Review":verdict,"At":js::iso(at-500)}]})).unwrap();
            cards.push(json!({"id":id,"text":text,"status":"done","lead":"boss","agent":"worker","finalMessageId":format!("response-{i}"),"startedAt":start,"endedAt":end,"observedUsage":{"codex":{"model":model,"input":20,"output":50}}}));
        }
        cards.push(cards[1].clone());
        for card in &mut cards {
            card["permission"] = json!("bypass");
            card["autoApprove"] = json!(true);
            card["observedUsage"]["codex"]["effort"] = json!("medium");
        }
        let mut unreviewed = cards[0].clone();
        unreviewed["id"] = json!("no-review");
        unreviewed["review"] = json!("accepted");
        cards.push(unreviewed);
        let goal = job(text);
        let history = History::load(&root, &cards, &goal, at);
        assert_eq!(history.1["codex/gpt-6.3-astra"]["medium"].n, 4);
        let (bad, n) = history.bonus("codex", "gpt-6.3-astra");
        assert_eq!(n, 4);
        let (good, n) = history.bonus("codex", "gpt-6.2-astra");
        assert_eq!(n, 5);
        assert!(good > bad + prior(&goal, "gpt-6.3-astra", "balanced"));
        assert_eq!(
            History::load(&root, &cards[..3], &goal, at).bonus("codex", "gpt-6.3-astra"),
            (0., 2)
        );
        assert!(
            History::load(
                &root,
                &cards,
                &job("Çelişen şartnameler için yeni mimari tasarla"),
                at
            )
            .0
            .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[derive(Default)]
struct Stats {
    n: usize,
    quality: f64,
    times: Vec<f64>,
    tokens: Vec<f64>,
    quota: Vec<f64>,
}
#[derive(Default)]
pub(super) struct History(
    HashMap<String, Stats>,
    HashMap<String, HashMap<String, Stats>>,
);
fn median(xs: &[f64]) -> Option<f64> {
    if xs.len() < 3 {
        return None;
    }
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    Some((v[v.len() / 2] + v[(v.len() - 1) / 2]) / 2.)
}
fn efficiency(value: Option<f64>, peers: impl Iterator<Item = Option<f64>>) -> f64 {
    let Some(x) = value else { return 0. };
    let others: Vec<_> = peers.flatten().collect();
    if others.is_empty() {
        return 0.;
    }
    let avg = others.iter().sum::<f64>() / others.len() as f64;
    ((avg / x).log2()).clamp(-1., 1.)
}
impl History {
    pub(super) fn load(root: &Path, cards: &[Value], goal: &Job, stamp: i64) -> Self {
        let mut h = Self::default();
        let mut seen = std::collections::HashSet::new();
        for c in cards.iter().rev().take(200) {
            if c["status"] != "done" || !c["reason"].is_null() || !js::truthy(&c["finalMessageId"])
            {
                continue;
            }
            let (Some(start), Some(end)) = (
                c["startedAt"].as_str().and_then(js::from_iso),
                c["endedAt"].as_str().and_then(js::from_iso),
            ) else {
                continue;
            };
            if start >= end || end > stamp || start < stamp - 90 * 86400000_i64 {
                continue;
            }
            let text = c["text"].as_str().unwrap_or_default();
            let brief = if text.starts_with("Independent ")
                && text.contains("Return evidence and a concise result to boss.")
            {
                text.split_once('\n').map_or(text, |(_, b)| b)
            } else {
                text
            };
            if brief.is_empty() {
                continue;
            }
            let past = job(brief);
            if past.field != goal.field || past.level != goal.level {
                continue;
            }
            let parts = ["id", "startedAt", "agent", "lead"].map(|k| s(&c[k]));
            if parts.iter().any(String::is_empty) || !seen.insert(parts[0].clone()) {
                continue;
            }
            let key = Sha256::digest(parts.join("\0"));
            let Some(review) =
                js::read_json(&root.join("task-reviews").join(format!("{key:x}.json")))
            else {
                continue;
            };
            let Some(d) = review["Decisions"].as_array().and_then(|a| a.last()) else {
                continue;
            };
            if d["Actor"] != c["lead"]
                || review["Review"] != d["Review"]
                || !d["At"]
                    .as_str()
                    .and_then(js::from_iso)
                    .is_some_and(|t| end <= t && t <= stamp)
            {
                continue;
            }
            let q = match d["Review"].as_str() {
                Some("accepted") => 1.,
                Some("rework") => -0.5,
                Some("rejected") => -1.,
                _ => continue,
            };
            let mut tokens = None;
            let (p, m) = if let Some(u) = c["observedUsage"].as_object().filter(|u| !u.is_empty()) {
                if u.len() != 1 {
                    continue;
                }
                let (p, row) = u.iter().next().unwrap();
                if let (Some(i), Some(o)) = (row["input"].as_u64(), row["output"].as_u64())
                    && i.saturating_add(o) > 0
                {
                    tokens = Some(i.saturating_add(o) as f64)
                }
                (p.as_str(), row["model"].as_str().unwrap_or_default())
            } else {
                (
                    c["assignedProvider"].as_str().unwrap_or_default(),
                    c["assignedModel"].as_str().unwrap_or_default(),
                )
            };
            if tier(p, m).is_none() {
                continue;
            }
            let key = format!("{p}/{m}");
            let mut rows = vec![h.0.entry(key.clone()).or_default()];
            if let Some(level) = c["observedUsage"][p]["effort"]
                .as_str()
                .filter(|x| matches!(*x, "low" | "medium" | "high" | "xhigh"))
            {
                rows.push(h.1.entry(key).or_default().entry(level.into()).or_default());
            }
            for st in rows {
                st.n += 1;
                let retries = review["Retries"].as_u64().unwrap_or_default().min(3);
                st.quality += q - retries as f64 * 0.2;
                if q > 0. {
                    st.times.push((end - start) as f64);
                    if c["assignedProvider"] == p
                        && c["assignedModel"] == m
                        && let Some(x) = c["sessionDeltaPoints"]
                            .as_f64()
                            .filter(|x| *x > 0. && *x <= 100.)
                    {
                        st.quota.push(x)
                    }
                    if let Some(n) = tokens {
                        st.tokens.push(n)
                    }
                }
            }
        }
        h
    }
    // Compare measured adjacent effort settings only. Missing effort (including
    // an unknown or mixed transcript) is never imputed from a user preference.
    pub(super) fn adjust(
        &self,
        p: &str,
        m: &str,
        base: &str,
        allowed: &[String],
        floor: &str,
        ceiling: &str,
    ) -> String {
        let levels = ["low", "medium", "high", "xhigh"];
        let index = |s: &str| levels.iter().position(|x| *x == s).unwrap_or(1);
        let Some(series) = self.1.get(&format!("{p}/{m}")) else {
            return base.into();
        };
        let get = |l: &str| series.get(l).filter(|s| s.n >= 3);
        let Some(a) = get(base) else {
            return base.into();
        };
        let mut result = base;
        let mut margin = 0.75;
        for l in levels {
            if l == base
                || !allowed.iter().any(|x| x == l)
                || index(base).abs_diff(index(l)) > 1
                || index(l) < index(floor)
                || index(l) > index(ceiling)
            {
                continue;
            }
            let Some(b) = get(l) else { continue };
            let quality = |s: &Stats| s.quality / s.n as f64;
            let relative = |x: &[f64], y: &[f64]| efficiency(median(x), [median(y)].into_iter());
            let diff = quality(b) - quality(a);
            if diff < -0.05 {
                continue;
            }
            let gain = 16. * diff
                + relative(&b.times, &a.times)
                + relative(&b.tokens, &a.tokens)
                + 2. * relative(&b.quota, &a.quota);
            if gain > margin {
                margin = gain;
                result = l
            }
        }
        result.to_owned()
    }
    pub(super) fn bonus(&self, p: &str, m: &str) -> (f64, usize) {
        let key = format!("{p}/{m}");
        let Some(st) = self.0.get(&key) else {
            return (0., 0);
        };
        if st.n < 3 {
            return (0., st.n);
        }
        let peers = || self.0.iter().filter(|(k, _)| *k != &key);
        let speed = efficiency(median(&st.times), peers().map(|(_, x)| median(&x.times)));
        // Compare tokens only inside a provider. Token counts are not subscription charges.
        let volume = efficiency(
            median(&st.tokens),
            peers()
                .filter(|(k, _)| k.split_once('/').is_some_and(|(provider, _)| provider == p))
                .map(|(_, x)| median(&x.tokens)),
        );
        let quota = efficiency(
            median(&st.quota),
            peers()
                .filter(|(k, _)| k.split_once('/').is_some_and(|(provider, _)| provider == p))
                .map(|(_, x)| median(&x.quota)),
        );
        let n = st.n as f64;
        let confidence = n / (n + 5.);
        // An always-accepting lead provides no evidence of a quality difference.
        let comparable: Vec<_> = self
            .0
            .values()
            .filter(|row| row.n >= 3)
            .map(|row| row.quality / row.n as f64)
            .collect();
        let avg = comparable.iter().sum::<f64>() / comparable.len() as f64;
        let relative = if comparable.len() > 1 {
            st.quality / n - avg
        } else {
            (st.quality / n - 0.25).min(0.)
        };
        (
            (confidence * (16. * relative + 2. * speed + 2. * volume + 3. * quota))
                .clamp(-16., 14.),
            st.n,
        )
    }
}
