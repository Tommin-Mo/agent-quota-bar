use crate::{
    calendar::{self, stamp},
    model::*,
    store, RETENTION_DAYS,
};
use chrono::{Local, NaiveDate};
use serde_json::{json, Value};
use std::{collections::BTreeMap, io, path::Path};
pub(crate) type Amounts = BTreeMap<String, f64>;

pub(crate) fn amounts(v: &Value) -> Amounts {
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| number(v).map(|n| (k.clone(), n)))
        .collect()
}
pub(crate) fn totals(row: &Value) -> Amounts {
    let mut result = amounts(&row["dailyTotals"]);
    if result.is_empty() {
        if let (Some(unit), Some(n)) = (row["deltaUnit"].as_str(), number(&row["dailyDelta"])) {
            result.insert(unit.to_owned(), n);
        }
    }
    result
}
fn decode(bytes: &[u8]) -> io::Result<Value> {
    let mut v: Value = serde_json::from_slice(bytes).map_err(|_| store::invalid())?;
    if v.is_array() {
        v = json!({"schema":1,"entries":v});
    }
    if !v["schema"].is_null() && v["schema"] != 1 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let rows = v["entries"].as_array().ok_or_else(store::invalid)?;
    for r in rows {
        if calendar::day(text(&r["date"])).is_none() || text(&r["provider"]).is_empty() {
            return Err(store::invalid());
        }
        for k in [
            "dailyTotals",
            "overnightTotals",
            "windowEnds",
            "windowResets",
            "windowSamples",
            "windows",
            "openingBalances",
            "walletSamples",
        ] {
            if !r[k].is_null() && !r[k].is_object() {
                return Err(store::invalid());
            }
        }
    }
    v["schema"] = json!(1);
    Ok(v)
}
fn empty() -> Value {
    json!({"schema":1,"entries":[]})
}
pub fn load_history(dir: &Path) -> io::Result<Value> {
    store::read(&dir.join("history.json"))?
        .as_deref()
        .map(decode)
        .unwrap_or_else(|| Ok(empty()))
}

fn update_history(
    dir: &Path,
    now: NaiveDate,
    edit: impl FnOnce(&mut Vec<Value>),
) -> io::Result<()> {
    let path = dir.join("history.json");
    let _lock = store::lock(&path)?;
    let current = store::read(&path)?;
    let mut doc = match current.as_deref().map(decode).transpose() {
        Ok(Some(d)) => d,
        Ok(None) => empty(),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            store::backup(&path, current.as_ref().unwrap(), true)?;
            empty()
        }
        Err(e) => return Err(e),
    };
    let days = calendar::keys(now, RETENTION_DAYS);
    let rows = doc["entries"].as_array_mut().ok_or_else(store::invalid)?;
    rows.retain(|r| {
        days.binary_search_by(|s| s.as_str().cmp(text(&r["date"])))
            .is_ok()
    });
    edit(rows);
    rows.sort_by(|a, b| {
        text(&a["date"])
            .cmp(text(&b["date"]))
            .then_with(|| text(&a["provider"]).cmp(text(&b["provider"])))
    });
    let bytes = serde_json::to_vec(&doc)?;
    if let Some(previous) = current {
        if previous == bytes {
            return Ok(());
        }
        store::backup(&path, &previous, false)?;
    }
    store::atomic(&path, &bytes)
}

pub fn record(dir: &Path, snapshot: &Value, config: &Value) -> io::Result<()> {
    record_at(dir, snapshot, config, None, Local::now().date_naive())
}
pub fn record_only(
    dir: &Path,
    snapshot: &Value,
    config: &Value,
    only: &[String],
) -> io::Result<()> {
    record_at(dir, snapshot, config, Some(only), Local::now().date_naive())
}

