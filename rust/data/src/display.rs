use crate::{
    calendar,
    history::{totals, Amounts},
    model::*,
    RETENTION_DAYS,
};
use chrono::{Days, Local};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn decimal(n: f64, precision: usize, fixed: bool) -> String {
    let raw = format!("{:.*}", precision, n.abs());
    let (whole, fraction) = raw.split_once('.').unwrap_or((&raw, ""));
    let mut s = String::new();
    if n < 0. {
        s.push('−')
    }
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            s.push(',')
        }
        s.push(c)
    }
    let fraction = if fixed {
        fraction
    } else {
        fraction.trim_end_matches('0')
    };
    if !fraction.is_empty() {
        s.push('.');
        s.push_str(fraction)
    }
    s
}

pub fn format_money(value: f64, currency: &str) -> String {
    let unit = match currency {
        "USD" | "$" | "" => "$".into(),
        "RMB" | "CNY" | "¥" => "¥".into(),
        "EUR" | "€" => "€".into(),
        "GBP" | "£" => "£".into(),
        _ => format!("{currency} "),
    };
    if value > 0. && value < 0.01 {
        return format!("<{unit}0.01");
    }
    format!("{unit}{}", decimal(value, 2, true))
}

fn amount(n: f64, unit: &str, floor: bool) -> (String, String, String) {
    if let Some(period) = unit.strip_prefix("周期：") {
        let pct = if floor && n < 0.01 {
            ">0".into()
        } else if floor {
            format!("≥{}", decimal((n * 100.).floor() / 100., 2, false))
        } else if n > 0. && n < 0.01 {
            "<0.01".into()
        } else {
            decimal(n, 2, false)
        };
        let label = match period {
            "本周" => "周额度",
            "本月" => "月额度",
            "本日" => "日额度",
            s => s,
        };
        return (format!("{pct}%"), label.into(), format!("{period} {pct}%"));
    }
    if matches!(unit, "CNY" | "USD" | "EUR" | "GBP" | "RMB" | "JPY") {
        let mut money = format_money(n, unit);
        // The history ledger follows Foundation's zh_CN currency notation.
        if unit == "USD" {
            money = money.replacen('$', "US$", 1);
        }
        return (money.clone(), String::new(), money);
    }
    let val = if n > 0. && n < 0.01 {
        "<0.01".into()
    } else {
        decimal(n, 2, false)
    };
    (val.clone(), unit.into(), format!("{val} {unit}"))
}

fn period(totals: &Amounts) -> Option<&str> {
    totals
        .iter()
        .filter(|(u, _)| {
            u.strip_prefix("周期：")
                .is_some_and(|n| !n.trim().is_empty())
        })
        .min_by(|(a, n), (b, m)| {
            (**n <= 0.)
                .cmp(&(**m <= 0.))
                .then_with(|| period_rank(a).total_cmp(&period_rank(b)))
        })
        .map(|(k, _)| k.as_str())
}

fn consumption(row: &Value, totals: &Amounts) -> Option<f64> {
    if let Some(unit) = row["balanceUnit"].as_str() {
        let n = totals.get(unit)?;
        let openings = row["openingBalances"].as_object()?;
        // Multiple currencies have no common denominator. Keep the exact
        // amounts visible but do not colour the day by the last wallet.
        if totals
            .keys()
            .any(|key| key != unit && !key.starts_with("周期："))
            || openings.keys().any(|key| {
                key.rsplit_once('|')
                    .is_some_and(|(_, currency)| !currency.is_empty() && currency != unit)
            })
        {
            return None;
        }
        let total = openings
            .values()
            .try_fold(0., |sum, v| number(v).filter(|v| *v > 0.).map(|v| v + sum))?;
        if total <= 0. || !total.is_finite() {
            return None;
        }
        let pct = n / total * 100.;
        return pct.is_finite().then_some(pct);
    }
    if !row["balance"].is_null() {
        return None;
    }
    totals.get(period(totals)?).copied()
}

pub fn weekly_lower_bound(row: &Value, first: &Value) -> Option<f64> {
    let existing = totals(row);
    let reset = number(&first["reset"])?;
    let time = number(&first["time"])?;
    let stamp = calendar::stamp(text(&row["updatedAt"]))?.timestamp_millis() as f64 / 1000.;
    let observation = chrono::DateTime::from_timestamp_millis((time * 1000.).round() as i64)?
        .with_timezone(&Local);
    let delta = ratio(&row["usedPercent"])? - ratio(&first["used"])?;
    if row["provider"] != "codex"
        || row["localWeeklySource"] != true
        // Local rate events do not identify an account. A different account
        // with the same reset date must not inflate the measured daily spend.
        || row["windowSamples"].as_object().is_some_and(|m|!m.is_empty())
        || row["windows"].as_object()?.len() != 1
        || number(&row["windows"]["本周"]).is_none()
        || existing.keys().any(|k| k != "周期：本周")
        || (number(&row["windowEnds"]["本周"])? / 1000. - reset).abs() > 5.
        || time >= stamp
        || stamp >= reset
        || time < stamp - 90_000.
        || row["date"] != observation.date_naive().to_string()
        || delta <= existing.get("周期：本周").copied().unwrap_or(0.)
    {
        return None;
    }
    Some(delta)
}

