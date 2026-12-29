use super::*;
use std::{collections::HashSet, path::Path};

fn compatible(cfg: &Value, row: &Value) -> bool {
    let id = text(row, "id");
    if !valid_id(id) {
        return false;
    }
    let p = &cfg["providers"][id];
    if !p.is_null() && !p.is_object() {
        return false;
    }
    // Keep empty error rows so the app can explain how to reconnect.
    if (used(row) || !list(&row["metrics"]).is_empty()) && !account_mirror_matches(id, p) {
        return false;
    }
    let identity = aqb_data::local_account_id(p);
    ["activeAccount", "quotaRevision", "selectionRevision"]
        .iter()
        .all(|k| p[*k].is_null() || p[*k].is_string())
        && ["localAccountID", "selectionRevision"]
            .iter()
            .all(|k| row[*k].is_null() || row[*k].is_string())
        && text(row, "localAccountID") == identity
        && text(row, "selectionRevision") == text(p, "selectionRevision")
}
pub(crate) fn visible(cfg: &Value, row: &Value) -> bool {
    let id = text(row, "id");
    row["status"] != "disabled"
        && cfg["providers"][id]["enabled"] != false
        && !list(&cfg["hiddenProviders"]).iter().any(|v| v == id)
}
pub fn current_accounts(cfg: &Value, snap: &Value) -> Value {
    if !snap.is_object()
        || !snap["providers"].is_array()
        || snap.get("schema").is_some_and(|v| !v.is_null() && v != 1)
    {
        return Value::Null;
    }
    let mut filtered = snap.clone();
    if let Some(arr) = filtered["providers"].as_array_mut() {
        let count = arr.len();
        arr.retain(|row| compatible(cfg, row));
        if arr.len() != count {
            // An aggregate failure cannot be attributed to the remaining
            // accounts. Individual compatible rows keep their diagnosis.
            if let Some(fields) = filtered.as_object_mut() {
                fields.remove("errorMessage");
                fields.remove("isOffline");
            }
        }
    }
    filtered
}
pub fn display_order(cfg: &Value, snap: &Value) -> Vec<String> {
    let mut extra: Vec<_> = list(&snap["providers"])
        .iter()
        .map(|r| text(r, "id"))
        .filter(|id| valid_id(id) && !PROVIDERS.contains(id))
        .collect();
    extra.sort_unstable();
    let mut known: HashSet<&str> = PROVIDERS.into_iter().chain(extra.iter().copied()).collect();
    let defaults = default_config();
    list(&cfg["providerOrder"])
        .iter()
        .chain(list(&defaults["providerOrder"]))
        .map(string)
        .chain(PROVIDERS)
        .chain(extra)
        .filter(|id| known.remove(id))
        .map(str::to_owned)
        .collect()
}
fn sampled<'a>(snap: &'a Value, row: &'a Value) -> &'a Value {
    [&row["sampledAt"], &snap["sampledAt"], &snap["updatedAt"]]
        .into_iter()
        .find(|v| !v.is_null())
        .unwrap_or(&Value::Null)
}
/// A feed can age out without a new sample. Change only its derived cache flag,
/// never the observation timestamp or a flag set by a source read failure.
pub fn refresh_feed_age(snap: &mut Value, now: i64) {
    let fallback = unix(sampled(snap, &Value::Null));
    if let Some(rows) = snap.get_mut("providers").and_then(Value::as_array_mut) {
        for row in rows {
            let id = text(row, "id");
            if !used(row) || cached(row) || !valid_id(id) || PROVIDERS.contains(&id) {
                continue;
            }
            if unix(&row["sampledAt"])
                .or(fallback)
                .is_some_and(|t| now.saturating_sub(t) > 900)
            {
                row["cached"] = json!(true);
            }
        }
    }
}
fn stamped(snap: &Value, row: &Value) -> Value {
    let mut old = row.clone();
    old["sampledAt"] = sampled(snap, row).clone();
    old
}
fn cached_row(snap: &Value, row: &Value) -> Value {
    let mut old = stamped(snap, row);
    old["cached"] = json!(true);
    old
}
// Never copy a free-form transport error, endpoint or account into the
// otherwise usable cached row. The same allowlist applies when loading a file.
pub fn safe_failure(id: &str, raw: &str) -> &'static str {
    if !PROVIDERS.contains(&id) {
        return "额度文件不可读";
    }
    let message = raw.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|s| message.contains(s));
    if has(&["超时", "timed out", "timeout"]) {
        "连接超时"
    } else if id == "doubao" && has(&["屏幕录制", "屏幕权限"]) {
        "缺少屏幕录制权限"
    } else if id == "doubao" && has(&["打开豆包客户端"]) {
        "请打开豆包客户端"
    } else if id == "doubao" && has(&["豆包侧栏"]) {
        "请展开豆包侧栏"
    } else if has(&["429", "请求过于频繁", "限流"]) {
        "请求过于频繁"
    } else if id == "opencode" && has(&["go 额度访问受限"]) {
        "Go 额度访问受限"
    } else if id == "opencode" && has(&["go 密钥无效"]) {
        "Go 密钥无效"
    } else if has(&["403", "forbidden", "访问受限"]) {
        "访问受限"
    } else if is_authentication_error(&message) {
        "登录已失效"
    } else if has(&["网络", "代理"]) {
        "检查网络与代理"
    } else {
        "暂时无法读取"
    }
}

