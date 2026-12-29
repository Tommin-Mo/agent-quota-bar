use super::*;
use chrono::{Days, Timelike};
use std::{cell::Cell, path::Path, time::Duration};

const BOTH: [&str; 2] = ["trae", "workbuddy"];
const COOLDOWN: i64 = 1800;
type Execute<'a> = dyn FnMut(&Value, &[String], &dyn Fn(&str) -> bool) -> ServiceResult + 'a;
pub fn beijing_day(now: i64) -> String {
    utc(now.saturating_add(28800))
        .format("%Y-%m-%d")
        .to_string()
}
fn hour(cfg: &Value) -> i64 {
    integer(&cfg["checkin"]["hour"], 9).clamp(0, 23)
}
fn valid_hour(cfg: &Value) -> bool {
    cfg["checkin"]
        .get("hour")
        .is_none_or(|v| matches!(v.as_i64(), Some(0..=23)))
}
fn auto(cfg: &Value) -> bool {
    cfg.get("checkin").is_none_or(Value::is_object)
        && cfg["checkin"].get("auto").is_none_or(|v| *v == true)
}
/// Compatibility is an explicit choice for these two clients only. A removed
/// account leaves an empty array and must not implicitly reactivate a login.
/// Older releases left an empty account list after removing the last row.
/// Permit a fresh explicit choice only if no manual credentials remain.
pub fn may_connect_client(id: &str, p: &Value) -> bool {
    BOTH.contains(&id)
        && (p.is_object() || p.is_null())
        && p.get("accounts")
            .is_none_or(|a| a.as_array().is_some_and(Vec::is_empty))
        && p.get("activeAccount").is_none_or(|v| v == "")
        && credential_keys(id)
            .iter()
            .filter(|k| **k != "edition")
            .all(|k| p.get(*k).is_none_or(|v| v == ""))
}
pub fn installed_client(id: &str, provider: &Value) -> bool {
    BOTH.contains(&id)
        && provider["clientMode"] == "installed"
        && provider.get("accounts").is_none()
        && provider.get("activeAccount").is_none()
        && ["token", "cookie"]
            .iter()
            .all(|k| provider.get(*k).is_none_or(|v| v == ""))
}
fn ready(provider: &Value, id: &str) -> bool {
    installed_client(id, provider)
        || (!text(provider, "token").trim().is_empty()
            && (id != "trae" || !text(provider, "deviceId").trim().is_empty()))
}
// Persist only the same local identifiers used by quota history, never a
// credential or a display name. Returning to a wallet restores its receipt.
fn receipt_owner(provider: &Value) -> Value {
    json!([
        aqb_data::wallet_owner(provider),
        text(provider, "quotaRevision")
    ])
}

