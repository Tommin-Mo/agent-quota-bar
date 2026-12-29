use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{collections::HashSet, path::Path};

pub fn is_authentication_error(raw: &str) -> bool {
    let s = raw.to_lowercase();
    [
        "api key 无效",
        "api key 已过期",
        "apikey 无效",
        "密钥无效",
        "密钥已过期",
        "invalid api key",
        "invalid_api_key",
        "incorrect api key",
        "api key invalid",
        "unauthorized",
        "unauthenticated",
        "authentication failed",
        "auth failed",
        "cookie 已失效",
        "cookie 失效",
        "cookie expired",
        "cookie 无效",
        "invalid cookie",
        "登录态",
        "登录已失效",
        "登录已过期",
        "登录失效",
        "请重新登录",
        "重新登录",
        "未登录",
        "重新授权",
        "授权已过期",
        "未授权",
        "token 已过期",
        "token 已失效",
        "token expired",
        "invalid token",
        "invalid_grant",
        "credential",
        "凭据",
        "http 401",
        "http 403",
        "401 unauthorized",
        "403 forbidden",
    ]
    .iter()
    .any(|p| s.contains(p))
}
pub fn quota_dedupe_path(id: &str, account: &str) -> String {
    if !account.is_empty() && account != "default" {
        format!(
            "notifications.accountQuota.{id}.{}",
            STANDARD.encode(account)
        )
    } else {
        format!("notifications.last.{id}")
    }
}
fn stale(row: &Value, snap: &Value, now: i64, hours: i64) -> bool {
    used(row)
        && [&row["sampledAt"], &snap["sampledAt"], &snap["updatedAt"]]
            .into_iter()
            .find(|v| !v.is_null())
            .and_then(unix)
            .is_some_and(|t| now.saturating_sub(t) >= hours.saturating_mul(3600))
}
fn subscription(r: &Value, days: i64, now: i64) -> Option<String> {
    let until = unix(&r["subscriptionUntil"])?;
    if r["subscriptionWillRenew"] == true && until > now {
        return None;
    }
    let delta = (local(until).date_naive() - local(now).date_naive()).num_days();
    let date = day(until);
    if until < now {
        Some(format!("订阅已于 {date} 到期，请及时续费。"))
    } else if delta == 0 {
        Some(format!("订阅今天到期（{date}）。"))
    } else if delta <= days {
        Some(format!("订阅将在 {delta} 天后到期（{date}）。"))
    } else {
        None
    }
}
fn credential(row: &Value, account: &Value, days: i64, now: i64) -> Option<String> {
    if row["status"] != "error"
        || !["error", "detail", "headline"]
            .iter()
            .any(|k| is_authentication_error(text(row, k)))
    {
        return None;
    }
    let mut msg = String::from("登录态或密钥可能已失效，请重新登录或更新凭据。");
    // System banners can appear on a locked screen. Never reveal account names, user IDs, or raw errors.
    if let Some(t) = unix(&account["updatedAt"]).or_else(|| unix(&account["createdAt"])) {
        let d = now.saturating_sub(t) / 86400;
        if d >= days {
            msg.push_str(&format!("凭据已 {d} 天未更新。"))
        }
    }
    Some(msg)
}
pub fn quota_alert(cfg: &Value, row: &Value) -> Option<(&'static str, String)> {
    if !used(row) || cached(row) {
        return None;
    }
    let (tier, _, metric) = presentation::risk(cfg, row)?;
    if tier > 2 {
        return None;
    }
    let v = value_text(cfg, metric);
    if metric["kind"] == "percent" {
        let label = text(metric, "label");
        return Some((
            "percent",
            format!("{label}剩 {v}（提醒线 {}%）", thresholds(cfg).0),
        ));
    }
    let currency = text(metric, "currency");
    let unit = if !currency.is_empty() {
        currency
    } else if row["id"] == "doubao" {
        "额度"
    } else {
        "积分"
    };
    let amount = if currency.is_empty() {
        format!("{v} {unit}")
    } else {
        v
    };
    if remaining_number(row)? <= 0.0 {
        Some(("credit", format!("剩余 {amount}（额度已耗尽 · {unit}）")))
    } else {
        Some((
            "credit",
            format!(
                "剩余 {amount}（提醒线 {} {unit}）",
                credit_threshold(cfg, row)?
            ),
        ))
    }
}
/// Returns deduplicated requests only. The platform owner keeps path in flight until completion.
pub fn notification_candidates(cfg: &Value, snap: &Value, now: i64) -> Value {
    let n = &cfg["notifications"];
    if n["enabled"] != true {
        return json!([]);
    }
    let hours = integer(&n["staleHours"], 12).max(1);
    let days = integer(&n["subscriptionDays"], 3).max(1);
    let creds = integer(&n["credentialDays"], 60).max(1);
    let today = day(now);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |path: String, title: String, body: String, id: &str, kind: &str| {
        if read(cfg, &path) != &today && seen.insert(path.clone()) {
            out.push(json!({"path":path,"date":today,"title":title,"body":body,"provider":id,"kind":kind}))
        }
    };
    let snap = current_accounts(cfg, snap);
    let rows = list(&snap["providers"]);
    let expired: Vec<_> = rows
        .iter()
        .filter(|r| stale(r, &snap, now, hours))
        .map(|r| text(r, "name"))
        .collect();
    if !expired.is_empty() {
        push(
            "notifications.last.stale".into(),
            "额度数据已过期".into(),
            format!("{} 已超过 {hours} 小时没有成功更新", expired.join("、")),
            "",
            "stale",
        )
    }
    for row in rows {
        if row["status"] == "disabled" || cached(row) || stale(row, &snap, now, hours) {
            continue;
        }
        let id = text(row, "id");
        let name = text(row, "name");
        let account = active_account(cfg, id);
        if let Some(body) = credential(row, &account, creds, now) {
            push(
                format!("notifications.last.credential.{id}"),
                format!("{name} 登录凭据可能已失效"),
                body,
                id,
                "credential",
            );
            continue;
        }
        if let Some(body) = subscription(row, days, now) {
            push(
                format!("notifications.last.subscription.{id}"),
                format!("{name} 订阅提醒"),
                body,
                id,
                "subscription",
            )
        }
        if let Some((kind, body)) = quota_alert(cfg, row) {
            let key = row["localAccountID"]
                .as_str()
                .unwrap_or_else(|| text(&account, "id"));
            push(
                quota_dedupe_path(id, key),
                format!("{name} 额度偏低"),
                body,
                id,
                kind,
            )
        }
    }
    Value::Array(out)
}
pub fn mark_notified(path: &Path, candidate: &Value) -> ServiceResult {
    let id = text(candidate, "provider");
    let kind = text(candidate, "kind");
    let key = text(candidate, "path");
    let date = text(candidate, "date");
    let valid = match kind {
        "stale" => key == "notifications.last.stale",
        "credential" | "subscription" => {
            valid_id(id) && key == format!("notifications.last.{kind}.{id}")
        }
        "percent" | "credit" => {
            valid_id(id)
                && (key == format!("notifications.last.{id}")
                    || key
                        .strip_prefix(&format!("notifications.accountQuota.{id}."))
                        .is_some_and(|v| !v.is_empty() && STANDARD.decode(v).is_ok()))
        }
        _ => false,
    };
    if !valid || !valid_day(date) {
        return Err("通知确认无效".into());
    }
    config::transact(path, |disk| {
        let mut next = disk.clone();
        if string(read(disk, key)) < date {
            set(&mut next, key, json!(date))?;
            if matches!(kind, "percent" | "credit") {
                set(
                    &mut next,
                    &format!("notifications.lastKind.{id}"),
                    json!(kind),
                )?
            }
        }
        Ok(next)
    })
}