fn comparison(row: &Value, old: &Value) -> Value {
    let id = text(&row["identity"]);
    if id.is_empty()
        || old["identity"] != id
        || old["plan"] != row["plan"]
        || old["balanceUnit"] != row["balanceUnit"]
        || row["lowerBound"] == true
        || old["lowerBound"] == true
        || row["overnightTotals"].is_object()
        || old["overnightTotals"].is_object()
    {
        return Value::Null;
    }
    for r in [row, old] {
        if r["windowSamples"]
            .as_object()
            .is_some_and(|m| !m.is_empty())
            || ["walletSamples", "openingBalances"].iter().any(|k| {
                r[k].as_object()
                    .is_some_and(|m| m.keys().any(|who| who != id))
            })
        {
            return Value::Null;
        }
    }
    let (a, b) = (totals(row), totals(old));
    if a.len() != 1 || b.len() != 1 {
        return Value::Null;
    }
    let Some(unit) = row["balanceUnit"].as_str().or_else(|| period(&a)) else {
        return Value::Null;
    };
    let (Some(&n), Some(&m)) = (a.get(unit), b.get(unit)) else {
        return Value::Null;
    };
    if n <= 0. || m < 0. || amount(n, unit, false) == amount(m, unit, false) {
        return Value::Null;
    }
    let caption = if m == 0. {
        if old["observedZero"] != true {
            return Value::Null;
        }
        "前一天未见消耗"
    } else if n > m {
        "高于前一天"
    } else {
        "低于前一天"
    };
    json!({"caption":caption,"icon":if n>m{"arrow.up.right"}else{"arrow.down.right"}})
}