// Legacy receipts have no owner. Bind them to the old wallet during the
// first selection change, while the config transaction still holds both.
pub(crate) fn preserve_receipts(before: &Value, after: &mut Value) -> Result<(), String> {
    for id in BOTH {
        let receipt = &before["checkin"];
        if receipt["results"][id].is_string()
            && receipt["resultOwners"][id].is_null()
            && receipt["resultDate"] == after["checkin"]["resultDate"]
            && receipt["results"][id] == after["checkin"]["results"][id]
            && receipt_owner(&before["providers"][id]) != receipt_owner(&after["providers"][id])
        {
            set(
                after,
                &format!("checkin.resultOwners.{id}"),
                receipt_owner(&before["providers"][id]),
            )?;
        }
    }
    Ok(())
}
fn settled(c: &Value, today: &str, id: &str) -> bool {
    c["resultDate"] == today && matches!(text(&c["results"], id), "ok" | "already" | "inactive")
}
// A time-zone change can move the local calendar back a day. Don't replace
// tomorrow's receipts with an earlier date and then submit again on return.
fn future_receipt(c: &Value, today: &str) -> bool {
    ["lastDate", "resultDate"].iter().any(|key| {
        let date = text(c, key);
        date > today && valid_day(date)
    })
}
fn eligible(cfg: &Value, today: &str, id: &str) -> bool {
    let p = &cfg["providers"][id];
    let c = &cfg["checkin"];
    p.get("enabled").is_none_or(|v| *v == true)
        && ready(p, id)
        && !future_receipt(c, today)
        && !settled(c, today, id)
        && !reserved(c, today, id)
        && account_mirror_matches(id, p)
}
fn reserved(c: &Value, today: &str, id: &str) -> bool {
    // A malformed or future reservation cannot authorize another claim.
    c.get("claimDates").is_some_and(|dates| {
        !dates.is_object()
            || dates
                .get(id)
                .is_some_and(|date| !valid_day(string(date)) || string(date) >= today)
    })
}
fn completed(cfg: &Value, now: i64) -> bool {
    let c = &cfg["checkin"];
    let today = day(now);
    c["lastDate"] == today
        && !text(c, "lastSummary").contains("失败")
        // Legacy daily receipts without a provider breakdown still cover
        // both clients. With a breakdown, a newly enabled client can be due.
        && (!BOTH.iter().any(|id| settled(c, &today, id))
            || !BOTH.iter().any(|id| eligible(cfg, &today, id)))
        && BOTH
            .iter()
            .all(|id| settled(c, &today, id) || !reserved(c, &today, id))
}
fn enabled(cfg: &Value) -> bool {
    let prefs = &cfg["checkin"]["doubao"];
    let service = &cfg["providers"]["doubao"];
    prefs["enabled"] == true
        && prefs.get("revision").is_none_or(Value::is_string)
        && service.get("quotaRevision").is_none_or(Value::is_string)
        && text(prefs, "revision") == text(service, "quotaRevision")
}
// The combined legacy report used local dates. A date alone cannot identify
// a Beijing day. Require its timestamp and the same wallet before retiring it.
fn legacy_doubao_today(cfg: &Value, now: i64) -> bool {
    let c = &cfg["checkin"];
    let prefs = &c["doubao"];
    if !matches!(text(&c["results"], "doubao"), "ok" | "already")
        || !enabled(cfg)
        || prefs.get("date").is_some()
        || prefs.get("state").is_some()
    {
        return false;
    }
    let Ok(stamp) = DateTime::parse_from_rfc3339(text(c, "lastAttempt")) else {
        return false;
    };
    let at = stamp.timestamp();
    let current = receipt_owner(&cfg["providers"]["doubao"]);
    let same_wallet = match c["resultOwners"].get("doubao") {
        Some(owner) => *owner == current,
        None => current == json!(["", ""]),
    };
    same_wallet && at <= now && c["resultDate"] == day(at) && beijing_day(at) == beijing_day(now)
}
pub(crate) fn keep_doubao_reservation(cfg: &mut Value, now: i64) {
    if legacy_doubao_today(cfg, now) {
        let prefs = &mut cfg["checkin"]["doubao"];
        prefs["date"] = json!(beijing_day(now));
        prefs["state"] = json!("unconfirmed");
    }
}
pub(crate) fn valid_cookie(cookie: &Value) -> bool {
    let s = string(cookie);
    if s.chars().any(char::is_control) {
        return false;
    }
    let s = s
        .split_once(':')
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("cookie"))
        .map(|(_, v)| v)
        .unwrap_or(s);
    !s.trim().is_empty()
}
fn doubao_status(cfg: &Value, now: i64) -> String {
    let prefs = &cfg["checkin"]["doubao"];
    let today = beijing_day(now);
    if !enabled(cfg) {
        return "关闭".into();
    }
    let service = &cfg["providers"]["doubao"];
    if service.get("enabled").is_some_and(|v| *v != true) {
        return "服务已停用，签到暂停".into();
    }
    if !valid_cookie(&service["cookie"]) {
        return "缺少登录态，签到暂停".into();
    }
    if !valid_day(text(prefs, "start"))
        || !valid_hour(cfg)
        || prefs
            .get("date")
            .is_some_and(|v| !valid_day(string(v)) || string(v) > today.as_str())
    {
        return "签到设置无效，请重新确认".into();
    }
    if text(prefs, "start") == beijing_day(now.saturating_add(86400)) {
        return format!("明日起北京时间 {:02}:00", hour(cfg));
    }
    if text(prefs, "start") > today.as_str() {
        return format!("{} 起北京时间 {:02}:00", text(prefs, "start"), hour(cfg));
    }
    if prefs["date"] == today || legacy_doubao_today(cfg, now) {
        return match text(prefs, "state") {
            "already" | "confirmed" => "今日已签",
            "rejected" => "平台未接受，请在豆包核对",
            "skipped" => "无法确认领取条件，今日跳过",
            _ => "结果待确认，今日不重试",
        }
        .into();
    }
    format!("每天北京时间 {:02}:00", hour(cfg))
}
pub fn checkin_status(cfg: &Value, now: i64) -> Value {
    let c = &cfg["checkin"];
    let today = day(now);
    let different = |id: &str| {
        let owner = &c["resultOwners"][id];
        c["resultDate"] == today
            && c["results"][id].is_string()
            && !owner.is_null()
            && *owner != receipt_owner(&cfg["providers"][id])
    };
    let other = BOTH.iter().any(|id| different(id));
    // Completion on disk guards the service for the whole day. A receipt for
    // another wallet is never proof that the current one was rewarded.
    let done = completed(cfg, now) && !other;
    let available = BOTH.iter().any(|id| eligible(cfg, &today, id));
    let can_claim = available && skip(cfg, now, true).is_none();
    let due = available && skip(cfg, now, false).is_none();
    // A new attempt updates lastAttempt before replacing the prior receipt.
    // Only legacy summaries without a result date need a timestamp fallback.
    let current_summary = c["resultDate"] == today
        || ((c["resultDate"].is_null() || c["resultDate"] == "")
            && (c["lastDate"] == today
                || unix(&c["lastAttempt"]).is_some_and(|at| day(at) == today)));
    let raw = if current_summary {
        text(c, "lastSummary")
    } else {
        ""
    };
    let status = if future_receipt(c, &today) {
        "签到记录晚于今天，请核对系统日期和时区"
    } else if other {
        "今日记录包含其他账户，请核对各项状态"
    } else if raw.chars().any(char::is_control) || raw.chars().count() > 180 {
        "签到失败，请重试"
    } else if BOTH
        .iter()
        .any(|id| !settled(c, &today, id) && reserved(c, &today, id))
    {
        "签到结果待确认，请在官方客户端核对"
    } else if done && raw.is_empty() {
        "未返回签到结果"
    } else if done || raw.contains("失败") {
        raw
    } else {
        "今日待签到"
    };
    let detail = if !auto(cfg) {
        "自动签到已关闭".into()
    } else if done {
        "明天自动继续".into()
    } else {
        format!("每日 {:02}:00 自动签到", hour(cfg))
    };
    let mut results = json!({});
    for id in BOTH {
        let state = if c["resultDate"] == today {
            text(&c["results"], id)
        } else {
            ""
        };
        results[id] = json!(match state {
            _ if cfg["providers"][id]["enabled"] == false => "已停用",
            _ if different(id) && (reserved(c, &today, id) || settled(c, &today, id)) =>
                "其他账户已处理",
            "ok" | "already" => "已签到",
            "inactive" => "无签到",
            _ if reserved(c, &today, id) => "结果待确认",
            _ if !account_mirror_matches(id, &cfg["providers"][id]) => "请重新选择账户",
            _ if !ready(&cfg["providers"][id], id) => "待配置",
            _ if future_receipt(c, &today) => "日期待核对",
            "failed" => "签到失败",
            _ => "待签到",
        });
    }
    json!({"auto":auto(cfg),"hour":hour(cfg),"completed":done,"canClaim":can_claim,"due":due,"statusText":status,"detailText":detail,"results":results,
        "doubaoEnabled":enabled(cfg),"doubaoStatus":doubao_status(cfg,now)})
}
pub fn next_check(cfg: &Value, now: i64) -> i64 {
    let retry = now.saturating_add(900);
    let t = local(now);
    if !auto(cfg) || !valid_hour(cfg) {
        return now.saturating_add(86400);
    }
    let today = day(now);
    let done = completed(cfg, now) || !BOTH.iter().any(|id| eligible(cfg, &today, id));
    if !done && t.hour() as i64 >= hour(cfg) {
        let cool = unix(&cfg["checkin"]["lastAttempt"])
            .filter(|&last| last <= now)
            .map(|last| last.saturating_add(COOLDOWN))
            .unwrap_or(retry);
        return retry.max(cool);
    }
    let due = t
        .date_naive()
        .checked_add_days(Days::new(u64::from(done)))
        .and_then(|d| d.and_hms_opt(hour(cfg) as u32, 0, 0))
        .and_then(|d| Local.from_local_datetime(&d).earliest());
    due.map(|d| retry.max(d.timestamp() + 60)).unwrap_or(retry)
}
fn eligible_db(cfg: &Value, t: i64) -> bool {
    let p = &cfg["providers"]["doubao"];
    let prefs = &cfg["checkin"]["doubao"];
    enabled(cfg)
        && valid_hour(cfg)
        && p.get("enabled").is_none_or(|v| *v == true)
        && valid_cookie(&p["cookie"])
        && utc(t.saturating_add(28800)).hour() as i64 >= hour(cfg)
        && valid_day(text(prefs, "start"))
        && text(prefs, "start") <= beijing_day(t).as_str()
}
pub fn doubao_due(cfg: &Value, t: i64) -> bool {
    eligible_db(cfg, t)
        && !legacy_doubao_today(cfg, t)
        && cfg["checkin"]["doubao"]
            .get("date")
            .is_none_or(|d| valid_day(string(d)) && string(d) < beijing_day(t).as_str())
}
fn run_doubao(
    path: &Path,
    clock: &dyn Fn() -> i64,
    execute: &mut Execute<'_>,
) -> Result<Option<String>, String> {
    // Persist the reservation before any I/O. The date stays reserved even after crash or cancellation.
    let mut reserved = false;
    let cfg = config::transact(path, |disk| {
        let mut next = disk.clone();
        let t = clock();
        if doubao_due(disk, t) {
            let state = &mut next["checkin"]["doubao"];
            state["date"] = json!(beijing_day(t));
            state["state"] = json!("pending");
            reserved = true;
        }
        Ok(next)
    })?;
    if !reserved {
        return Ok(None);
    }
    let matches = |disk: &Value| {
        disk["checkin"]["doubao"] == cfg["checkin"]["doubao"]
            && disk["providers"]["doubao"]["cookie"] == cfg["providers"]["doubao"]["cookie"]
            && enabled(disk)
    };
    // The provider receives a one-use permission, even if a transport invokes its callback twice.
    let consumed = Cell::new(false);
    let guard = |id: &str| {
        id == "doubao"
            && !consumed.replace(true)
            && read_config(path).is_ok_and(|c| {
                let t = clock();
                matches(&c)
                    && c["checkin"]["doubao"]["date"] == beijing_day(t)
                    && eligible_db(&c, t)
            })
    };
    let report = execute(&cfg, &["doubao".to_owned()], &guard).unwrap_or_default();
    let rows = list(&report["results"]);
    let result = if rows.len() == 1 && rows[0]["provider"] == "doubao" {
        match text(&rows[0], "state") {
            s @ ("confirmed" | "already" | "skipped" | "rejected") => s,
            _ => "unconfirmed",
        }
    } else {
        "unconfirmed"
    };
    let mut recorded = false;
    config::transact(path, |disk| {
        let mut next = disk.clone();
        if matches(disk) {
            recorded = true;
            next["checkin"]["doubao"]["state"] = json!(result);
        }
        Ok(next)
    })?;
    Ok(Some(if recorded { result } else { "skipped" }.to_owned()))
}
fn skip(c: &Value, t: i64, manual: bool) -> Option<&'static str> {
    if !manual && (!auto(c) || !valid_hour(c)) {
        return Some("disabled");
    }
    if completed(c, t) {
        return Some("already");
    }
    if !manual && (local(t).hour() as i64) < hour(c) {
        return Some("before-schedule");
    }
    if !manual
        && unix(&c["checkin"]["lastAttempt"])
            .is_some_and(|last| (0..COOLDOWN).contains(&t.saturating_sub(last)))
    {
        return Some("cooldown");
    }
    None
}
fn normal(
    path: &Path,
    manual: bool,
    clock: &dyn Fn() -> i64,
    execute: &mut Execute<'_>,
) -> ServiceResult {
    let mut only = Vec::new();
    let mut reason = None;
    let t = clock();
    let today = day(t);
    let cfg = config::transact(path, |disk| {
        let mut next = disk.clone();
        reason = skip(disk, t, manual);
        if reason.is_none() {
            for id in BOTH {
                if eligible(disk, &today, id) {
                    only.push(id.to_owned());
                }
            }
            if only.is_empty() {
                reason = Some("no-eligible-provider")
            } else {
                // A worker may run before GUI startup migrates the old report.
                keep_doubao_reservation(&mut next, t);
                set(&mut next, "checkin.lastAttempt", json!(iso(t)))?;
            }
        }
        Ok(next)
    })?;
    if let Some(reason) = reason {
        return Ok(json!({"schema":1,"skipped":reason,"results":[],"refresh":false}));
    }
    // Reserve only after the official status says a claim is available. A failed
    // status read can be retried; a lost response to a claim cannot.
    let granted = [const { Cell::new(false) }; BOTH.len()];
    let guard = |id: &str| {
        let Some(index) = only.iter().position(|s| s == id) else {
            return false;
        };
        if granted[index].get() {
            return false;
        }
        let allowed = config::transact(path, |disk| {
            let now = clock();
            let valid = day(now) == today
                && cfg["providers"][id] == disk["providers"][id]
                && cfg["checkin"]["lastAttempt"] == disk["checkin"]["lastAttempt"]
                && (manual
                    || (auto(disk) && valid_hour(disk) && local(now).hour() as i64 >= hour(disk)))
                && !completed(disk, now)
                && eligible(disk, &today, id);
            if !valid {
                return Err("签到状态已变化".into());
            }
            let mut next = disk.clone();
            set(&mut next, &format!("checkin.claimDates.{id}"), json!(today))?;
            Ok(next)
        })
        .is_ok();
        granted[index].set(allowed);
        allowed
    };
    let response = execute(&cfg, &only, &guard).unwrap_or_default();
    let mut results = Vec::new();
    for (index, id) in only.iter().enumerate() {
        let mut iter = list(&response["results"])
            .iter()
            .filter(|r| r["provider"] == *id);
        let item = iter
            .next()
            .filter(|_| iter.next().is_none())
            .unwrap_or(&Value::Null);
        let status = match text(item, "status") {
            "ok" if installed_client(id, &cfg["providers"][id]) && !granted[index].get() => {
                "failed"
            }
            s @ ("ok" | "already" | "inactive") => s,
            _ => "failed",
        };
        let points = number(&item["points"]).filter(|v| status != "failed" && *v >= 0.0);
        let streak = item["streak"]
            .as_i64()
            .filter(|v| status != "failed" && *v >= 0);
        let message = match status {
            "ok" => points
                .map(|v| format!("+{v}"))
                .unwrap_or_else(|| "已签到".into()),
            "already" => "已签".into(),
            "inactive" => "无签到".into(),
            _ => "失败".into(),
        };
        // Do not persist HTTP error payloads or auth material returned by providers.
        results.push(json!({"provider":id,"status":status,"points":points,"streak":streak,"message":message}));
    }
    let mut complete = true;
    config::transact(path, |disk| {
        if disk["checkin"]["lastAttempt"] != cfg["checkin"]["lastAttempt"] {
            return Err("签到批次已变更，未写入旧结果".into());
        }
        // One account changing cannot erase a confirmed sibling's receipt.
        results.retain(|item| {
            let id = text(item, "provider");
            cfg["providers"][id] == disk["providers"][id]
        });
        if results.len() != only.len() && results.iter().all(|item| item["status"] == "failed") {
            return Err("签到期间账户已变更，未写入旧账户结果".into());
        }
        let mut next = disk.clone();
        let c = &mut next["checkin"];
        let mut states = json!({});
        let mut owners = json!({});
        let mut parts = Vec::new();
        for id in BOTH {
            if let Some(item) = results.iter().find(|r| r["provider"] == id) {
                states[id] = item["status"].clone();
                owners[id] = receipt_owner(&disk["providers"][id]);
                if id == "workbuddy" && item["streak"].is_number() {
                    c["workbuddyStreak"] = item["streak"].clone()
                }
            } else if settled(c, &today, id) {
                states[id] = c["results"][id].clone()
            } else if reserved(c, &today, id) {
                states[id] = json!("failed");
                if only.iter().any(|requested| requested == id) {
                    owners[id] = receipt_owner(&cfg["providers"][id]);
                }
            } else {
                continue;
            }
            if owners[id].is_null() && c["resultDate"] == today {
                owners[id] = c["resultOwners"][id].clone();
            }
            if states[id] == "failed" {
                complete = false
            }
            let name = if id == "trae" { "Trae" } else { "WorkBuddy" };
            let msg = if states[id] == "failed" && reserved(c, &today, id) {
                "结果待确认"
            } else {
                results
                    .iter()
                    .find(|r| r["provider"] == id)
                    .map(|r| text(r, "message"))
                    .unwrap_or(if states[id] == "inactive" {
                        "无签到"
                    } else {
                        "已签"
                    })
            };
            parts.push(format!("{name} {msg}"))
        }
        c["results"] = states;
        c["resultOwners"] = owners;
        c["lastSummary"] = json!(parts.join(" · "));
        c["lastDetail"] = c["lastSummary"].clone();
        c["resultDate"] = json!(today);
        if complete {
            c["lastDate"] = json!(today)
        }
        Ok(next)
    })?;
    Ok(json!({"schema":1,"updatedAt":iso(clock()),"results":results,"refresh":manual||complete}))
}
pub fn run_checkin(
    path: &Path,
    mode: &str,
    mut execute: impl FnMut(&Value, &[String], &dyn Fn(&str) -> bool) -> ServiceResult,
) -> ServiceResult {
    run_with_clock(path, mode, &|| Utc::now().timestamp(), &mut execute)
}
fn checkin_lock_timeout(path: &Path, mode: &str, clock: &dyn Fn() -> i64) -> Duration {
    if mode == "background" && read_config(path).is_ok_and(|c| doubao_due(&c, clock())) {
        // A foreground check-in can run two 36-second client jobs in sequence.
        // Allow a bounded margin for their reservations and final receipts.
        Duration::from_secs(80)
    } else {
        Duration::ZERO
    }
}
fn run_with_clock(
    path: &Path,
    mode: &str,
    clock: &dyn Fn() -> i64,
    execute: &mut Execute<'_>,
) -> ServiceResult {
    if !matches!(mode, "manual" | "auto" | "background") {
        return Err("签到方式无效".into());
    }
    // The GUI can win the hourly race but it cannot handle a Doubao claim.
    // Only its scheduled worker may wait for that race, before any request.
    // run_doubao rereads the date and opt-in under the configuration lock.
    let timeout = checkin_lock_timeout(path, mode, clock);
    let _guard = files::lock_for(path, ".checkin.flock", timeout)?;
    // Give a due Beijing-day claim its turn before slow clients can cross
    // midnight. Otherwise keep the post-run check for an hour just reached.
    // Each job gets a single turn even on errors or a change of date.
    let early = (!timeout.is_zero()).then(|| run_doubao(path, clock, execute));
    let report = normal(path, mode == "manual", clock, execute);
    let db = match early {
        Some(out) => out?,
        None if mode == "background" => run_doubao(path, clock, execute)?,
        None => None,
    };
    let mut report = report?;
    if let Some(state) = db {
        report["doubaoState"] = json!(state);
        report["refresh"] = json!(true);
    }
    Ok(report)
}

#[cfg(test)]
#[path = "checkin_tests.rs"]
mod tests;
