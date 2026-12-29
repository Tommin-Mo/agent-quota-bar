use super::*;

pub fn thresholds(cfg: &Value) -> (f64, f64) {
    let round = |x: f64| (x * 10.0).round() / 10.0;
    let w = round(
        number(&cfg["style"]["warningPercent"])
            .unwrap_or(45.0)
            .clamp(2.0, 99.0),
    );
    (
        w,
        round(
            number(&cfg["style"]["dangerPercent"])
                .unwrap_or(20.0)
                .clamp(1.0, w - 1.0),
        ),
    )
}
pub(crate) fn credit(row: &Value) -> Option<&Value> {
    list(&row["metrics"]).iter().find(|m| m["kind"] == "credit")
}
pub fn credit_threshold(cfg: &Value, row: &Value) -> Option<f64> {
    let id = text(row, "id");
    let fallback = match id {
        "trae" => 200.0,
        "workbuddy" => 500.0,
        "deepseek" if text(credit(row)?, "currency").eq_ignore_ascii_case("CNY") => 5.0,
        _ => return None,
    };
    let value = number(&cfg["style"]["thresholds"][id]).unwrap_or(fallback);
    (value > 0.0).then_some(value)
}
pub fn remaining_number(row: &Value) -> Option<f64> {
    number(&row["balance"])
        .or_else(|| number(&credit(row)?["value"]))
        .or_else(|| {
            let s = text(credit(row)?, "headlineValue")
                .replace('−', "-")
                .replace(',', "");
            s.trim_matches(['$', '¥', '€', '£', ' '])
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
        })
}
pub(crate) fn severity(cfg: &Value, v: f64) -> &'static str {
    let (w, d) = thresholds(cfg);
    if v <= d {
        "critical"
    } else if v <= w {
        "tight"
    } else {
        "healthy"
    }
}
pub fn quota_percent_text(cfg: &Value, v: f64) -> String {
    if !v.is_finite() {
        return "–".into();
    }
    if v > 0.0 && v < 0.5 {
        "<1".into()
    } else if (99.5..100.0).contains(&v) {
        ">99".into()
    } else if severity(cfg, v) != severity(cfg, v.round()) {
        format!("{v:.1}")
    } else {
        v.round().to_string()
    }
}
pub(crate) fn period_seconds(m: &Value) -> Option<f64> {
    if let Some(n) = number(&m["windowSeconds"]).filter(|v| *v > 0.0) {
        return Some(n);
    }
    let s = text(m, "label").trim_start_matches("周期：").trim();
    let n = s
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|v| *v > 0.0)
        .unwrap_or(1.0);
    let unit = if s.contains('时') {
        3600.0
    } else if s.contains(['日', '天']) {
        86400.0
    } else if s.contains('周') {
        604800.0
    } else if s.contains('月') {
        2592000.0
    } else if s.contains('年') {
        31536000.0
    } else {
        return None;
    };
    Some(unit * n)
}
pub fn quota_pace(m: &Value, sampled_at: &str, now: i64) -> Value {
    if m["kind"] != "percent" {
        return Value::Null;
    }
    let Some(window) = period_seconds(m) else {
        return Value::Null;
    };
    let Some(reset) = number(&m["resetAt"]) else {
        return Value::Null;
    };
    let queried = unix(&json!(sampled_at)).unwrap_or(now).min(now);
    let remaining = reset / 1000.0 - queried as f64;
    if remaining <= 0.0 || remaining >= window || !window.is_finite() {
        return Value::Null;
    }
    let Some(used) =
        number(&m["usedPercent"]).or_else(|| number(&m["remainingPercent"]).map(|x| 100.0 - x))
    else {
        return Value::Null;
    };
    let elapsed = (window - remaining) / window * 100.0;
    let delta = used - elapsed;
    let (status, title) = if delta.abs() <= 2.0 {
        ("onPace", "正常")
    } else if delta >= 20.0 {
        ("fast", "极快")
    } else if delta > 0.0 {
        ("ahead", "偏快")
    } else {
        ("behind", "宽裕")
    };
    json!({"status":status,"title":title,"usedPercent":used,"elapsedPercent":elapsed})
}
pub(crate) fn grouped(s: &str) -> String {
    let plain = s.replace(',', "");
    let (whole, frac) = plain
        .split_once('.')
        .map(|(a, b)| (a, Some(b)))
        .unwrap_or((&plain, None));
    let digits = whole.trim_start_matches('-');
    if digits.is_empty()
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || frac.is_some_and(|f| !f.bytes().all(|b| b.is_ascii_digit()))
    {
        return s.into();
    }
    let mut out = if whole.starts_with('-') {
        String::from("-")
    } else {
        String::new()
    };
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c)
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f)
    }
    out
}
pub fn value_text(cfg: &Value, m: &Value) -> String {
    if let Some(p) = number(&m["remainingPercent"]) {
        return format!("{}%", quota_percent_text(cfg, p));
    }
    let raw = match m["headlineValue"].as_str() {
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => m["value"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| number(&m["value"]).map(|n| n.to_string()))
            .unwrap_or_default(),
    };
    if raw.is_empty() {
        return raw;
    }
    let unit = text(m, "currency").to_uppercase();
    if unit.is_empty() {
        return grouped(&raw);
    }
    if raw.parse::<f64>().is_err() {
        return raw;
    }
    let prefix = match unit.as_str() {
        "CNY" => "¥",
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        _ => return format!("{unit} {raw}"),
    };
    format!("{prefix}{raw}")
}
pub(crate) fn lowest(row: &Value) -> Option<&Value> {
    list(&row["metrics"])
        .iter()
        .filter(|m| m["kind"] == "percent" && number(&m["remainingPercent"]).is_some())
        .min_by(|a, b| {
            number(&a["remainingPercent"])
                .partial_cmp(&number(&b["remainingPercent"]))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(text(a, "label").cmp(text(b, "label")))
        })
}
fn primary(row: &Value) -> Option<&Value> {
    let id = text(row, "id");
    if id == "trae" && credit(row).is_some() {
        return credit(row);
    }
    if matches!(id, "codex" | "opencode" | "claude") {
        if let Some(m) =
            lowest(row).filter(|m| number(&m["remainingPercent"]).is_some_and(|p| p <= 0.0))
        {
            return Some(m);
        }
    }
    list(&row["metrics"])
        .iter()
        .filter(|m| m["kind"] == "percent" && number(&m["remainingPercent"]).is_some())
        .min_by(|a, b| {
            period_seconds(a)
                .unwrap_or(f64::MAX)
                .total_cmp(&period_seconds(b).unwrap_or(f64::MAX))
        })
        .or_else(|| credit(row))
}
pub(crate) fn risk<'a>(cfg: &Value, row: &'a Value) -> Option<(u8, f64, &'a Value)> {
    let (warn, danger) = thresholds(cfg);
    let pct = lowest(row).and_then(|m| {
        let left = number(&m["remainingPercent"])?;
        let tier = if left <= 0.0 {
            0
        } else if left <= danger {
            1
        } else if left <= warn {
            2
        } else {
            3
        };
        Some((tier, left.max(0.0) / warn, m))
    });
    let balance = credit(row).and_then(|m| {
        let value = remaining_number(row)?;
        let score = if value <= 0.0 {
            0.0
        } else {
            credit_threshold(cfg, row).map_or(f64::MAX, |limit| (value / limit).min(f64::MAX))
        };
        let tier = if score == 0.0 {
            0
        } else if score <= 0.5 {
            1
        } else if score <= 1.0 {
            2
        } else {
            3
        };
        Some((tier, score, m))
    });
    pct.into_iter()
        .chain(balance)
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
}
pub fn provider_presentation(cfg: &Value, row: &Value) -> Value {
    let primary = primary(row);
    let connection = match text(row, "status") {
        "ok" | "warn" => "已连接",
        "unconfigured" => "需要配置",
        "error" => "连接失败",
        _ => "已停用",
    };
    let risk = risk(cfg, row);
    let tier = risk.map_or(4, |r| r.0);
    let health = match tier {
        0 | 1 => "critical",
        2 => "tight",
        3 => "healthy",
        _ => "neutral",
    };
    let fallback = if used(row) {
        "额度未知"
    } else {
        connection
    };
    let desc = risk
        .map(|(_, _, m)| {
            let label = text(m, "label");
            let v = value_text(cfg, m);
            if m["kind"] == "percent" {
                format!("{label}剩 {v}")
            } else {
                format!("{label} {v}")
            }
        })
        .unwrap_or_else(|| fallback.into());
    let unit = primary
        .filter(|m| m["kind"] == "credit" && text(m, "currency").is_empty())
        .map(|_| {
            if row["id"] == "doubao" {
                "额度"
            } else {
                "积分"
            }
        });
    json!({"primaryMetric":primary,"riskMetric":risk.map(|r|r.2),"riskTier":tier,"riskScore":risk.map(|r|r.1),
       "health":health,"connection":connection,"riskDescription":desc,"unitSuffix":unit,
       "displayPrimaryValue":primary.map(|m|value_text(cfg,m)).unwrap_or_else(||if used(row){fallback.into()}else{String::new()})})
}
