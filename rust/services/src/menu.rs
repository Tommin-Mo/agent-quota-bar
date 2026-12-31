use super::*;
use std::collections::HashMap;

#[derive(Default)]
struct Reading {
    identity: Value,
    used: HashMap<(String, usize), f64>,
    consumed: Option<f64>,
    balance: Option<f64>,
    sample: Option<DateTime<Utc>>,
}
impl Reading {
    fn new(row: &Value) -> Self {
        let currency = presentation::credit(row)
            .map(|m| text(m, "currency"))
            .unwrap_or_default();
        let mut r = Self {
            identity: json!([
                row["localAccountID"],
                row["selectionRevision"],
                row["account"],
                currency
            ]),
            consumed: number(&row["consumed"]),
            balance: number(&row["balance"]),
            sample: parse_time(&row["sampledAt"]),
            ..Self::default()
        };
        let mut labels = HashMap::new();
        for m in list(&row["metrics"])
            .iter()
            .filter(|m| m["kind"] == "percent")
        {
            let label = text(m, "label");
            let count = labels.entry(label).or_insert(0);
            if let Some(n) = number(&m["usedPercent"])
                .or_else(|| number(&m["remainingPercent"]).map(|x| 100.0 - x))
            {
                r.used.insert((label.to_owned(), *count), n);
            }
            *count += 1;
        }
        r
    }
    fn delta(&self, old: &Reading) -> f64 {
        if self.identity != old.identity {
            return 0.0;
        }
        let percent = self
            .used
            .iter()
            .filter_map(|(key, x)| Some(x - old.used.get(key)?))
            .fold(0.0, f64::max);
        let count = self.consumed.zip(old.consumed).map_or(0.0, |(a, b)| a - b);
        let spent = self.balance.zip(old.balance).map_or(0.0, |(a, b)| b - a);
        percent.max(count).max(spent)
    }
}
#[derive(Default)]
pub struct MenuSelector {
    mode: String,
    active: String,
    pending: Option<(String, DateTime<Utc>, f64)>,
    last_switch: Option<i64>,
    readings: HashMap<String, Reading>,
    frontmost: Option<String>,
    codex_session: Option<i64>,
    opencode_session: Option<i64>,
    activity: HashMap<String, u64>,
}
fn urgent<'a>(cfg: &Value, rows: &[&'a Value]) -> Option<&'a Value> {
    rows.iter()
        .copied()
        .filter(|r| used(r) && !cached(r))
        .filter_map(|r| Some((r, presentation::risk(cfg, r)?)))
        .min_by(|(a, x), (b, y)| {
            x.0.cmp(&y.0)
                .then(x.1.total_cmp(&y.1))
                .then(text(a, "id").cmp(text(b, "id")))
        })
        .map(|(r, _)| r)
}
pub fn most_urgent(cfg: &Value, snap: &Value) -> Vec<String> {
    let rows: Vec<_> = list(&snap["providers"])
        .iter()
        .filter(|r| snapshot::visible(cfg, r) && used(r) && !cached(r))
        .collect();
    let Some(best) = urgent(cfg, &rows).and_then(|r| presentation::risk(cfg, r)) else {
        return Vec::new();
    };
    let mut ids: Vec<_> = rows
        .into_iter()
        .filter(|r| presentation::risk(cfg, r).is_some_and(|v| (v.0, v.1) == (best.0, best.1)))
        .map(|r| text(r, "id").to_owned())
        .collect();
    ids.sort_unstable();
    ids
}
pub fn risk_summary(cfg: &Value, snap: &Value) -> String {
    let ids = most_urgent(cfg, snap);
    let Some(row) = list(&snap["providers"])
        .iter()
        .find(|r| ids.first().is_some_and(|id| r["id"] == *id))
    else {
        return String::new();
    };
    let info = provider_presentation(cfg, row);
    if info["riskTier"] == 3 {
        return "当前可判断的服务均未触发警戒".into();
    }
    if ids.len() == 1 {
        return format!("{} · {}", text(row, "name"), text(&info, "riskDescription"));
    }
    format!(
        "{} 家{}",
        ids.len(),
        if info["riskTier"] == 0 {
            "已耗尽"
        } else {
            "并列紧张"
        }
    )
}
/// Startup worker only. Retain scores, never account identifiers or history rows.
/// Match Swift's last seven local dates (including today), even across DST.
pub fn prepare_activity(history: &Value, opencode_ms: Option<i64>, now: i64) -> Value {
    let today = local(now).date_naive();
    let mut scores = HashMap::<&str, u64>::new();
    for entry in list(&history["entries"]) {
        let id = text(entry, "provider");
        let Ok(date) = NaiveDate::parse_from_str(text(entry, "date"), "%Y-%m-%d") else {
            continue;
        };
        if !valid_id(id) || !(0..7).contains(&(today - date).num_days()) {
            continue;
        }
        let positive = |v: &Value| v.as_f64().is_some_and(|n| n > 0.);
        let spent = positive(&entry["dailyDelta"])
            || positive(&entry["cost"])
            || entry["dailyTotals"]
                .as_object()
                .is_some_and(|m| m.values().any(positive));
        let count = entry["activeIntervals"]
            .as_u64()
            .unwrap_or_default()
            .saturating_add(u64::from(spent));
        if count > 0 {
            let score = scores.entry(id).or_default();
            *score = score.saturating_add(count)
        }
    }
    let session = opencode_ms.filter(|&ms| ms > 0).map(|ms| ms / 1000);
    json!({"scores":scores, "opencode":session})
}
impl MenuSelector {
    /// Apply the completed startup fallback after a fast cache-only preview.
    /// A real spend already observed by this selector must keep priority.
    pub fn select_startup(
        &mut self,
        cfg: &Value,
        snap: &Value,
        activity: &Value,
        now: i64,
    ) -> Value {
        self.codex_session = activity["codex"].as_i64();
        self.set_activity(activity["opencode"].as_i64(), &activity["scores"]);
        if self.last_switch.is_none() && self.mode == "auto" {
            self.active.clear();
        }
        self.select(cfg, snap, now)
    }
    /// Only a known service ID is retained. No app names or window contents.
    pub fn set_frontmost(&mut self, provider: Option<String>) {
        self.frontmost = provider;
    }
    /// Optional startup fallback only. The UI supplies the existing seven-day summary.
    pub fn set_activity(&mut self, opencode_session: Option<i64>, scores: &Value) {
        self.opencode_session = opencode_session;
        self.activity.clear();
        if let Some(entries) = scores.as_object() {
            for (id, v) in entries {
                if let Some(n) = v.as_u64().filter(|n| *n > 0) {
                    self.activity.insert(id.clone(), n);
                }
            }
        }
    }
    fn detect(&mut self, rows: &[&Value], at: DateTime<Utc>, now: i64) {
        self.readings
            .retain(|id, _| rows.iter().any(|r| r["id"] == *id));
        if self
            .pending
            .as_ref()
            .is_some_and(|(id, _, _)| !rows.iter().any(|r| r["id"] == *id && used(r) && !cached(r)))
        {
            self.pending = None
        }
        for row in rows.iter().copied().filter(|r| used(r) && !cached(r)) {
            let r = Reading::new(row);
            let id = text(row, "id");
            // A partial read can update the snapshot while leaving other rows
            // untouched. Only a new observation may signal actual spending.
            if !row["sampledAt"].is_null()
                && r.sample
                    .is_none_or(|t| !(0..=900).contains(&now.saturating_sub(t.timestamp())))
            {
                if self.pending.as_ref().is_some_and(|e| e.0 == id) {
                    self.pending = None;
                }
                continue;
            }
            let at = r.sample.unwrap_or(at);
            if let Some(prev) = self.readings.get(id) {
                if prev.identity != r.identity && self.pending.as_ref().is_some_and(|e| e.0 == id) {
                    self.pending = None
                }
                if prev.identity == r.identity && prev.sample.is_some() && r.sample <= prev.sample {
                    continue;
                }
                let delta = r.delta(prev);
                if delta > 0.0001
                    && self
                        .pending
                        .as_ref()
                        .is_none_or(|(_, old, size)| at > *old || (at == *old && delta > *size))
                {
                    self.pending = Some((id.to_owned(), at, delta));
                }
            }
            self.readings.insert(id.to_owned(), r);
        }
    }
    pub fn select(&mut self, cfg: &Value, snap: &Value, now: i64) -> Value {
        let mode = cfg["menuBarMode"].as_str().unwrap_or("auto");
        let snap = current_accounts(cfg, snap);
        let rows: Vec<_> = list(&snap["providers"])
            .iter()
            .filter(|r| snapshot::visible(cfg, r))
            .collect();
        let find = |id: &str| rows.iter().copied().find(|r| r["id"] == id);
        let mut changes = json!({});
        if self.mode != mode {
            self.mode = mode.into();
            self.active.clear();
            self.readings.clear();
            self.pending = None;
            self.last_switch = None;
        }
        let fixed = text(cfg, "menuBarProvider");
        let fallback = || {
            urgent(cfg, &rows)
                .or_else(|| rows.iter().copied().find(|r| used(r)))
                .or_else(|| rows.first().copied())
                .map(|r| text(r, "id"))
                .unwrap_or("quota")
        };
        if mode == "fixed" && !fixed.is_empty() && fixed != "auto" {
            self.active = fixed.to_owned();
            if !find(fixed).is_some_and(used) {
                return json!({"providerID":fixed,"value":"!","remaining":null,"severity":"neutral","tooltip":format!("{fixed} 已隐藏、停用或暂不可用"),"changes":changes});
            }
        } else if mode == "merged" {
            self.active = fallback().to_owned();
        } else {
            self.detect(
                &rows,
                parse_time(&snap["updatedAt"]).unwrap_or_else(|| utc(now)),
                now,
            );
            let available = |id: &str| {
                find(id).is_some_and(|r| used(r) && presentation::risk(cfg, r).is_some())
            };
            // Update the baselines above even while a service is in front.
            // Otherwise a background refresh can steal the menu on deactivation.
            if let Some(id) = self.frontmost.as_deref().filter(|id| available(id)) {
                self.pending = None;
                if self.active != id {
                    self.active = id.to_owned();
                    self.last_switch = Some(now);
                }
            } else if self.last_switch.is_none_or(|t| now.saturating_sub(t) >= 2) {
                if let Some((id, _, _)) = self.pending.take() {
                    self.active = id;
                    self.last_switch = Some(now);
                    changes = json!({"lastActiveProvider":self.active,"lastActiveAt":iso(now)});
                }
            }
            if !available(&self.active) {
                let last = text(cfg, "lastActiveProvider");
                let last_at = unix(&cfg["lastActiveAt"]);
                let recent = |t: i64| (0..7 * 86400).contains(&now.saturating_sub(t));
                let stored = self
                    .activity
                    .iter()
                    .filter(|(id, _)| available(id))
                    .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                    .map(|(id, _)| id.as_str());
                let last_valid = available(last)
                    && (cfg["lastActiveAt"].is_null() || last_at.is_some_and(recent));
                let recent_codex = self.codex_session.is_some_and(|t| {
                    (0..1800).contains(&now.saturating_sub(t))
                        && (!last_valid || last_at.is_none_or(|saved| t > saved))
                        && available("codex")
                });
                if recent_codex {
                    self.active = "codex".to_owned();
                } else if last_valid {
                    self.active = last.to_owned();
                } else if let Some(id) = self
                    .opencode_session
                    .filter(|t| recent(*t) && available("opencode"))
                    .map(|_| "opencode")
                    .or(stored)
                {
                    self.active = id.to_owned();
                    changes = json!({"lastActiveProvider":self.active,"lastActiveAt":iso(now)});
                } else {
                    self.active = fallback().to_owned()
                }
            }
        }
        let Some(row) = find(&self.active) else {
            return json!({"providerID":"quota","value":"","remaining":null,"severity":"neutral","tooltip":"没有可显示的 Agent","changes":changes});
        };
        let info = provider_presentation(cfg, row);
        let m = if mode == "merged" {
            &info["riskMetric"]
        } else {
            &info["primaryMetric"]
        };
        let remaining = number(&m["remainingPercent"]);
        let value = if m.is_null() {
            String::from("–")
        } else if let Some(p) = remaining {
            quota_percent_text(cfg, p)
        } else {
            value_text(cfg, m)
        };
        let severity = if cached(row) || snap["isOffline"] == true {
            "neutral"
        } else {
            remaining
                .map(|n| presentation::severity(cfg, n))
                .unwrap_or_else(|| text(&info, "health"))
        };
        let label = text(m, "label");
        let mut details = vec![
            text(row, "name").to_owned(),
            if remaining.is_some() {
                format!("{label}剩余 {value}%")
            } else if m.is_null() {
                text(&info, "connection").into()
            } else {
                format!("{label} {value}")
            },
        ];
        if used(row)
            && info["riskTier"].as_u64().is_some_and(|t| t <= 2)
            && *m != info["riskMetric"]
        {
            details.push(text(&info, "riskDescription").to_owned())
        }
        if cached(row) {
            let when = unix(&row["sampledAt"])
                .map(|t| local(t).format("%m/%d %H:%M").to_string())
                .unwrap_or_else(|| "上次成功读取".to_owned());
            details.push(format!("缓存 · {when}"))
        }
        json!({"providerID":self.active,"value":value,"remaining":remaining,"severity":severity,"tooltip":details.join(" · "),"changes":changes})
    }
}