/// Only return fixed local text, even for untrusted cache files.
pub fn cached_failure(row: &Value) -> Option<&'static str> {
    let raw = text(row, "refreshError");
    (used(row) && cached(row) && !raw.is_empty()).then(|| safe_failure(text(row, "id"), raw))
}

pub fn source_millis(value: &Value) -> Option<i64> {
    parse_time(value).map(|t| t.timestamp_millis())
}

/// Ordering watermark, in milliseconds. A failed refresh must not make
/// yesterday's balance look fresh, but it supersedes older in-flight work.
pub fn observation_millis(snapshot: &Value, row: &Value) -> Option<i64> {
    let actual = parse_time(sampled(snapshot, row));
    let failed = cached_failure(row).and_then(|_| parse_time(&row["refreshFailedAt"]));
    // A file has two clocks: its author's observation and our read attempt.
    // A repaired file may still contain exactly the same observation.
    let read = (!PROVIDERS.contains(&text(row, "id")))
        .then(|| parse_time(&row["feedReadAt"]))
        .flatten();
    actual.max(failed).max(read).map(|d| d.timestamp_millis())
}

fn network(row: &Value) -> bool {
    if row["status"] != "error" {
        return false;
    }
    let err = text(row, "error").to_ascii_lowercase();
    [
        "could not resolve host",
        "network is unreachable",
        "no route to host",
        "failed to connect",
        "connection refused",
        "network request failed",
        "curl: (5)",
        "curl: (6)",
        "curl: (7)",
        "curl: (28)",
        "curl: (35)",
        "could not resolve proxy",
        "network is down",
        "timed out",
        "timeout",
        "etimedout",
        "econnreset",
        "enotfound",
        "eai_again",
        "ssl_error",
        "ssl_connect",
        "certificate",
        "连接超时",
        "检查网络或代理",
    ]
    .iter()
    .any(|s| err.contains(s))
}
fn requested(only: &[String], id: &str) -> bool {
    only.is_empty() || only.iter().any(|s| s == id)
}
pub fn failed_snapshot(cfg: &Value, previous: &Value, only: &[String]) -> Value {
    let mut snap = current_accounts(cfg, previous);
    if let Some(rows) = snap.get_mut("providers").and_then(Value::as_array_mut) {
        for row in rows {
            if requested(only, text(row, "id")) {
                *row = cached_row(previous, row)
            }
        }
        snap["errorMessage"] = json!("刷新失败，保留上次数据");
    }
    snap
}
/// No stale account, credential revision, or late packet can replace a newer sample.
/// Merged envelopes are for display only. History receives current_accounts(cfg, incoming).
pub fn merge_snapshot(cfg: &Value, previous: &Value, incoming: &Value, only: &[String]) -> Value {
    let prev = current_accounts(cfg, previous);
    let mut next = current_accounts(cfg, incoming);
    if next.is_null() || !valid_snapshot(incoming) {
        return failed_snapshot(cfg, &prev, only);
    }
    let source = list(&incoming["providers"]);
    let rows = list(&next["providers"]);
    let rows: Vec<_> = rows
        .iter()
        .filter(|r| requested(only, text(r, "id")))
        .collect();
    if rows.is_empty() && (!source.is_empty() || !only.is_empty()) {
        return prev;
    }
    let old = list(&prev["providers"]);
    let mut merged: Vec<_> = old
        .iter()
        .filter(|r| {
            !only.is_empty()
                || (source.iter().any(|s| s["id"] == r["id"])
                    && !rows.iter().any(|s| s["id"] == r["id"]))
        })
        .map(|r| stamped(&prev, r))
        .collect();
    let mut seen = HashSet::new();
    let mut failed = Vec::new();
    let mut eligible = 0;
    for r in rows {
        let id = text(r, "id");
        if !seen.insert(id) {
            continue;
        }
        let prior = old.iter().find(|p| p["id"] == id);
        let mut row = r.clone();
        row["sampledAt"] = sampled(incoming, r).clone();
        let net = network(r);
        let is_local = id == "doubao" || !PROVIDERS.contains(&id);
        let late =
            prior.is_some_and(|p| observation_millis(&prev, p) > observation_millis(incoming, r));
        if let Some(previous) = prior {
            if late && row["status"] != "disabled" {
                row = stamped(&prev, previous)
            } else if (net || (is_local && r["status"] == "error")) && used(previous) {
                row = cached_row(&prev, previous);
                let reason = safe_failure(id, text(r, "error"));
                row["refreshError"] = json!(if net && reason == "暂时无法读取" {
                    "检查网络与代理"
                } else {
                    reason
                });
                row["refreshFailedAt"] = sampled(incoming, r).clone();
            }
        }
        if !late && !matches!(text(r, "status"), "disabled" | "unconfigured") {
            eligible += 1;
            if net {
                failed.push(text(r, "name").to_owned())
            }
        }
        if let Some(target) = merged.iter_mut().find(|p| p["id"] == id) {
            *target = row
        } else {
            merged.push(row)
        }
    }
    if only.len() == 1 && only[0] == "doubao" {
        next["isOffline"] = json!(prev["isOffline"] == true);
        next["errorMessage"] = prev["errorMessage"].clone();
    } else {
        let offline = eligible > 0
            && eligible == failed.len()
            && merged.iter().filter(|p| used(p)).all(cached);
        next["isOffline"] = json!(offline);
        next["errorMessage"] = if !failed.is_empty() && !offline {
            json!(format!("{} 刷新失败", failed.join("、")))
        } else {
            Value::Null
        };
    }
    if parse_time(&prev["updatedAt"]) > parse_time(&next["updatedAt"]) {
        next["updatedAt"] = prev["updatedAt"].clone();
    }
    next["providers"] = Value::Array(merged);
    next
}
pub fn valid_snapshot(snap: &Value) -> bool {
    if !snap["providers"].is_array()
        || snap.get("schema").is_some_and(|v| !v.is_null() && v != 1)
        || parse_time(&snap["updatedAt"]).is_none()
    {
        return false;
    }
    let mut seen = HashSet::new();
    list(&snap["providers"]).iter().all(|r| {
        let id = text(r, "id");
        valid_id(id)
            && seen.insert(id)
            && r["name"].is_string()
            && r["status"].is_string()
            && r["metrics"].is_array()
            && list(&r["metrics"]).iter().all(|m| {
                m["kind"].is_string()
                    && m["label"].is_string()
                    && ["usedPercent", "remainingPercent"].iter().all(|k| {
                        m[*k].is_null()
                            || m[*k].as_f64().is_some_and(|n| (0.0..=100.0).contains(&n))
                    })
            })
    })
}
pub fn load_cache(dir: &Path, cfg: &Value) -> ServiceResult {
    let Some(data) = files::bytes(&dir.join("last-snapshot.json"))? else {
        return Ok(Value::Null);
    };
    let raw: Value = serde_json::from_slice(&data).map_err(|_| "快照格式无效")?;
    if !valid_snapshot(&raw) {
        return Err("快照版本或数据格式不受支持".into());
    }
    let mut snap = current_accounts(cfg, &raw);
    if list(&snap["providers"]).is_empty() {
        return Ok(Value::Null);
    }
    if let Some(rows) = snap["providers"].as_array_mut() {
        for row in rows {
            *row = cached_row(&raw, row)
        }
    }
    Ok(snap)
}
pub fn valid_feed_id(id: &str) -> bool {
    id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && !matches!(id, "all" | "quota" | "constructor" | "catalog")
        && !PROVIDERS.contains(&id)
}