pub(crate) fn record_at(
    dir: &Path,
    snapshot: &Value,
    config: &Value,
    only: Option<&[String]>,
    now: NaiveDate,
) -> io::Result<()> {
    let today = now.to_string();
    let yesterday = now.pred_opt().unwrap().to_string();
    let samples: Vec<_> = snapshot["providers"]
        .as_array()
        .ok_or_else(store::invalid)?
        .iter()
        .filter_map(|p| {
            let id = text(&p["id"]);
            if !matches!(text(&p["status"]), "ok" | "warn")
                || p["cached"] == true
                || !current(p, config)
                || only.is_some_and(|ids| !ids.iter().any(|x| x == id))
            {
                return None;
            }
            let raw = [
                &p["sampledAt"],
                &snapshot["sampledAt"],
                &snapshot["updatedAt"],
            ]
            .into_iter()
            .find_map(Value::as_str)?;
            let t = stamp(raw)?;
            (t.date_naive() == now).then_some((p, raw, t))
        })
        .collect();
    if samples.is_empty() {
        return Ok(());
    }
    // Serialize the two ledgers as one sampling operation between app and
    // helper. Acquire usage before history everywhere and skip the extra lock
    // entirely for snapshots containing only quota windows.
    let usage_lock = samples
        .iter()
        .any(|(p, _, _)| matches!(text(&p["id"]), "deepseek" | "trae" | "workbuddy"))
        .then(|| store::lock(&dir.join("usage.json")))
        .transpose()?;
    let mut accepted = Vec::new();
    update_history(dir, now, |rows| {
        for &(p, raw, t) in &samples {
            let id = text(&p["id"]);
            let prior = rows
                .iter()
                .find(|r| r["date"] == yesterday && r["provider"] == id)
                .unwrap_or(&Value::Null);
            let index = rows
                .iter()
                .position(|r| r["date"] == today && r["provider"] == id);
            let mut row = index
                .map(|i| rows[i].clone())
                .unwrap_or_else(|| json!({"date":today,"provider":id}));
            if stamp(text(&row["updatedAt"])).is_some_and(|s| s >= t) {
                continue;
            }
            if id == "codex" {
                // An unlabelled local meter can only supplement a day sampled
                // from the default CLI. Today's settings can't prove the source
                // of an old Swift row or a prior manual account.
                let local = row["updatedAt"].is_null() || row["localWeeklySource"] == true;
                row["localWeeklySource"] =
                    json!(local && default_cli(&config["providers"]["codex"]));
            }
            if !update_sample(&mut row, p, prior, t.timestamp_millis() as f64) {
                continue;
            }
            if usage_lock.is_some() {
                let overnight = number(&row["walletSamples"][identity(p)]["overnight"]);
                accepted.push((p, raw, t, overnight));
            }
            row["updatedAt"] = json!(raw);
            if let Some(i) = index {
                rows[i] = row
            } else {
                rows.push(row)
            }
        }
    })?;
    if usage_lock.is_some() {
        record_usage(dir, &accepted, &today)?;
    }
    Ok(())
}

fn default_cli(settings: &Value) -> bool {
    // Local usage is read from ~/.codex/sessions, independent of custom
    // login paths. A directly supplied token wins over any CLI setting.
    let field = |key: &str| match &settings[key] {
        Value::Null => Some(""),
        v => v.as_str().map(str::trim),
    };
    let active = text(&settings["activeAccount"]);
    let single = match settings.get("accounts") {
        None => active.is_empty(),
        Some(Value::Array(list)) => match list.as_slice() {
            [] => active.is_empty(),
            [one] => {
                !text(&one["id"]).trim().is_empty() && (active.is_empty() || one["id"] == active)
            }
            _ => false,
        },
        _ => false,
    };
    settings["useLocalLogin"] == true
        && settings.get("enabled").is_none_or(|v| v == true)
        && single
        && field("token") == Some("")
        && matches!(
            field("authPath"),
            Some("" | ".codex/auth.json" | "~/.codex/auth.json")
        )
        && matches!(field("codexHome"), Some("" | ".codex" | "~/.codex"))
}

// Old versions copied the entire previous day's wallet map, even for
// accounts not sampled that day. Only use an undated sample if the ledger
// itself proves a reading, never just because a sibling account was active.
fn dated_wallet<'a>(row: &'a Value, who: &str) -> Option<&'a Value> {
    let sample = &row["walletSamples"][who];
    let observed = if sample["date"].is_null() {
        row["identity"] == who || number(&row["openingBalances"][who]).is_some()
    } else {
        sample["date"] == row["date"]
    };
    (sample.is_object() && observed).then_some(sample)
}

