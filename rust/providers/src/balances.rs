use crate::{
    field,
    http::{Api, Request},
    list,
    metrics::*,
    now, string, token, Error, Result,
};
use chrono::Utc;
use serde_json::{json, Value};

pub(crate) fn deepseek(api: &dyn Api, cfg: &Value) -> Result<Value> {
    let key = field(cfg, "apiKey")?;
    if key.is_empty() {
        return Err(Error::Missing("请填写 DeepSeek API Key"));
    }
    let body = api.send(Request::get("https://api.deepseek.com/user/balance").bearer(key)?)?;
    let infos = list(&body["balance_infos"]);
    let info = infos
        .first()
        .filter(|v| v.is_object())
        .ok_or(Error::Invalid("余额接口未返回账户明细"))?;
    let read_unit = |info: &Value| {
        let code = string(&info["currency"]).to_ascii_uppercase();
        (code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())).then_some(code)
    };
    let currency = if info["currency"].is_null() {
        String::new()
    } else {
        read_unit(info).ok_or(Error::Invalid("余额接口返回的币种无效"))?
    };
    let total = num(&info["total_balance"]);
    let detail = [("granted_balance", "赠金"), ("topped_up_balance", "充值")]
        .into_iter()
        .filter_map(|(key, label)| {
            num(&info[key]).map(|n| format!("{label} {}", money(n, &currency)))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let metric = if let Some(n) = total {
        if currency.is_empty() {
            text("余额", &money(n, ""), "服务未返回币种")
        } else {
            credit("余额", n, &currency, &detail)
        }
    } else {
        text(
            "余额",
            "未返回总额",
            if detail.is_empty() {
                "接口未返回余额总额"
            } else {
                &detail
            },
        )
    };
    let unavailable = body["is_available"] == false;
    let status = if unavailable || currency.is_empty() || total.is_none_or(|n| n <= 0.) {
        "warn"
    } else {
        "ok"
    };
    let note = if unavailable {
        "余额不足，API 不可用"
    } else if currency.is_empty() {
        "接口未返回币种，未计入消费"
    } else if total.is_none() {
        "接口未返回余额总额"
    } else {
        "API 余额（按量计费）"
    };
    // The primary wallet and its currency comprise one accounting identity.
    // Show other currencies as separate text, never as an additional credit or summed total.
    let mut metrics = vec![metric];
    for other in infos.iter().skip(1).take(7) {
        if let (Some(unit), Some(n)) = (read_unit(other), num(&other["total_balance"])) {
            metrics.push(text(&format!("{unit} 余额"), &money(n, &unit), ""));
        }
    }
    let mut row = base("deepseek", status, metrics, note);
    row["headline"] = json!(total.map(|n| money(n, &currency)).unwrap_or_default());
    if let Some(n) = total.filter(|_| !currency.is_empty()) {
        row["balance"] = json!(n)
    }
    Ok(row)
}

pub(crate) fn trae_request(cfg: &Value, cn: &'static str, global: &'static str) -> Result<Request> {
    let t = token(cfg)?;
    if t.is_empty() {
        return Err(Error::Missing("请在服务与账户连接 Trae"));
    }
    let url = match field(cfg, "edition")? {
        "" | "cn" | "solo" => cn,
        "sg" | "solo-sg" => global,
        _ => return Err(Error::Invalid("请确认 Trae 版本")),
    };
    Request::get(url).header("authorization", &format!("Cloud-IDE-JWT {t}"))
}
pub(crate) fn trae_status(cfg: &Value) -> Result<Request> {
    trae_request(
        cfg,
        "https://api.trae.cn/trae/api/v2/ug/checkin_credits/status",
        "https://api.trae.ai/trae/api/v2/ug/checkin_credits/status",
    )
}
pub(crate) fn trae(api: &dyn Api, cfg: &Value) -> Result<Value> {
    let req = trae_request(
        cfg,
        "https://api.trae.cn/trae/api/v2/pay/ide_user_ent_usage",
        "https://api.trae.ai/trae/api/v2/pay/ide_user_ent_usage",
    )?;
    let body = api.send(req.post(json!({"require_usage":true,"req_source":1})))?;
    let packs = list(&body["user_entitlement_pack_list"]);
    if packs.is_empty() {
        return Err(Error::Invalid("Trae 未返回套餐"));
    }
    let mut metrics = vec![];
    let mut plan = vec![];
    let mut soonest = None;
    for pack in packs.iter().take(64) {
        let desc = clean(string(&pack["display_desc"]), 64);
        if !desc.is_empty() {
            plan.push(desc)
        }
        let info = &pack["entitlement_base_info"];
        if let Some(t) = timestamp(&info["end_time"]) {
            soonest = Some(soonest.map_or(t, |old: i64| old.min(t)))
        }
        for (label, limit_key, used_key) in [
            (
                "快速请求",
                "premium_model_fast_request_limit",
                "premium_model_fast_request_usage",
            ),
            (
                "慢速请求",
                "premium_model_slow_request_limit",
                "premium_model_slow_request_usage",
            ),
            ("基础用量", "basic_usage_limit", "basic_usage_amount"),
        ] {
            let Some(limit) = num(&info["quota"][limit_key]).filter(|&v| v > 0.) else {
                continue;
            };
            let Some(used) = num(&pack["usage"][used_key]).filter(|&v| v >= 0.) else {
                continue;
            };
            let note = format!("剩余 {} / {limit} 次", (limit - used).max(0.));
            metrics.push(percent(label, used / limit * 100., None, None, &note))
        }
    }
    let plan = plan.join(" / ");
    let total = num(&body["usage_summary"]["total_amount"]).filter(|&n| n > 0.);
    let consumed = num(&body["usage_summary"]["consumed_amount"]).filter(|&n| n >= 0.);
    let mut status = "ok";
    let mut detail = if plan.is_empty() {
        "Trae 套餐额度".into()
    } else {
        plan.clone()
    };
    let mut headline = metrics
        .first()
        .and_then(|m| num(&m["remainingPercent"]))
        .map(percent_text)
        .unwrap_or_default();
    if let Some((total, used)) = total.zip(consumed) {
        let remaining = round2((total - used).max(0.));
        if metrics.is_empty() {
            headline = remaining.to_string();
            detail = "积分余额".into()
        }
        metrics.push(credit(
            "积分",
            remaining,
            "",
            &format!("已用 {} / {}", round2(used), round2(total)),
        ))
    }
    if metrics.is_empty() {
        // Only fetch optional sign-in credits when quota did not include its own balance.
        let extra = api
            .send(trae_status(cfg)?.timeout(3))
            .ok()
            .unwrap_or_default();
        let expiry = soonest
            .map(|t| format!(" · {} 到期", local_date(t, "%Y-%m-%d")))
            .unwrap_or_default();
        if let Some(points) = num(&extra["credits"]) {
            let bonus = num(&extra["extra_credits"])
                .filter(|n| *n > 0.)
                .map(|n| format!(" · 额外 +{n}"))
                .unwrap_or_default();
            metrics.push(credit(
                "积分",
                points,
                "",
                &format!("签到积分{bonus}{expiry}"),
            ));
            headline = points.to_string();
            detail = "积分余额".into();
        } else {
            status = "warn";
            headline = if plan.is_empty() {
                "免费".into()
            } else {
                plan
            };
            detail = format!("免费版{expiry}");
            metrics.push(text("积分", "未返回积分", &detail));
        }
    }
    let mut row = base("trae", status, metrics, &detail);
    row["account"] = json!(field(cfg, "userId")?);
    row["headline"] = json!(headline);
    if let Some(n) = consumed {
        row["consumed"] = json!(n)
    }
    Ok(row)
}

pub(crate) fn workbuddy(api: &dyn Api, cfg: &Value) -> Result<Value> {
    let uid = field(cfg, "uid")?;
    let token = token(cfg)?;
    let cookie = field(cfg, "cookie")?;
    let mut req = Request::get("https://www.workbuddy.cn/billing/meter/get-user-resource-summary")
        .header("x-user-id", uid)?
        .header("x-client-platform", "web")?
        .header("origin", "https://www.workbuddy.cn")?
        .header("referer", "https://www.workbuddy.cn/profile/plans-usage")?;
    if !token.is_empty() {
        req = req.bearer(token)?
    } else if !cookie.is_empty() {
        req = req.header("cookie", cookie)?
    } else {
        return Err(Error::Missing("请在服务与账户连接 WorkBuddy"));
    }
    let body = api.send(req.post(json!({})))?;
    if body["code"] == 10085 {
        return Err(Error::Http(401));
    }
    if !body["code"].is_null() && body["code"] != 0 {
        return Err(Error::Invalid("WorkBuddy 无法获取套餐，请检查账户"));
    }
    let packages = [
        "/data/Packages",
        "/data/data/Packages",
        "/data/packages",
        "/data/data/packages",
    ]
    .iter()
    .find_map(|p| body.pointer(p).and_then(Value::as_array))
    .filter(|v| !v.is_empty())
    .ok_or(Error::Invalid("积分接口未返回套餐明细"))?;
    let mut remaining = 0.;
    let mut total = Some(0.);
    let mut current_package = false;
    let mut soonest = None;
    let now = Utc::now().timestamp_millis();
    for p in packages {
        let exp = timestamp(pick(p, &["ExpireTime", "expireTime", "ExpiredTime"]));
        if exp.is_some_and(|e| e <= now) {
            continue;
        }
        current_package = true;
        let n = num(pick(
            p,
            &[
                "CycleCapacityRemainPrecise",
                "CycleCapacityRemain",
                "CycleRemainCapacity",
                "CapacityRemainPrecise",
                "CapacityRemain",
            ],
        ))
        .filter(|n| *n >= 0.)
        .ok_or(Error::Invalid("套餐未返回有效剩余积分"))?;
        let capacity = num(pick(
            p,
            &[
                "CycleCapacitySizePrecise",
                "CycleCapacitySize",
                "CycleTotalCapacity",
                "CapacitySizePrecise",
                "CapacitySize",
            ],
        ));
        total = total.zip(capacity.filter(|v| *v >= n)).map(|(a, b)| a + b);
        remaining += n;
        if let Some(t) = exp.filter(|_| n > 0.) {
            soonest = Some(soonest.map_or(t, |old: i64| old.min(t)))
        }
    }
    // A list containing expired packages only has no current consumption
    // baseline. A synthetic zero can turn a later renewal into a false spike.
    let total = total.filter(|_| current_package);
    let note = [
        total.map(|n| format!("共 {}", n.round())),
        soonest.map(|t| format!("最近到期 {}", local_date(t, "%Y-%m-%d"))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let metric = credit("剩余积分", remaining.floor(), "", &note);
    let mut row = base(
        "workbuddy",
        if remaining > 0. { "ok" } else { "warn" },
        vec![metric],
        "WorkBuddy 积分",
    );
    row["account"] = json!(uid);
    row["headline"] = json!(remaining.floor().to_string());
    row["balance"] = json!(remaining);
    if let Some(end) = soonest {
        row["packageExpiresAt"] = json!(end);
    }
    if let Some(total) = total {
        row["consumed"] = json!(total - remaining)
    }
    Ok(row)
}

pub(crate) fn doubao_cookie(cfg: &Value) -> Result<&str> {
    let raw = field(cfg, "cookie")?;
    let raw = if raw
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("cookie:"))
    {
        raw[7..].trim()
    } else {
        raw
    };
    if raw.is_empty() {
        return Err(Error::Missing(
            "请在服务与账户连接豆包，或授权读取客户端额度",
        ));
    }
    Ok(raw)
}
fn amount(v: &Value) -> Option<f64> {
    if v.is_number() {
        return num(v);
    }
    let raw = v.as_str()?.trim();
    let text = raw.strip_prefix(['-', '+']).unwrap_or(raw);
    let integer = if let Some((int, decimal)) = text.split_once('.') {
        if decimal.is_empty() || !decimal.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        int
    } else {
        text
    };
    let grouped = integer.contains(',');
    for (i, part) in integer.split(',').enumerate() {
        if part.is_empty()
            || !part.bytes().all(|c| c.is_ascii_digit())
            || (grouped && (part.len() > 3 || (i > 0 && part.len() != 3)))
        {
            return None;
        }
    }
    num(&Value::String(raw.replace(',', "")))
}
pub(crate) fn doubao(api: &dyn Api, cfg: &Value) -> Result<Value> {
    let (n, note) = if field(cfg, "cookie")?.is_empty() {
        let n = cfg["clientBalance"]
            .as_f64()
            .filter(|n| *n >= 0. && n.fract() == 0. && *n < 9_007_199_254_740_992.)
            .ok_or(Error::Missing(
                "请在服务与账户连接豆包，或授权读取客户端额度",
            ))?;
        (n, String::new())
    } else {
        let req=Request::get("https://www.doubao.com/alice/commerce/sale/subscription/quota_balance/detail/?aid=582478&language=zh&device_platform=web")
            .header("cookie",doubao_cookie(cfg)?)?.header("origin","https://www.doubao.com")?
            .header("referer","https://www.doubao.com/pc/agent-explore")?.post(json!({}));
        let body = api.send(req)?;
        if body["code"] != 0 && body["code"] != "0" {
            return Err(Error::Invalid("豆包可用额度暂时不可用，请检查登录状态"));
        }
        let n = amount(&body["data"]["total_remaining_amount"])
            .ok_or(Error::Invalid("豆包未返回可用额度"))?;
        let parts = list(&body["data"]["summaries"])
            .iter()
            .take(8)
            .filter_map(|v| {
                let title = clean(string(&v["title"]), 24);
                let n = amount(&v["remaining_amount"])?;
                (!title.is_empty()).then(|| format!("{title} {}", n.round()))
            })
            .collect::<Vec<_>>();
        (
            n,
            if parts.is_empty() {
                "订阅额度".to_owned()
            } else {
                parts.join(" · ")
            },
        )
    };
    let mut row = base(
        "doubao",
        if n < 0. { "warn" } else { "ok" },
        vec![credit("可用额度", n, "", &note)],
        &note,
    );
    row["balance"] = json!(n);
    row["sampledAt"] = json!(now());
    Ok(row)
}