/// Apply one feed without changing the network envelope or other observations.
/// A slower file import may not displace a more recent reading of the same ID.
pub fn merge_import(snapshot: &mut Value, row: &Value) -> bool {
    let id = text(row, "id");
    if !valid_feed_id(id)
        || source_millis(&row["feedReadAt"]).is_none()
        || source_millis(&row["sampledAt"]).is_none()
        || !matches!(text(row, "status"), "ok" | "disabled")
    {
        return false;
    }
    if snapshot.is_null() || snapshot.is_object() && snapshot.get("providers").is_none() {
        // A first launch without a cache may have only the offline flag.
        snapshot["schema"] = json!(1);
        snapshot["updatedAt"] = row["feedReadAt"].clone();
        snapshot["sampledAt"] = row["feedReadAt"].clone();
        snapshot["providers"] = json!([]);
    }
    let Some(rows) = snapshot.get_mut("providers").and_then(Value::as_array_mut) else {
        return false;
    };
    if let Some(old) = rows.iter_mut().find(|o| o["id"] == id) {
        if source_millis(&old["feedReadAt"]) > source_millis(&row["feedReadAt"])
            || (matches!(text(old, "status"), "ok" | "warn")
                && source_millis(&old["sampledAt"]) > source_millis(&row["sampledAt"]))
        {
            return false;
        }
        *old = row.clone();
    } else {
        rows.push(row.clone());
    }
    true
}

