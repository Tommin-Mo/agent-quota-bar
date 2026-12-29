use crate::{
    feeds::read_json,
    field,
    http::{Api, Request},
    list,
    metrics::*,
    string, token, Error, Result,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn cli_path(home: &Path, s: &str) -> PathBuf {
    if s == "~" {
        home.to_owned()
    } else {
        home.join(s.strip_prefix("~/").unwrap_or(s))
    }
}
fn codex_login(cfg: &Value, home: &Path) -> Result<(String, String)> {
    let direct = token(cfg)?;
    if !direct.is_empty() {
        return Ok((direct.into(), field(cfg, "accountId")?.into()));
    }
    let path = field(cfg, "authPath")?;
    let dir = field(cfg, "codexHome")?;
    if cfg.get("useLocalLogin").is_some_and(|v| v != true)
        || (path.is_empty() && dir.is_empty() && cfg["useLocalLogin"] != true)
    {
        return Err(Error::Missing(
            "请在服务与账户中授权读取 Codex CLI 登录状态",
        ));
    }
    let path = if !path.is_empty() {
        cli_path(home, path)
    } else if !dir.is_empty() {
        cli_path(home, dir).join("auth.json")
    } else {
        home.join(".codex/auth.json")
    };
    let auth = read_json(&path, 256 * 1024).ok_or(Error::Missing(
        "无法读取 Codex 登录状态，请检查授权和文件位置",
    ))?;
    let t = field(&auth["tokens"], "access_token")?;
    if t.is_empty() {
        return Err(Error::Missing("请使用 ChatGPT 账户登录 Codex 后刷新"));
    }
    Ok((
        t.to_owned(),
        field(&auth["tokens"], "account_id")?.to_owned(),
    ))
}

fn codex_windows(data: &Value) -> Vec<Value> {
    let mut out = vec![];
    let at = Utc::now().timestamp_millis();
    let mut add = |limit: &Value, group: &str| {
        for k in [
            "primary_window",
            "secondary_window",
            "tertiary_window",
            "monthly_window",
            "individual_window",
        ] {
            let w = &limit[k];
            let Some(used) = num(&w["used_percent"]).filter(|v| *v >= 0.) else {
                continue;
            };
            let secs = num(&w["limit_window_seconds"]).filter(|n| *n > 0.);
            let period = match secs.map(|n| n as u64) {
                None => "额度",
                Some(0..=21600) => "5 小时",
                Some(86400) => "每日",
                Some(21601..=691200) => "本周",
                Some(691201..=2764800) => "本月",
                _ => "周期",
            };
            let mut label = if group.is_empty() {
                period.to_owned()
            } else {
                format!("{group} · {period}")
            };
            if out.iter().any(|m: &Value| m["label"] == label) {
                let base = format!("{label} · 额外");
                label = base.clone();
                let mut serial = 2;
                while out.iter().any(|m| m["label"] == label) {
                    label = format!("{base} {serial}");
                    serial += 1;
                }
            }
            if out.len() >= 64 {
                return;
            }
            out.push(percent(
                &label,
                used,
                timestamp(&w["reset_at"]).or_else(|| {
                    let seconds = num(&w["reset_after_seconds"])?;
                    // Never synthesize a reset from the window's nominal length.
                    if seconds <= 0. || seconds > secs.unwrap_or(366. * 86400.) {
                        return None;
                    }
                    let ms = at.checked_add((seconds * 1000.) as i64)?;
                    DateTime::from_timestamp_millis(ms).map(|d| d.timestamp_millis())
                }),
                secs,
                if used >= 99.5 { "已达上限" } else { "" },
            ));
        }
    };
    add(&data["rate_limit"], "");
    add(&data["code_review_rate_limit"], "代码审查");
    let extras = &data["additional_rate_limits"];
    for e in list(extras)
        .iter()
        .chain(extras.as_object().into_iter().flat_map(|v| v.values()))
        .take(64)
    {
        let prefix = ["limit_name", "name", "model", "title", "feature"]
            .iter()
            .map(|k| string(&e[*k]))
            .find(|s| !s.is_empty())
            .unwrap_or("额外");
        add(e.get("rate_limit").unwrap_or(e), &clean(prefix, 40));
    }
    out
}

pub(crate) fn codex(api: &dyn Api, cfg: &Value, home: &Path) -> Result<Value> {
    let (t, account) = codex_login(cfg, home)?;
    let request = |url| {
        Request::get(url)
            .bearer(&t)?
            .header("chatgpt-account-id", &account)
    };
    let data = api.send(request("https://chatgpt.com/backend-api/wham/usage")?)?;
    let mut metrics = codex_windows(&data);
    let credits = &data["credits"];
    if credits["unlimited"] == true {
        metrics.push(text("积分余额", "无限", "unlimited credits"))
    } else if let Some(n) = num(&credits["balance"]).filter(|v| *v > 0.) {
        metrics.push(text("积分余额", &n.round().to_string(), "额度用完后扣减"))
    }
    let reset = api.send(
        request("https://chatgpt.com/backend-api/wham/rate-limit-reset-credits")?
            .header("openai-beta", "codex-1")?
            .timeout(3),
    );
    let stop = matches!(reset, Err(Error::Http(401 | 403 | 429)));
    let mut count = num(&data["rate_limit_reset_credits"]["available_count"]).unwrap_or_default();
    let mut earliest = None;
    if let Ok(v) = reset {
        if v["credits"].is_array() {
            let mut active = 0;
            for entry in list(&v["credits"])
                .iter()
                .filter(|e| e["status"] == "available")
            {
                if !entry["expires_at"].is_null() {
                    let Some(exp) = timestamp(&entry["expires_at"])
                        .filter(|t| *t > Utc::now().timestamp_millis())
                    else {
                        continue;
                    };
                    earliest = Some(earliest.map_or(exp, |old: i64| old.min(exp)));
                }
                active += 1;
            }
            count = if list(&v["credits"]).is_empty() {
                num(&v["available_count"]).unwrap_or_default()
            } else {
                active as f64
            };
        } else if let Some(n) = num(&v["available_count"]) {
            count = n
        }
    }
    if count > 0. {
        let mut note = "可用于重置额度窗口".to_owned();
        if let Some(exp) = earliest {
            note.push_str(&format!(" · 最早 {} 到期", local_date(exp, "%-m/%-d")))
        }
        metrics.push(text("重置券", &count.round().to_string(), &note))
    }
    if metrics.is_empty() {
        return Err(Error::Invalid("用量接口未返回额度窗口"));
    }
    let headline = metrics
        .iter()
        .find(|m| m["label"] == "本周")
        .or_else(|| metrics.iter().find(|m| m["kind"] == "percent"))
        .and_then(|m| num(&m["remainingPercent"]))
        .map(percent_text)
        .unwrap_or_default();
    let limited = data["rate_limit"]["allowed"] == false;
    let mut row = base(
        "codex",
        if limited { "warn" } else { "ok" },
        metrics,
        if limited {
            "请求额度受限"
        } else {
            "Codex 订阅额度"
        },
    );
    row["headline"] = json!(headline);
    row["plan"] = json!(clean(string(&data["plan_type"]), 64));
    row["account"] = json!(clean(string(&data["email"]), 254));
    if stop {
        return Ok(row);
    }
    if let Ok(response) = api
        .send(request("https://chatgpt.com/backend-api/accounts/check/v4-2023-04-27")?.timeout(3))
    {
        let accounts = &response["accounts"];
        let selected = if !account.is_empty() {
            &accounts[&account]
        } else {
            &accounts["default"]
        };
        let entitlement = &selected["entitlement"];
        if entitlement.is_object() {
            for (k, key) in [
                ("expires_at", "subscriptionUntil"),
                ("renews_at", "subscriptionRenewsAt"),
            ] {
                if let Some(s) = entitlement[k]
                    .as_str()
                    .filter(|s| s.len() <= 64 && !s.chars().any(char::is_control))
                {
                    row[key] = json!(s)
                }
            }
            row["subscriptionWillRenew"] =
                json!(selected["last_active_subscription"]["will_renew"].as_bool());
        }
    }
    Ok(row)
}

pub(crate) fn claude(api: &dyn Api, cfg: &Value) -> Result<Value> {
    let t = token(cfg)?;
    if t.is_empty() {
        return Err(Error::Missing("请在服务与账户连接 Claude Code"));
    }
    let body = api.send(
        Request::get("https://api.anthropic.com/api/oauth/usage")
            .bearer(t)?
            .header("anthropic-beta", "oauth-2025-04-20")?,
    )?;
    let mut metrics = vec![];
    for (k, label, seconds) in [
        ("five_hour", "5 小时", 18000.),
        ("seven_day", "本周", 604800.),
        ("seven_day_opus", "本周 Opus", 604800.),
        ("seven_day_sonnet", "本周 Sonnet", 604800.),
        ("seven_day_fable", "本周 Fable", 604800.),
    ] {
        let w = &body[k];
        if let Some(n) = num(&w["utilization"]).filter(|n| *n >= 0.) {
            metrics.push(percent(
                label,
                n,
                timestamp(&w["resets_at"]),
                Some(seconds),
                "",
            ))
        }
    }
    for w in list(&body["limits"]).iter().take(64) {
        if w["kind"] != "weekly_scoped"
            || w["group"] != "weekly"
            || !w["scope"]["surface"].is_null()
        {
            continue;
        }
        let model = clean(string(&w["scope"]["model"]["display_name"]), 40);
        let label = format!("本周 {model}");
        if model.is_empty() || metrics.iter().any(|m| m["label"] == label) {
            continue;
        }
        if let Some(n) = num(&w["percent"]).filter(|n| *n >= 0.) {
            metrics.push(percent(
                &label,
                n,
                timestamp(&w["resets_at"]),
                Some(604800.),
                "",
            ))
        }
    }
    let Some(first) = metrics.first() else {
        return Err(Error::Invalid("Claude 未返回额度窗口"));
    };
    let headline = percent_text(num(&first["remainingPercent"]).unwrap_or_default());
    let mut row = base("claude", "ok", metrics, "Claude 订阅额度");
    row["headline"] = json!(headline);
    row["plan"] = json!(["plan_type", "subscription_type"]
        .iter()
        .filter_map(|k| body[*k].as_str())
        .find(|s| !s.is_empty())
        .map(|s| clean(s, 64)));
    Ok(row)
}

fn meter(w: &Value, label: &str) -> Option<Value> {
    let used = num(pick(
        w,
        &[
            "percent",
            "usedPercent",
            "used_percent",
            "usagePercent",
            "usage_percent",
        ],
    ))
    .or_else(|| {
        let used = num(pick(w, &["used", "usage", "consumed"]))?;
        let limit = num(pick(w, &["limit", "total", "quota", "max"])).filter(|n| *n > 0.)?;
        Some(100. * used / limit)
    })
    .filter(|n| n.is_finite() && *n >= 0.)?;
    let reset = timestamp(pick(
        w,
        &[
            "reset_at",
            "resets_at",
            "resetAt",
            "resetsAt",
            "next_reset_at",
            "period_end",
        ],
    ));
    Some(percent(label, used, reset, None, ""))
}
fn scan(v: &Value, key: &str, depth: u8, out: &mut Vec<Value>) {
    if depth > 5 || out.len() >= 4 {
        return;
    }
    if let Some(obj) = v.as_object() {
        let lower = key.to_ascii_lowercase();
        let matches = |parts: &[&str]| parts.iter().any(|s| lower.contains(s));
        let label = if matches(&["five", "5h", "rolling", "session"]) {
            "5 小时".into()
        } else if matches(&["daily", "24h", "oneday"]) {
            "每日".into()
        } else if matches(&["week", "7d"]) {
            "本周".into()
        } else if matches(&["month", "30d"]) {
            "本月".into()
        } else {
            format!("额度{}", out.len() + 1)
        };
        if let Some(m) = meter(v, &label) {
            out.push(m)
        }
        for (k, item) in obj {
            if item.is_object() || item.is_array() {
                let next = if k.len() < 80 {
                    format!("{key}.{k}")
                } else {
                    key.to_owned()
                };
                scan(item, &next, depth + 1, out);
            }
        }
    } else if let Some(items) = v.as_array() {
        for item in items {
            scan(item, key, depth + 1, out)
        }
    }
}
fn windows(v: &Value) -> Vec<Value> {
    let mut out = vec![];
    for (key, label) in [
        ("rolling", "5 小时"),
        ("daily", "每日"),
        ("weekly", "本周"),
        ("monthly", "本月"),
    ] {
        if let Some(m) = meter(&v["usage"][key], label) {
            out.push(m)
        }
    }
    if out.is_empty() {
        scan(v, "", 0, &mut out)
    }
    out
}

pub(crate) fn opencode(api: &dyn Api, cfg: &Value) -> Result<Value> {
    let key = field(cfg, "apiKey")?;
    let mode = field(cfg, "mode")?;
    if !mode.is_empty() && !mode.eq_ignore_ascii_case("go") && !mode.eq_ignore_ascii_case("zen") {
        return Err(Error::Invalid("请确认 OpenCode 额度来源"));
    }
    let go = !key.is_empty() && !mode.eq_ignore_ascii_case("zen");
    let mut metrics = vec![];
    let mut account = String::new();
    let mut wallet = None;
    if go {
        // Go documents 401 for an invalid key and 403 for missing coverage.
        // Do not retry via Console or present a coverage issue as an expired login.
        let data = api
            .send(Request::get("https://opencode.ai/inference/go/v1/usage").bearer(key)?)
            .map_err(|error| match error {
                Error::Http(401) => Error::Invalid("Go 密钥无效，请在账户管理中更新"),
                Error::Http(403) => Error::Invalid("Go 额度访问受限，请核对订阅和工作区"),
                other => other,
            })?;
        metrics = windows(&data);
        if metrics.is_empty() {
            let mut row = base("opencode", "warn", vec![], "已连接，服务未返回额度窗口");
            row["headline"] = json!("已连接");
            row["error"] = json!("usage 响应格式未识别");
            return Ok(row);
        }
    } else {
        let cookie = field(cfg, "cookie")?;
        if mode.eq_ignore_ascii_case("go") || cookie.is_empty() {
            return Err(Error::Missing("请配置 Go API Key 或 Console Cookie"));
        }
        let cookie = if cookie.contains('=') {
            cookie.to_owned()
        } else {
            format!("__Host-console_session={cookie}")
        };
        let request = |url| Request::get(url).header("cookie", &cookie);
        account = field(cfg, "workspaceId")?.to_owned();
        if account.is_empty() {
            let found = api.send(request("https://opencode.ai/console/api/orgs")?)?;
            let items = if found.is_array() {
                list(&found)
            } else {
                list(&found["data"])
            };
            if items.len() != 1 {
                return Err(Error::Missing("请指定 OpenCode 工作区 ID"));
            }
            account = string(pick(&items[0], &["id", "orgId"])).to_owned();
        }
        if account.is_empty() {
            return Err(Error::Missing("请填写 OpenCode 工作区 ID"));
        }
        let billing = api.send(
            request("https://opencode.ai/console/api/billing/status")?
                .header("x-org-id", &account)?,
        );
        if let Ok(v) = &billing {
            if let Some(micro) =
                num(&v["balanceMicroCents"]).or_else(|| num(&v["data"]["balanceMicroCents"]))
            {
                let amount = micro / 1e8;
                wallet = Some(amount);
                metrics.push(credit(
                    "Zen 余额",
                    amount,
                    "USD",
                    &format!("可用额度 {}", money(amount, "USD")),
                ))
            }
        } else if let Err(e @ Error::Http(401 | 403 | 429)) = billing {
            return Err(e);
        }
        let go = api.send(
            request("https://opencode.ai/console/api/go/status")?.header("x-org-id", &account)?,
        );
        if let Ok(data) = &go {
            metrics.extend(windows(data))
        }
        if metrics.is_empty() {
            billing?;
            go?;
            return Err(Error::Invalid("Console 未返回余额或额度"));
        }
    }
    let first = metrics
        .iter()
        .find(|m| m["kind"] == "percent")
        .unwrap_or(&metrics[0]);
    let headline = num(&first["remainingPercent"])
        .map(percent_text)
        .unwrap_or_else(|| string(&first["headlineValue"]).to_owned());
    let mut row = base(
        "opencode",
        "ok",
        metrics,
        if go {
            "OpenCode Go 订阅额度"
        } else {
            "OpenCode Console（Cookie）"
        },
    );
    row["headline"] = json!(headline);
    if !account.is_empty() {
        row["account"] = json!(account)
    }
    if let Some(amount) = wallet {
        row["balance"] = json!(amount)
    }
    Ok(row)
}