// Keep inactive quota baselines only in the day on which they were observed.
// Older ledgers have a single active baseline. Do not add another copy of
// an account name to history when a second account becomes active.
fn switch_windows(row: &mut Value, prior: &Value, who: &str, existed: bool) {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use ring::digest::{digest, SHA256};
    let key = |id: &str| STANDARD.encode(digest(&SHA256, id.as_bytes()));
    const FIELDS: [&str; 3] = ["windows", "windowEnds", "referenceWindow"];
    if existed && row["windows"].as_object().is_some_and(|m| !m.is_empty()) {
        if let Some(old) = row["identity"].as_str().map(key) {
            let mut baseline = json!({});
            for field in FIELDS {
                if !row[field].is_null() {
                    baseline[field] = row[field].clone();
                }
            }
            row["windowSamples"][old] = baseline;
        }
    }
    let id = key(who);
    let saved = row["windowSamples"]
        .as_object_mut()
        .and_then(|m| m.remove(&id));
    let source = saved.as_ref().unwrap_or_else(|| {
        if prior["identity"] == who {
            prior
        } else {
            &prior["windowSamples"][id]
        }
    });
    for field in FIELDS {
        row[field] = source[field].clone();
    }
}

fn update_sample(row: &mut Value, p: &Value, prior: &Value, ms: f64) -> bool {
    let id = text(&p["id"]);
    let codex = id == "codex";
    let who = identity(p);
    let existed = !row["updatedAt"].is_null();
    if !existed && !prior.is_null() {
        for key in [
            "windows",
            "windowEnds",
            "referenceWindow",
            "balanceUnit",
            "identity",
        ] {
            if !prior[key].is_null() {
                row[key] = prior[key].clone()
            }
        }
        let reference = text(&row["referenceWindow"]).to_owned();
        if codex
            && amounts(&prior["windows"]).len() == 1
            && !reference.is_empty()
            && prior["windowEnds"][&reference].is_null()
            && ratio(&prior["usedPercent"]).is_some()
        {
            row["windows"][&reference] = prior["usedPercent"].clone();
        }
    }
    if !existed
        && row["openingBalances"].is_null()
        && row["dailyTotals"].is_null()
        && row["dailyDelta"].is_null()
    {
        row["openingBalances"] = json!({});
    }
    let same = row["identity"] == who;
    if !same {
        switch_windows(row, prior, &who, existed);
        for k in ["balance", "consumed", "remainingPercent", "usedPercent"] {
            row.as_object_mut().unwrap().remove(k);
        }
    }
    let mut prev = amounts(&row["windows"]);
    let ends = amounts(&row["windowEnds"]);
    let mut next_ends = ends.clone();
    let mut used = Amounts::new();
    let mut left: Option<f64> = None;
    let mut had_percent = false;
    for m in array(&p["metrics"])
        .iter()
        .filter(|m| m["kind"] == "percent")
    {
        had_percent = true;
        let label = text(&m["label"]);
        let Some(amount) =
            ratio(&m["usedPercent"]).or_else(|| ratio(&m["remainingPercent"]).map(|x| 100. - x))
        else {
            continue;
        };
        if label.is_empty() {
            continue;
        }
        if let Some(end) = number(&m["resetAt"]) {
            if end <= ms
                || (codex && label == "本周" && ends.get(label).is_some_and(|a| end < *a - 60_000.))
            {
                continue;
            }
            next_ends.insert(label.to_owned(), end);
        } else if !codex {
            next_ends.remove(label);
        }
        used.entry(label.to_owned())
            .and_modify(|a| *a = a.max(amount))
            .or_insert(amount);
        let remaining = ratio(&m["remainingPercent"]).unwrap_or(100. - amount);
        left = Some(left.map_or(remaining, |old| old.min(remaining)));
    }
    let balance = remaining_number(p);
    let consumed = number(&p["consumed"]).filter(|v| *v >= 0.);
    if had_percent && used.is_empty() && balance.is_none() && consumed.is_none() {
        return false;
    }

    let current = dated_wallet(row, &who).or_else(|| (same && existed).then_some(&*row));
    let yesterday = dated_wallet(prior, &who)
        .or_else(|| (prior["identity"] == who).then_some(prior))
        .filter(|w| {
            // Old ledgers have only the final provider timestamp (or date).
            // New rows carry a separate sampling time for each wallet.
            let sampled = number(&w["sampledAtMs"])
                .or_else(|| stamp(text(&prior["updatedAt"])).map(|t| t.timestamp_millis() as f64));
            sampled.is_none_or(|at| (0.0..=86_400_000.).contains(&(ms - at)))
        });
    let crossing = current.is_none() && yesterday.is_some();
    let wallet = current.or(yesterday).unwrap_or(&Value::Null);
    let mut overnight = current.and_then(|w| number(&w["overnight"]));
    let last_counter = number(&wallet["consumed"]);
    // The identity includes currency. Coming back to an earlier account
    // must use that wallet's sample, never the last selected currency.
    let last_balance = number(&wallet["balance"]);
    // Only the same wallet's last reading can tell us which credits lapsed.
    // A monotonic counter still measures spending across the expiry.
    let expired = id == "workbuddy"
        && wallet["packageExpiresAt"]
            .as_i64()
            .is_some_and(|end| end > 0 && end <= ms as i64);
    let mut deltas = Vec::new();
    if let (Some(value), Some(last)) = (consumed, last_counter) {
        if value >= last {
            deltas.push(("积分".to_owned(), value - last))
        }
    }
    let currency = credit(p)
        .map(|c| text(&c["currency"]))
        .filter(|u| !u.is_empty());
    let unit = currency.unwrap_or(if credit(p).is_none() {
        "单位未记录"
    } else if id == "doubao" {
        "额度"
    } else {
        "积分"
    });
    if let Some(b) = balance {
        // Identity includes the currency. The opening must cover the first
        // debit after midnight and survive switching away and back.
        if row["openingBalances"][&who].is_null() {
            row["openingBalances"][&who] = json!(last_balance.unwrap_or(b).max(b))
        }
        row["balanceUnit"] = json!(unit);
        // Campaign credits can expire or be granted. Never infer Doubao spending from a wallet.
        if expired && deltas.is_empty() {
            row["incompletePackageSpend"] = json!(true);
        }
        if !expired
            && (id != "doubao" || consumed.is_some())
            && ((last_counter.is_none() && consumed.is_none()) || currency.is_some())
        {
            if let Some(before) = last_balance {
                deltas.push((unit.to_owned(), (before - b).max(0.)))
            }
        }
    }
    // A balance or lifetime counter straddling midnight is a net change,
    // not a precise daily bill. Retain the established totals and identify
    // the estimated portion in both ledgers, once per wallet.
    if crossing {
        for (key, delta) in deltas.iter().filter(|(_, d)| *d > 0.) {
            let before = number(&row["overnightTotals"][key]).unwrap_or_default();
            row["overnightTotals"][key] = json!(before + delta);
            if (id == "deepseek" && key == unit)
                || (matches!(id, "workbuddy" | "trae") && key == "积分" && consumed.is_some())
            {
                overnight = Some(*delta);
            }
        }
    }
    if balance.is_some() || consumed.is_some() {
        // A counter-only reading still advances the wallet.
        let mut sample = json!({"date":row["date"],"sampledAtMs":ms as i64,
            "balance":balance,"consumed":consumed});
        if id == "workbuddy" {
            if let Some(end) = p["packageExpiresAt"].as_i64().filter(|n| *n > 0) {
                sample["packageExpiresAt"] = json!(end);
            }
        }
        if let Some(n) = overnight {
            sample["overnight"] = json!(n);
        }
        row["walletSamples"][&who] = sample;
    }
    if row["referenceWindow"].is_null() && !used.is_empty() {
        let primary = primary_metric(p).map(|m| text(&m["label"])).unwrap_or("");
        row["referenceWindow"] = json!(["本周", primary]
            .into_iter()
            .find(|x| used.contains_key(*x))
            .or_else(|| used.keys().next().map(String::as_str)));
    }
    let mut totals = totals(row);
    // Repair legacy Codex high-water marks without billing a plan change.
    if codex && prev.len() == 1 && prior["identity"] == who {
        let label = text(&row["referenceWindow"]);
        if amounts(&prior["windows"]).len() == 1
            && !ends.contains_key(label)
            && totals.values().all(|n| *n == 0.)
        {
            if let (Some(&n), Some(old), Some(&pinned)) = (
                used.get(label),
                ratio(&prior["usedPercent"]),
                prev.get(label),
            ) {
                if pinned > ratio(&row["usedPercent"]).unwrap_or(n) + 1. && n > old {
                    prev.insert(label.to_owned(), old);
                }
            }
        }
        if let (Some(old), Some(&end), Some(n), Some(&peak)) = (
            number(&prior["windowEnds"]["本周"]),
            ends.get("本周"),
            ratio(&row["usedPercent"]),
            prev.get("本周"),
        ) {
            if existed
                && same
                && end > old + 60_000.
                && peak > n
                && Some(peak) == number(&prior["windows"]["本周"])
                && totals.get("周期：本周") == Some(&0.)
            {
                prev.insert("本周".into(), n);
            }
        }
    }
    let mut baseline = prev.clone();
    baseline.retain(|label, _| codex || ends.contains_key(label));
    for (label, n) in used {
        let mut base = n;
        if let Some(&old) = prev.get(&label) {
            let end = ends.get(&label);
            let next = next_ends.get(&label).copied().unwrap_or(0.);
            let rolled = end.is_some_and(|e| *e <= ms && next > *e);
            if rolled {
                let count = row["windowResets"][&label]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_add(1);
                row["windowResets"][&label] = json!(count);
            }
            let shift = next - end.copied().unwrap_or(0.);
            let moved = codex && label == "本周" && end.is_some() && shift > 60_000. && !rolled;
            let delta = if moved {
                0.
            } else if rolled {
                n
            } else {
                (n - old).max(0.)
            };
            deltas.push((format!("周期：{label}"), delta));
            if !rolled && !moved && (codex || end.is_some() && shift.abs() <= 60_000.) {
                base = old.max(n)
            }
        }
        baseline.insert(label, base);
    }
    if !deltas.is_empty() {
        let positive = deltas.iter().find(|(_, d)| *d > 0.);
        for (u, d) in &deltas {
            let v = totals.entry(u.clone()).or_default();
            *v += d;
            if !v.is_finite() {
                return false;
            }
        }
        let u = &positive.unwrap_or(&deltas[0]).0;
        row["dailyTotals"] = json!(totals);
        row["deltaUnit"] = json!(u);
        row["dailyDelta"] = json!(totals[u]);
        if positive.is_some() {
            row["activeIntervals"] = json!(row["activeIntervals"]
                .as_u64()
                .unwrap_or(0)
                .saturating_add(1));
        }
    }
    // Zero in a different interval cannot establish zero for an incomplete
    // day. Keep any positive debits observed before or after the expiry.
    if row["incompletePackageSpend"] == true && number(&row["dailyTotals"]["积分"]) == Some(0.) {
        row["dailyTotals"].as_object_mut().unwrap().remove("积分");
        if row["deltaUnit"] == "积分" {
            row["dailyDelta"] = Value::Null;
            row["deltaUnit"] = Value::Null;
        }
    }
    row["windowEnds"] = json!(next_ends);
    row["windows"] = json!(baseline);
    row["identity"] = json!(who);
    if let Some(pct) = left {
        row["remainingPercent"] = json!(pct);
        row["usedPercent"] = json!(100. - pct);
    }
    row["balance"] = json!(balance);
    row["consumed"] = json!(consumed);
    for k in ["status", "account", "plan"] {
        row[k] = p[k].clone()
    }
    let cost = &p["cost"];
    if let Some(cur) = cost["currency"].as_str() {
        row["costCurrency"] = json!(cur)
    }
    if let Some(n) = number(&cost["today"]) {
        row["cost"] = json!(n.max(0.))
    }
    if cost["tokens"]["today"].is_object() {
        row["tokens"] = crate::cost::tokens(&cost["tokens"]["today"])
    }
    row.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    true
}