/// Neither load_cache (marks every row cached) nor save_cache (projects the
/// entire envelope) is appropriate when importing one verified local reading.
/// None indicates a superseded file, Some(true) a new historical observation.
pub fn save_feed_cache(dir: &Path, row: &Value) -> Result<Option<bool>, String> {
    let path = dir.join("last-snapshot.json");
    let _guard = files::lock(&path, ".flock", true)?;
    let mut snap = match files::bytes(&path)? {
        Some(bytes) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(valid_snapshot)
            .ok_or("原额度缓存不可读")?,
        None => Value::Null,
    };
    let repeat = list(&snap["providers"]).iter().any(|prior| {
        prior["id"] == row["id"] && prior["sampledAt"] == row["sampledAt"] && used(prior)
    });
    // Do not copy arbitrary top-level data from the caller into the cache.
    let mut imported = json!({});
    for key in [
        "id",
        "name",
        "status",
        "metrics",
        "sampledAt",
        "feedReadAt",
        "balance",
        "cached",
        "localAccountID",
        "selectionRevision",
    ] {
        if let Some(value) = row.get(key) {
            imported[key] = value.clone();
        }
    }
    if !merge_import(&mut snap, &imported) {
        return Ok(None);
    }
    if !valid_snapshot(&snap) {
        return Err("本地额度快照无效".into());
    }
    files::write(
        &path,
        &serde_json::to_vec(&snap).map_err(|_| "快照序列化失败")?,
        false,
    )?;
    Ok(Some(!repeat))
}
pub fn save_cache(dir: &Path, snap: &Value) -> Result<(), String> {
    if !valid_snapshot(snap) {
        return Err("拒绝保存无效快照".into());
    }
    let path = dir.join("last-snapshot.json");
    let _guard = files::lock(&path, ".flock", true)?;
    // Never copy connection settings or unknown top-level payloads into the cache.
    let mut out = json!({"schema":1,"updatedAt":snap["updatedAt"],"sampledAt":snap["sampledAt"],"providers":[]});
    if let Some(t) = parse_time(&snap["feedsCheckedAt"]) {
        out["feedsCheckedAt"] = json!(t.to_rfc3339_opts(SecondsFormat::Millis, true));
    }
    for r in list(&snap["providers"]) {
        let mut row = json!({});
        for key in [
            "id",
            "name",
            "status",
            "metrics",
            "headline",
            "detail",
            "error",
            "account",
            "plan",
            "consumed",
            "balance",
            "subscriptionUntil",
            "subscriptionRenewsAt",
            "subscriptionWillRenew",
            "cost",
            "serviceStatus",
            "serviceStatusDescription",
            "sampledAt",
            "cached",
            "localAccountID",
            "selectionRevision",
        ] {
            if let Some(v) = r.get(key) {
                row[key] = v.clone()
            }
        }
        if let Some(t) = parse_time(&r["feedReadAt"]) {
            row["feedReadAt"] = json!(t.to_rfc3339_opts(SecondsFormat::Millis, true));
        }
        if let Some(cause) = cached_failure(r) {
            row["refreshError"] = json!(cause);
            if let Some(t) = parse_time(&r["refreshFailedAt"]) {
                row["refreshFailedAt"] = json!(t.to_rfc3339_opts(SecondsFormat::Millis, true));
            }
        }
        out["providers"].as_array_mut().unwrap().push(row);
    }
    files::write(
        &path,
        &serde_json::to_vec(&out).map_err(|_| "快照序列化失败")?,
        false,
    )
}
pub fn save_widget(dir: &Path, cfg: &Value, snap: &Value) -> Result<(), String> {
    let filtered = current_accounts(cfg, snap);
    let source = list(&filtered["providers"]);
    let rows: Vec<_> = display_order(cfg, &filtered)
        .into_iter()
        .filter_map(|id| source.iter().find(|r| r["id"] == id && visible(cfg, r)))
        .map(|r| {
            let name = text(r, "name");
            json!({
                "id":r["id"],
                "name":if name.is_empty() { text(r, "id") } else { name },
                "value":provider_presentation(cfg,r)["riskDescription"],
                "sampledAt":string(sampled(&filtered, r)),
                "cached":cached(r) || filtered["isOffline"] == true
            })
        })
        .collect();
    files::write(
        &dir.join("widget-values.json"),
        json!({"providers":rows}).to_string().as_bytes(),
        false,
    )
}