fn decorate(row: &mut Value, first: &Value, previous: &Value) {
    let floor = weekly_lower_bound(row, first);
    let mut all = totals(row);
    if let Some(n) = floor {
        all.insert("周期：本周".into(), n);
    }
    row["dailyTotals"] = json!(all);
    row["lowerBound"] = json!(floor.is_some());
    let cost = number(&row["cost"]).unwrap_or(0.);
    let spent = all.values().any(|v| *v > 0.)
        || number(&row["dailyDelta"]).is_some_and(|n| n > 0.)
        || cost > 0.;
    let observed_zero = !all.is_empty()
        && all.values().all(|v| *v == 0.)
        && !spent
        && row["activeIntervals"].as_u64().unwrap_or_default() == 0
        && !crate::cost::tokens(&row["tokens"])
            .as_object()
            .unwrap()
            .values()
            .any(|n| n.as_i64().is_some_and(|v| v > 0));
    row["hasQuotaSpend"] = json!(spent);
    row["observedZero"] = json!(observed_zero);
    if let Some(obj) = row.as_object_mut() {
        obj.remove("accountScope");
    }
    // Inactive window baselines are retained only for accounts sampled
    // today. Different accounts do not share a quota denominator.
    let multiple = row["windowSamples"]
        .as_object()
        .is_some_and(|m| !m.is_empty());
    let selected = period(&all);
    let window = selected
        .and_then(|k| k.strip_prefix("周期："))
        .unwrap_or_default();
    if multiple {
        row["accountScope"] = if window.is_empty() {
            json!("多账户")
        } else {
            json!(format!("多账户 · {window}"))
        };
        row["consumptionPercent"] = Value::Null;
    } else {
        if row["openingBalances"]
            .as_object()
            .is_some_and(|m| m.len() > 1)
        {
            row["accountScope"] = json!("多钱包");
        }
        row["consumptionPercent"] = json!(consumption(row, &all));
    }
    let mut items = vec![];
    let mut estimates = vec![];
    for (unit, &n) in &all {
        if n > 0.
            && (matches!(unit.as_str(), "积分" | "额度")
                || unit.len() == 3 && unit.bytes().all(|b| b.is_ascii_uppercase()))
        {
            let mut item = amount(n, unit, false);
            if let Some(delta) =
                number(&row["overnightTotals"][unit]).filter(|v| *v > 0. && *v <= n)
            {
                item.0.insert(0, '≈');
                item.2.insert(0, '≈');
                estimates.push(format!("含跨日估算 {}", amount(delta, unit, false).2));
            }
            items.push(item)
        }
    }
    if let Some(key) = selected {
        if all[key] > 0. {
            let mut item = amount(all[key], key, floor.is_some());
            if multiple {
                // The scope already names the window. Its daily sum can exceed 100%.
                item.1.clear();
                item.2 = format!("{window}累计 {}", item.0);
            }
            items.push(item);
        } else if observed_zero {
            items.push(("0%".into(), String::new(), "0%".into()));
        }
    } else if items.is_empty() && observed_zero {
        if let Some(u) = row["balanceUnit"]
            .as_str()
            .filter(|u| all.contains_key(*u))
            .or_else(|| all.keys().next().map(String::as_str))
        {
            items.push(amount(0., u, false))
        }
    }
    if let Some(currency) = row["costCurrency"].as_str().filter(|_| cost > 0.) {
        let (n, _, line) = amount(cost, currency, false);
        items.push((n, String::from("花费"), format!("花费 {line}")));
    }
    let (num, unit, display) = if observed_zero {
        ("", "", "未见消耗".to_string())
    } else if let Some((n, u, _)) = items.first() {
        (
            n.as_str(),
            u.as_str(),
            if u.is_empty() {
                n.clone()
            } else if u == "花费" {
                format!("花费 {n}")
            } else {
                format!("{n} {u}")
            },
        )
    } else {
        (
            "",
            "",
            if row["balance"].is_number() {
                "仅余额".into()
            } else {
                "未记录".into()
            },
        )
    };
    row["consumedNumber"] = json!(num);
    row["consumedUnit"] = json!(unit);
    row["displayConsumed"] = json!(display);
    row["consumptionLines"] = json!(items
        .iter()
        .map(|v| &v.2)
        .chain(estimates.iter())
        .collect::<Vec<_>>());
    let (n, u, display) =
        if let (Some(n), Some(u)) = (number(&row["balance"]), row["balanceUnit"].as_str()) {
            amount(n, u, false)
        } else if let Some(n) = ratio(&row["remainingPercent"]) {
            let n = if n > 0. && n < 0.1 {
                "<0.1%".to_owned()
            } else {
                format!("{}%", decimal((n * 10.).floor() / 10., 1, false))
            };
            let label = if row["windows"].as_object().is_some_and(|m| m.len() > 1) {
                "最低"
            } else {
                ""
            };
            (
                n.clone(),
                label.to_owned(),
                format!("{label} {n}").trim().to_owned(),
            )
        } else {
            (String::new(), String::new(), String::from("—"))
        };
    row["remainingNumber"] = json!(n);
    row["remainingUnit"] = json!(u);
    row["displayRemaining"] = json!(display);
    row["comparison"] = comparison(row, previous);
}

// Rank comparable readings once per history load. A token count and a quota
// percentage can describe the same work, so take the higher band, never a sum.
fn calendar_intensity(days: &mut serde_json::Map<String, Value>) {
    fn signals(day: &Value) -> [f64; 2] {
        [
            day["average"].as_f64().unwrap_or_default(),
            day["local"]["tokens"].as_i64().unwrap_or_default() as f64,
        ]
    }
    let mut values = [Vec::new(), Vec::new()];
    for day in days.values() {
        for (series, v) in values.iter_mut().zip(signals(day)) {
            if v > 0. {
                series.push(v);
            }
        }
    }
    for series in &mut values {
        series.sort_unstable_by(f64::total_cmp);
        series.dedup();
    }
    for day in days.values_mut() {
        // Verified spend with no denominator is activity, not maximum usage.
        let mut band = usize::from(day["active"] == true);
        for (series, v) in values.iter().zip(signals(day)) {
            if let Ok(i) = series.binary_search_by(|n| n.total_cmp(&v)) {
                let span = (series.len() - 1).max(4);
                band = band.max(1 + (4 * i + span / 2) / span);
            }
        }
        day["intensity"] = json!(band);
    }
}

/// Returns a full rolling index, while month() determines the visible date grid.
/// Level 0 unknown, 1 observed zero, 2/3/4 light to dark, 5 positive without a denominator.
/// A balance without a baseline and local Token counts are independent of quota spend.
pub fn history_days(history: &Value, local: &Value, config: &Value) -> Value {
    into_history_days(history.clone(), local, config)
}

