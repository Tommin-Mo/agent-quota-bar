use crate::{string, BUILTINS};
use chrono::{DateTime, Local, Utc};
use serde_json::{json, Value};

pub(crate) fn num(v: &Value) -> Option<f64> {
    let n = v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())?;
    (n.is_finite() && n.abs() <= 9_007_199_254_740_991.0).then_some(n)
}
pub(crate) fn pick<'a>(v: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter()
        .map(|k| &v[*k])
        .find(|x| !x.is_null())
        .unwrap_or(&Value::Null)
}
pub(crate) fn clean(s: &str, max: usize) -> String {
    s.split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}
pub(crate) fn iso(v: &Value) -> Option<i64> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|d| d.timestamp_millis())
}
pub(crate) fn timestamp(v: &Value) -> Option<i64> {
    if let Some(n) = num(v) {
        if n <= 0.0 {
            return None;
        }
        let ms = if n < 1e12 { n * 1000.0 } else { n };
        return DateTime::from_timestamp_millis(ms as i64).map(|d| d.timestamp_millis());
    }
    iso(v)
}
pub(crate) fn local_date(t: i64, pattern: &str) -> String {
    DateTime::from_timestamp_millis(t)
        .map(|d| d.with_timezone(&Local).format(pattern).to_string())
        .unwrap_or_default()
}
pub(crate) fn remaining_time(reset: i64) -> String {
    let minutes = (reset - Utc::now().timestamp_millis()) / 60_000;
    match minutes {
        ..=0 => "即将重置".to_owned(),
        1..=59 => format!("{minutes} 分钟后重置"),
        _ => {
            let (a, b, first, second) = if minutes >= 1440 {
                (minutes / 1440, (minutes / 60) % 24, "天", "小时")
            } else {
                (minutes / 60, minutes % 60, "小时", "分钟")
            };
            if b > 0 {
                format!("{a} {first} {b} {second}后重置")
            } else {
                format!("{a} {first}后重置")
            }
        }
    }
}
pub(crate) fn percent(
    label: &str,
    used: f64,
    reset: Option<i64>,
    seconds: Option<f64>,
    note: &str,
) -> Value {
    let used = used.clamp(0., 100.);
    let mut detail = note.to_owned();
    if let Some(reset) = reset.filter(|_| used > 0.) {
        if !detail.is_empty() {
            detail.push_str(" · ")
        }
        detail.push_str(&remaining_time(reset));
    }
    json!({"kind":"percent","label":label,"usedPercent":used,"remainingPercent":100.-used,
        "resetAt":reset,"windowSeconds":seconds,"detail":detail})
}
pub(crate) fn percent_text(remaining: f64) -> String {
    if remaining > 0. && remaining < 0.5 {
        "<1%".into()
    } else if (99.5..100.).contains(&remaining) {
        ">99%".into()
    } else {
        format!("{}%", remaining.round())
    }
}
pub(crate) fn round2(n: f64) -> f64 {
    (n * 100.).round() / 100.
}
pub(crate) fn money(n: f64, currency: &str) -> String {
    let prefix = match currency {
        "CNY" => "¥",
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        "" => "",
        _ => return format!("{currency} {:.2}", round2(n)),
    };
    format!("{prefix}{:.2}", round2(n))
}
pub(crate) fn credit(label: &str, value: f64, currency: &str, detail: &str) -> Value {
    let headline = if currency.is_empty() {
        round2(value).to_string()
    } else {
        money(value, currency)
    };
    json!({"kind":"credit","label":label,"currency":currency,"value":round2(value),"headlineValue":headline,"detail":detail})
}
pub(crate) fn text(label: &str, value: &str, detail: &str) -> Value {
    json!({"kind":"text","label":label,"value":value,"headlineValue":value,"detail":detail})
}
pub(crate) fn base(id: &str, status: &str, metrics: Vec<Value>, detail: &str) -> Value {
    let name = BUILTINS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|v| v.1)
        .unwrap_or(id);
    json!({"id":id,"name":name,"status":status,"detail":detail,"metrics":metrics})
}

pub fn presentation(row: &Value, config: &Value) -> Value {
    // Do not turn stale/error metadata or a server's free-form response into
    // public display text in SwiftBar and the browser extension.
    let metrics = if matches!(string(&row["status"]), "ok" | "warn") {
        crate::list(&row["metrics"])
    } else {
        &[]
    };
    let mut windows = metrics
        .iter()
        .filter(|m| m["kind"] == "percent" && m["remainingPercent"].is_number())
        .collect::<Vec<_>>();
    let remaining = |m: &Value| num(&m["remainingPercent"]).unwrap_or_default();
    windows.sort_by(|a, b| {
        remaining(a)
            .total_cmp(&remaining(b))
            .then_with(|| string(&a["label"]).cmp(string(&b["label"])))
    });
    let credit = metrics
        .iter()
        .find(|m| m["kind"] == "credit" && m["value"].is_number());
    let id = string(&row["id"]);
    let primary = match id {
        "trae" => credit,
        "codex" => windows.iter().find(|m| m["label"] == "本周").copied(),
        _ => None,
    }
    .or_else(|| windows.first().copied())
    .or(credit);
    let sty = &config["style"];
    let threshold = if id == "deepseek"
        && credit.is_some_and(|m| !string(&m["currency"]).eq_ignore_ascii_case("CNY"))
    {
        0.
    } else {
        num(&sty["thresholds"][id]).unwrap_or(match id {
            "trae" => 200.,
            "workbuddy" => 500.,
            "deepseek" => 5.,
            _ => 0.,
        })
    };
    let warning = (10. * num(&sty["warningPercent"]).unwrap_or(45.).clamp(2., 99.)).round() / 10.;
    let danger = (10.
        * num(&sty["dangerPercent"])
            .unwrap_or(20.)
            .clamp(1., warning - 1.))
    .round()
        / 10.;
    let risk_score = |m: &Value| {
        let pct = m["kind"] == "percent";
        let value = num(&m["value"]).unwrap_or_default();
        let score = if pct {
            remaining(m).max(0.) / warning
        } else if value <= 0. {
            0.
        } else if threshold > 0. {
            (value / threshold).min(f64::MAX)
        } else {
            f64::MAX
        };
        let tier = if score == 0. {
            0
        } else if (pct && remaining(m) <= danger) || (!pct && score <= 0.5) {
            1
        } else if score <= 1. {
            2
        } else {
            3
        };
        (tier, score)
    };
    let risk = [windows.first().copied(), credit]
        .into_iter()
        .flatten()
        .min_by(|a, b| {
            risk_score(a)
                .partial_cmp(&risk_score(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    let format = |m: &Value| {
        let label = string(&m["label"]);
        if m["kind"] == "percent" {
            format!("{label}剩 {}", percent_text(remaining(m)))
        } else {
            let n = num(&m["value"]).unwrap_or_default();
            let unit = string(&m["currency"]);
            let display = if unit.is_empty() {
                round2(n).to_string()
            } else if unit.len() == 3 && unit.bytes().all(|b| b.is_ascii_uppercase()) {
                money(n, unit)
            } else {
                return String::new();
            };
            format!("{label} {display}")
        }
    };
    let visible = row["status"] != "disabled" && !crate::hidden(config, id);
    let score = risk
        .filter(|_| matches!(string(&row["status"]), "ok" | "warn"))
        .map(|m| risk_score(m).1);
    json!({"visible":visible,"tier":risk.map(|m|risk_score(m).0),"primary":primary.map(format).unwrap_or_default(),
        "risk":risk.map(format).unwrap_or_default(),"score":score})
}