fn read_usage(dir: &Path, today: &str, repair: bool) -> io::Result<Value> {
    let file = dir.join("usage.json");
    if let Some(data) = store::read(&file)? {
        match serde_json::from_slice::<Value>(&data) {
            Ok(v)
                if v["day"].is_string()
                    && ["readingByIdentity", "spentByIdentity"]
                        .iter()
                        .all(|k| v[k].is_null() || v[k].is_object()) =>
            {
                if v["day"] == today {
                    return Ok(v);
                }
            }
            _ if repair => store::backup(&file, &data, true)?,
            _ => return Err(store::invalid()),
        }
    }
    Ok(json!({"day":today}))
}

type UsageSample<'a> = (&'a Value, &'a str, chrono::DateTime<Local>, Option<f64>);
fn record_usage(dir: &Path, samples: &[UsageSample<'_>], today: &str) -> io::Result<()> {
    let file = dir.join("usage.json");
    let mut state = read_usage(dir, today, true)?;
    let mut changed = false;
    for &(p, raw, t, overnight) in samples {
        let id = text(&p["id"]);
        let key = match id {
            "deepseek" => "lastBalance",
            "workbuddy" | "trae" => "baseline",
            _ => continue,
        };
        let Some(reading) = number(if id == "deepseek" {
            &p["balance"]
        } else {
            &p["consumed"]
        }) else {
            continue;
        };
        if stamp(text(&state[id]["updatedAt"])).is_some_and(|s| s >= t) {
            continue;
        }
        if let Some(old) = state[id]["identity"].as_str() {
            let k = format!("{id}:{old}");
            if state["readingByIdentity"][&k].is_null() && state[id][key].is_number() {
                state["readingByIdentity"][&k] = state[id][key].clone()
            }
            if state["spentByIdentity"][&k].is_null() && state[id]["spent"].is_number() {
                state["spentByIdentity"][&k] = state[id]["spent"].clone()
            }
        }
        let who = identity(p);
        let k = format!("{id}:{who}");
        let last = number(&state["readingByIdentity"][&k]).unwrap_or(reading);
        let diff = if id == "deepseek" {
            last - reading
        } else {
            reading - last
        };
        let prior_spent = number(&state["spentByIdentity"][&k]);
        let first = prior_spent.is_none() && state["readingByIdentity"][&k].is_null();
        if first {
            if let Some(n) = overnight.filter(|n| *n > 0.) {
                if !state["overnightByIdentity"].is_null()
                    && !state["overnightByIdentity"].is_object()
                {
                    return Err(store::invalid());
                }
                state["overnightByIdentity"][&k] = json!(n);
            }
        }
        let estimate = number(&state["overnightByIdentity"][&k]);
        let spent = prior_spent.unwrap_or_default()
            + if first {
                estimate.unwrap_or_default()
            } else {
                diff.max(0.)
            };
        if !spent.is_finite() {
            return Err(store::invalid());
        }
        state[id] = json!({(key):reading,"spent":spent,"identity":who,"updatedAt":raw});
        if let Some(n) = estimate {
            state[id]["overnight"] = json!(n);
        }
        state["readingByIdentity"][&k] = json!(reading);
        state["spentByIdentity"][&k] = json!(spent);
        changed = true;
    }
    if changed {
        store::atomic(&file, &serde_json::to_vec(&state)?)?
    }
    Ok(())
}

pub fn spending(dir: &Path, snapshot: &Value) -> io::Result<Value> {
    let state = read_usage(dir, &calendar::today(), false)?;
    let mut out = json!({});
    for p in array(&snapshot["providers"]) {
        let id = text(&p["id"]);
        if !matches!(id, "deepseek" | "trae" | "workbuddy") {
            continue;
        }
        let who = identity(p);
        if let Some(spent) =
            number(&state["spentByIdentity"][format!("{id}:{who}")]).or_else(|| {
                (state[id]["identity"] == who)
                    .then(|| number(&state[id]["spent"]))
                    .flatten()
            })
        {
            out[id] = json!(spent);
            if let Some(n) = number(&state["overnightByIdentity"][format!("{id}:{who}")])
                .filter(|v| *v > 0. && *v <= spent)
            {
                out["overnight"][id] = json!(n);
            }
        }
    }
    Ok(out)
}

pub fn record_costs(dir: &Path, costs: &Value) -> io::Result<()> {
    let today = Local::now().date_naive();
    let key = today.to_string();
    update_history(dir, today, |rows| {
        for (id, cost) in costs
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| v["readable"] == true)
        {
            let index = rows
                .iter()
                .position(|r| r["date"] == key && r["provider"] == *id)
                .unwrap_or_else(|| {
                    rows.push(json!({"date":key,"provider":id}));
                    rows.len() - 1
                });
            let row = &mut rows[index];
            if id == "opencode" {
                row["costCurrency"] = json!("USD")
            }
            row["cost"] = json!(number(&cost["cost"]).unwrap_or_default().max(0.));
            row["tokens"] = crate::cost::tokens(&cost["tokens"]);
        }
    })
}
