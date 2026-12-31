use super::*;
use chrono::{Days, Timelike};
use std::{cell::Cell, path::Path};

pub const CHECKIN_PROVIDERS: [&str; 2] = ["trae", "workbuddy"];
const COOLDOWN: i64 = 1800;
type Execute<'a> = dyn FnMut(&Value, &[String], &dyn Fn(&str) -> bool) -> ServiceResult + 'a;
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
    CHECKIN_PROVIDERS.contains(&id)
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
    CHECKIN_PROVIDERS.contains(&id)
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
    for id in CHECKIN_PROVIDERS {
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
// A legacy single-provider run used the global date even when only Doubao ran.
// Only a matching, explicit receipt can disprove completion of both clients.
pub(crate) fn doubao_only_receipt(c: &Value) -> bool {
    c["lastDate"] == c["resultDate"]
        && valid_day(text(c, "lastDate"))
        && c["results"].as_object().is_some_and(|r| r.len() == 1)
        && matches!(text(&c["results"], "doubao"), "ok" | "already" | "inactive")
}
fn completed(cfg: &Value, now: i64) -> bool {
    let c = &cfg["checkin"];
    let today = day(now);
    c["lastDate"] == today
        && !doubao_only_receipt(c)
        && !text(c, "lastSummary").contains("失败")
        // Legacy daily receipts without a provider breakdown still cover
        // both clients. With a breakdown, a newly enabled client can be due.
        && (!CHECKIN_PROVIDERS.iter().any(|id| settled(c, &today, id))
            || !CHECKIN_PROVIDERS.iter().any(|id| eligible(cfg, &today, id)))
        && CHECKIN_PROVIDERS
            .iter()
            .all(|id| settled(c, &today, id) || !reserved(c, &today, id))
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
    let other = CHECKIN_PROVIDERS.iter().any(|id| different(id));
    // Completion on disk guards the service for the whole day. A receipt for
    // another wallet is never proof that the current one was rewarded.
    let done = completed(cfg, now) && !other;
    let available = CHECKIN_PROVIDERS.iter().any(|id| eligible(cfg, &today, id));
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
    } else if CHECKIN_PROVIDERS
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
    for id in CHECKIN_PROVIDERS {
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
    json!({"auto":auto(cfg),"hour":hour(cfg),"completed":done,"canClaim":can_claim,"due":due,"statusText":status,"detailText":detail,"results":results})
}
pub fn next_check(cfg: &Value, now: i64) -> i64 {
    let retry = now.saturating_add(900);
    let t = local(now);
    if !auto(cfg) || !valid_hour(cfg) {
        return now.saturating_add(86400);
    }
    let today = day(now);
    let done = completed(cfg, now) || !CHECKIN_PROVIDERS.iter().any(|id| eligible(cfg, &today, id));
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
            for id in CHECKIN_PROVIDERS {
                if eligible(disk, &today, id) {
                    only.push(id.to_owned());
                }
            }
            if only.is_empty() {
                reason = Some("no-eligible-provider")
            } else {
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
    let granted = [const { Cell::new(false) }; CHECKIN_PROVIDERS.len()];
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
        for id in CHECKIN_PROVIDERS {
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
fn run_with_clock(
    path: &Path,
    mode: &str,
    clock: &dyn Fn() -> i64,
    execute: &mut Execute<'_>,
) -> ServiceResult {
    if !matches!(mode, "manual" | "auto" | "background") {
        return Err("签到方式无效".into());
    }
    let _guard = files::lock(path, ".checkin.flock", false)?;
    normal(path, mode == "manual", clock, execute)
}

#[cfg(test)]
#[path = "checkin_tests.rs"]
mod tests;
