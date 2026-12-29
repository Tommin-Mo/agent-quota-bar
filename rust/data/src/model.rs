use serde_json::{json, Value};
pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub(crate) fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(crate) fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}
pub(crate) fn ratio(v: &Value) -> Option<f64> {
    number(v).filter(|x| (0.0..=100.0).contains(x))
}
pub(crate) fn enabled(config: &Value, id: &str) -> bool {
    config["providers"][id]["enabled"] != false
}
/// A single pre-list account had no local key. Giving it its first card must
/// not create a new budget, daily receipt, or low-balance notification.
/// "default" by itself is just a normal key in older multi-account configs.
pub fn wallet_owner(settings: &Value) -> &str {
    let id = text(&settings["activeAccount"]);
    let accounts = array(&settings["accounts"]);
    let implicit = accounts
        .first()
        .is_some_and(|row| row["id"] == id && row["fromImplicitAccount"] == true);
    if implicit
        || id == "default"
            && accounts
                .iter()
                .any(|row| row["id"] == id && row["fromSingleAccount"] == true)
    {
        ""
    } else {
        id
    }
}

pub fn local_account_id(settings: &Value) -> String {
    let key = wallet_owner(settings);
    let revision = text(&settings["quotaRevision"]);
    match (key, revision) {
        ("", rev) => rev.to_owned(),
        (id, "") => id.to_owned(),
        (id, rev) => format!("{id}:{rev}"),
    }
}

pub(crate) fn current(provider: &Value, config: &Value) -> bool {
    let id = text(&provider["id"]);
    let settings = &config["providers"][id];
    let wanted = local_account_id(settings);
    !id.is_empty()
        && (settings.is_object() || settings.is_null())
        && ["activeAccount", "quotaRevision", "selectionRevision"]
            .iter()
            .all(|k| settings[*k].is_null() || settings[*k].is_string())
        && ["localAccountID", "selectionRevision"]
            .iter()
            .all(|k| provider[*k].is_null() || provider[*k].is_string())
        && text(&provider["localAccountID"]) == wanted
        && text(&provider["selectionRevision"]) == text(&settings["selectionRevision"])
}

pub fn current_accounts(snapshot: &Value, config: &Value) -> Value {
    let mut result = snapshot.clone();
    if let Some(rows) = result.get_mut("providers").and_then(Value::as_array_mut) {
        rows.retain(|p| current(p, config));
    }
    result
}

pub(crate) fn credit(provider: &Value) -> Option<&Value> {
    array(&provider["metrics"])
        .iter()
        .find(|metric| metric["kind"] == "credit")
}

pub fn identity(provider: &Value) -> String {
    [
        text(&provider["localAccountID"]),
        text(&provider["account"]),
        credit(provider).map(|c| text(&c["currency"])).unwrap_or(""),
    ]
    .join("|")
}

pub fn remaining_number(provider: &Value) -> Option<f64> {
    if let Some(v) = number(&provider["balance"]) {
        return Some(v);
    }
    let c = credit(provider)?;
    if let Some(v) = number(&c["value"]) {
        return Some(v);
    }
    text(&c["headlineValue"])
        .replace('−', "-")
        .trim_matches(['$', '¥', '€', '£', ' '])
        .replace(',', "")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

pub fn period_rank(label: &str) -> f64 {
    let s = label.trim_start_matches("周期：").trim();
    let n = s
        .trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.')
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
        .unwrap_or(1.);
    n * if s.contains('时') {
        3600.
    } else if s.contains(['日', '天']) {
        86400.
    } else if s.contains('周') {
        604800.
    } else if s.contains('月') {
        2592000.
    } else if s.contains('年') {
        31536000.
    } else {
        f64::MAX
    }
}

pub fn primary_metric(provider: &Value) -> Option<&Value> {
    let id = text(&provider["id"]);
    let credit = credit(provider);
    if id == "trae" && credit.is_some() {
        return credit;
    }
    let metrics = array(&provider["metrics"])
        .iter()
        .filter(|m| m["kind"] == "percent" && ratio(&m["remainingPercent"]).is_some());
    if matches!(id, "codex" | "opencode" | "claude") {
        if let Some(blocked) = metrics
            .clone()
            .filter(|m| number(&m["remainingPercent"]) == Some(0.))
            .min_by_key(|m| text(&m["label"]))
        {
            return Some(blocked);
        }
    }
    metrics
        .min_by(|a, b| period_rank(text(&a["label"])).total_cmp(&period_rank(text(&b["label"]))))
        .or(credit)
}

pub fn token_text(value: i64) -> String {
    if value >= 1_000_000_000 {
        format!("{:.1}B", value as f64 / 1e9)
    } else if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1e6)
    } else if value >= 1_000 {
        format!("{:.1}k", value as f64 / 1e3)
    } else {
        value.to_string()
    }
}

pub fn reset_text(metric: &Value, now_ms: i64) -> Value {
    if metric["kind"] != "percent"
        || !ratio(&metric["usedPercent"])
            .or_else(|| ratio(&metric["remainingPercent"]).map(|p| 100. - p))
            .is_some_and(|p| p > 0.)
    {
        return Value::Null;
    }
    let soon = json!({"short":"即将重置","full":"即将重置"});
    if let Some(ms) = number(&metric["resetAt"]) {
        let left = ms - now_ms as f64;
        if left <= 0. {
            return Value::Null;
        }
        if left < 60_000. {
            return soon;
        }
        let m = (left / 60_000.).floor() as i64;
        let (digits, units) = if m >= 1440 {
            ([m / 1440, m / 60 % 24], ["天", "小时"])
        } else if m >= 60 {
            ([m / 60, m % 60], ["小时", "分钟"])
        } else {
            ([m, 0], ["分钟", ""])
        };
        let parts = digits
            .iter()
            .zip(units)
            .filter(|(n, _)| **n > 0)
            .map(|(n, u)| format!("{n} {u}"))
            .collect::<Vec<_>>()
            .join(" ");
        let short = parts
            .replace(" 天", "d")
            .replace(" 小时", "h")
            .replace(" 分钟", "m");
        return json!({"short":short,"full":format!("{parts}后重置")});
    }
    let full = text(&metric["detail"])
        .trim()
        .trim_start_matches("已达上限 · ");
    if full == "即将重置" {
        return soon;
    }
    let Some(parts) = full.strip_suffix("后重置") else {
        return Value::Null;
    };
    let parts: Vec<_> = parts.split_whitespace().collect();
    if !matches!(parts.len(), 2 | 4)
        || (parts.len() == 4 && !matches!((parts[1], parts[3]), ("天", "小时") | ("小时", "分钟")))
    {
        return Value::Null;
    }
    let mut short = Vec::new();
    for p in parts.chunks_exact(2) {
        let Ok(n) = p[0].parse::<u32>() else {
            return Value::Null;
        };
        let unit = match p[1] {
            "天" if n < 100 => "d",
            "小时" if n < 24 => "h",
            "分钟" if n < 60 => "m",
            _ => return Value::Null,
        };
        short.push(format!("{n}{unit}"));
    }
    json!({"short":short.join(" "),"full":full})
}