/// The worker already owns the decoded archive. Consume its rows, decorating
/// each once, while keeping yesterday's published entries available by reference.
pub fn into_history_days(mut history: Value, local: &Value, config: &Value) -> Value {
    let rows = history
        .get_mut("entries")
        .map(Value::take)
        .unwrap_or(history);
    let mut buckets: BTreeMap<_, Vec<Value>> =
        calendar::keys(Local::now().date_naive(), RETENTION_DAYS)
            .into_iter()
            .map(|day| (day, Vec::new()))
            .collect();
    if let Value::Array(rows) = rows {
        for row in rows {
            if row["provider"].is_string() {
                if let Some(bucket) = buckets.get_mut(text(&row["date"])) {
                    bucket.push(row);
                }
            }
        }
    }
    let order: Vec<_> = array(&config["providerOrder"])
        .iter()
        .filter_map(Value::as_str)
        .chain([
            "opencode",
            "codex",
            "workbuddy",
            "trae",
            "doubao",
            "deepseek",
            "claude",
        ])
        .collect();
    let mut output = json!({});
    let mut yesterday: Option<String> = None;
    for (key, mut entries) in buckets {
        entries.sort_by_key(|r| {
            order
                .iter()
                .position(|s| r["provider"] == *s)
                .unwrap_or(usize::MAX)
        });
        let mut observed = BTreeSet::new();
        entries.retain(|r| observed.insert(text(&r["provider"]).to_owned()));
        let previous: BTreeMap<_, _> = yesterday
            .as_ref()
            .into_iter()
            .flat_map(|d| array(&output[d]["entries"]))
            .map(|row| (text(&row["provider"]), row))
            .collect();
        let first = if enabled(config, "codex") {
            &local[&key]["firstWeekly"]
        } else {
            &Value::Null
        };
        for row in &mut entries {
            let old = previous
                .get(text(&row["provider"]))
                .copied()
                .unwrap_or(&Value::Null);
            decorate(row, first, old);
        }
        let active = entries.iter().any(|r| r["hasQuotaSpend"] == true);
        let ratios: Vec<_> = entries
            .iter()
            .filter_map(|r| number(&r["consumptionPercent"]))
            .collect();
        let average = if ratios.is_empty() {
            None
        } else {
            Some((ratios.iter().sum::<f64>() / ratios.len() as f64 * 1e9).round() / 1e9)
        };
        let level = match average {
            Some(n) if n >= 30. => 4,
            Some(n) if n >= 10. => 3,
            Some(n) if n > 0. => 2,
            _ if active => 5,
            Some(0.) => 1,
            _ if entries.iter().any(|r| r["observedZero"] == true) => 1,
            _ => 0,
        };
        let remaining_only = level == 0
            && entries
                .iter()
                .any(|r| !text(&r["remainingNumber"]).is_empty());
        let mut day = json!({
            "active": active, "level": level, "average": average,
            "remainingOnly": remaining_only, "local": local[&key]
        });
        day["entries"] = Value::Array(entries);
        output[&key] = day;
        yesterday = Some(key);
    }
    calendar_intensity(output.as_object_mut().unwrap());
    output
}

pub fn history_stats(days: &Value, selected: &str) -> Value {
    let now = Local::now().date_naive();
    let month = calendar::day(selected)
        .unwrap_or(now)
        .format("%Y-%m")
        .to_string();
    let active = days
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, v)| key.starts_with(&month) && v["active"] == true)
        .count();
    let streak = (0..RETENTION_DAYS)
        .take_while(|i| days[(now - Days::new(*i as u64)).to_string()]["active"] == true)
        .count();
    json!({"activeDays":active,"streak":streak})
}

pub fn history_values(history: &Value, id: &str, days: usize, remaining: bool) -> Vec<Option<f64>> {
    let metric = if remaining {
        "remainingPercent"
    } else {
        "usedPercent"
    };
    calendar::keys(Local::now().date_naive(), days)
        .into_iter()
        .map(|day| {
            array(&history["entries"])
                .iter()
                .find(|r| r["provider"] == id && r["date"] == day)
                .and_then(|r| number(&r[metric]))
        })
        .collect()
}
pub fn history_cost(history: &Value, id: &str, days: usize) -> Value {
    let keys = calendar::keys(Local::now().date_naive(), days);
    let rows: Vec<_> = array(&history["entries"])
        .iter()
        .filter(|r| r["provider"] == id && keys.iter().any(|s| r["date"] == *s))
        .cloned()
        .collect();
    let costs: Vec<_> = rows
        .iter()
        .filter(|r| r["cost"].is_number())
        .cloned()
        .collect();
    let mut summary = crate::cost::summarize(&costs, days, !rows.is_empty());
    if let Some(row) = rows.iter().max_by_key(|r| text(&r["date"])) {
        summary["updatedAt"] = row["updatedAt"].clone()
    }
    summary
}
