//! The scheduler owns the persistent lock. Requests here never retry a claim.
use crate::{
    balances::{doubao_cookie, trae_request, trae_status},
    field,
    http::{Api, Request},
    list,
    metrics::num,
    now, token, Error, Result,
};
use chrono::{DateTime, FixedOffset, NaiveDate, Timelike, Utc};
use serde_json::{json, Value};
use std::time::Duration;

fn result(id: &str, status: &str, message: &str) -> Value {
    json!({"provider":id,"status":status,"message":message})
}
fn outcome(id: &str, status: &str, points: Option<f64>, streak: &Value) -> Value {
    let mut row = result(
        id,
        status,
        if status == "ok" {
            "签到成功"
        } else {
            "今日已签到"
        },
    );
    if let Some(points) = points.filter(|v| *v >= 0.) {
        row["points"] = json!(points)
    }
    if let Some(n) = num(streak).filter(|n| *n >= 0. && n.fract() == 0.) {
        row["streak"] = json!(n as i64)
    }
    row
}
fn ensure_success(body: &Value) -> Result<()> {
    if !body.is_object() || body.get("code").is_some_and(|v| v != 0) {
        Err(Error::Invalid("未能确认签到状态，未发起领取"))
    } else {
        Ok(())
    }
}
const UNCLEAR: Error = Error::Invalid("未能确认签到状态，未发起领取");
const UNCONFIRMED: Error = Error::Invalid("未确认到账，请在官方客户端核对");

fn trae(api: &dyn Api, cfg: &Value, guard: &dyn Fn(&str) -> bool) -> Result<Value> {
    let id = "trae";
    let device = field(cfg, "deviceId")?;
    if device.is_empty() {
        return Err(Error::Missing("请先配置 Trae 已注册设备"));
    }
    let call = |req: Request| {
        api.send(
            req.header("x-device-id", device)?
                .post(json!({"req_source":1})),
        )
    };
    let status = call(trae_status(cfg)?)?;
    ensure_success(&status)?;
    let states = ["checked_in", "did_checked_in"]
        .iter()
        .filter_map(|k| status.get(*k))
        .collect::<Vec<_>>();
    if states.iter().any(|v| **v == true) {
        // The status balance is not a receipt for today's reward.
        return Ok(outcome(id, "already", None, &Value::Null));
    }
    if status["enable"] == false {
        return Ok(result(id, "inactive", "当前未开放签到"));
    }
    if states.is_empty()
        || states.iter().any(|v| **v != false)
        || status.get("enable").is_some_and(|v| v != true)
    {
        return Err(UNCLEAR);
    }
    let req = trae_request(
        cfg,
        "https://api.trae.cn/trae/api/v2/ug/checkin_credits/claim",
        "https://api.trae.ai/trae/api/v2/ug/checkin_credits/claim",
    )?;
    if !guard(id) {
        return Ok(result(id, "skipped", "签到设置已变更"));
    }
    let response = call(req).map_err(|_| UNCONFIRMED)?;
    match response["code"].as_i64() {
        Some(9095) => Ok(outcome(id, "already", None, &Value::Null)),
        Some(9074) => Err(Error::Invalid("设备未注册，请检查 Trae 设备配置")),
        Some(0) => Ok(outcome(
            id,
            "ok",
            num(&response["data"]["points"]),
            &Value::Null,
        )),
        _ => Err(UNCONFIRMED),
    }
}
fn workbuddy(api: &dyn Api, cfg: &Value, guard: &dyn Fn(&str) -> bool) -> Result<Value> {
    let id = "workbuddy";
    let t = token(cfg)?;
    if t.is_empty() {
        return Err(Error::Missing("请在服务与账户配置 WorkBuddy 登录凭证"));
    }
    let call = |url| {
        api.send(
            Request::get(url)
                .bearer(t)?
                .header("origin", "https://www.codebuddy.cn")?
                .header("referer", "https://www.codebuddy.cn/")?
                .post(json!({})),
        )
    };
    let status = call("https://www.codebuddy.cn/v2/billing/meter/checkin-activity-status")?;
    ensure_success(&status)?;
    let info = &status["data"];
    if info["today_checked_in"] == true {
        return Ok(outcome(
            id,
            "already",
            num(&info["today_credit"]),
            &info["streak_days"],
        ));
    }
    if info["active"] == false {
        return Ok(result(id, "inactive", "当前未开放签到活动"));
    }
    if info["today_checked_in"] != false || info.get("active").is_some_and(|v| v != true) {
        return Err(UNCLEAR);
    }
    if !guard(id) {
        return Ok(result(id, "skipped", "签到设置已变更"));
    }
    let response =
        call("https://www.codebuddy.cn/v2/billing/meter/daily-checkin").map_err(|_| UNCONFIRMED)?;
    let data = &response["data"];
    match response["code"].as_i64() {
        Some(10001) => Ok(outcome(id, "already", None, &Value::Null)),
        Some(0) => Ok(outcome(
            id,
            "ok",
            num(&data["today_credit"]),
            &data["streak_days"],
        )),
        _ => Err(UNCONFIRMED),
    }
}

fn reserved(cfg: &Value, now: DateTime<Utc>) -> bool {
    let day = now.with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap());
    let checkin = &cfg["checkin"];
    let pref = &checkin["doubao"];
    let provider = &cfg["providers"]["doubao"];
    let date = day.date_naive();
    let hour = checkin.get("hour").map_or(Some(9), Value::as_u64);
    let revision = |v: &Value, key: &str| v.get(key).is_none_or(Value::is_string);
    pref["enabled"] == true
        && pref["state"] == "pending"
        && provider["enabled"] != false
        && provider.get("enabled").is_none_or(Value::is_boolean)
        && revision(pref, "revision")
        && revision(provider, "quotaRevision")
        && pref["revision"].as_str().unwrap_or("")
            == provider["quotaRevision"].as_str().unwrap_or("")
        && hour.is_some_and(|h| h <= day.hour() as u64)
        && pref["date"] == date.to_string()
        && pref["start"].as_str().is_some_and(|s| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok_and(|d| d <= date && s == d.to_string())
        })
        && doubao_cookie(provider).is_ok()
}
fn signed(v: &Value) -> Option<bool> {
    if v["code"] != 0 {
        return None;
    }
    let mut items = list(&v["data"]["tasks"])
        .iter()
        .filter(|task| task["task_kind"] == "daily_signin");
    let item = items.next()?;
    if items.next().is_some() {
        return None;
    }
    match (
        item["daily_checkin"]["checked_in_today"].as_bool(),
        item["task_status"].as_i64(),
    ) {
        (Some(true), Some(3)) => Some(true),
        (Some(false), Some(1 | 2)) => Some(false),
        _ => None,
    }
}
fn doubao(
    api: &dyn Api,
    cfg: &Value,
    guard: &dyn Fn(&str) -> bool,
    pause: impl FnOnce(),
) -> &'static str {
    if !reserved(cfg, Utc::now()) {
        return "skipped";
    }
    let Ok(cookie) = doubao_cookie(&cfg["providers"]["doubao"]) else {
        return "skipped";
    };
    let send = |url, body| {
        api.send(
            Request::get(url)
                .timeout(12)
                .header("cookie", cookie)?
                .post(body),
        )
    };
    let group = "pc_incentive_task_mvp_v3";
    let read = || {
        send(
            "https://www.doubao.com/alice/ug/campaign/v3/detail/?aid=497858&language=zh",
            json!({"campaign_group_code":group}),
        )
        .ok()
        .and_then(|v| signed(&v))
    };
    match read() {
        Some(true) => return "already",
        Some(false) if reserved(cfg, Utc::now()) && guard("doubao") => {}
        _ => return "skipped",
    }
    let response = send(
        "https://www.doubao.com/alice/ug/campaign/landing/checkin?aid=497858&language=zh",
        json!({"scene":group}),
    );
    let rejected = response.is_ok_and(|v| v["code"].as_i64().is_some_and(|code| code != 0));
    pause();
    if read() == Some(true) {
        "confirmed"
    } else if rejected {
        "rejected"
    } else {
        "unconfirmed"
    }
}
pub(crate) fn run(
    api: &dyn Api,
    config: &Value,
    only: &[String],
    guard: &dyn Fn(&str) -> bool,
) -> Result<Value, String> {
    if !config.is_object() {
        return Err("签到配置无效".to_owned());
    }
    let mut results = vec![];
    for id in ["trae", "workbuddy", "doubao"] {
        if (id == "doubao" || !only.is_empty()) && !only.iter().any(|s| s == id) {
            continue;
        }
        let cfg = &config["providers"][id];
        if cfg.get("enabled").is_some_and(|v| v != true) {
            results.push(result(id, "skipped", "服务已停用"));
            continue;
        }
        if !aqb_services::account_mirror_matches(id, cfg) {
            results.push(result(id, "failed", crate::MISMATCH));
            continue;
        }
        let row = match id {
            "trae" | "workbuddy" if aqb_services::installed_client(id, cfg) => {
                crate::client::checkin(config, id, guard)
            }
            "trae" => trae(api, cfg, guard),
            "workbuddy" => workbuddy(api, cfg, guard),
            _ => {
                let state = doubao(api, config, guard, || {
                    std::thread::sleep(Duration::from_secs(2))
                });
                let (status, message) = match state {
                    "confirmed" => ("ok", "已回查，今日已签到"),
                    "already" => ("already", "今日已签到"),
                    "rejected" => ("failed", "服务拒绝领取，今天不再重试"),
                    "unconfirmed" => ("failed", "未确认到账，今天不再重试"),
                    _ => ("skipped", "未满足签到条件，未发起领取"),
                };
                let mut row = result(id, status, message);
                row["state"] = json!(state);
                Ok(row)
            }
        };
        results.push(row.unwrap_or_else(|e| result(id, "failed", &e.message())));
    }
    Ok(json!({"schema":1,"updatedAt":now(),"results":results}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Fixture;
    fn reservation(t: DateTime<Utc>) -> Value {
        let d = t
            .with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
            .date_naive()
            .to_string();
        json!({"providers":{"doubao":{"cookie":"fixture-secret","quotaRevision":"a"}},
            "checkin":{"hour":0,"doubao":{"enabled":true,"start":d,"date":d,"revision":"a","state":"pending"}}})
    }
    fn task(signed: bool) -> Value {
        json!({"code":0,"data":{"tasks":[{"task_kind":"daily_signin","task_status":if signed{3}else{1},
            "daily_checkin":{"checked_in_today":signed}}]}})
    }
    #[test]
    fn only_valid_beijing_reservation_is_eligible() {
        let t = DateTime::parse_from_rfc3339("2026-12-30T01:00:00Z")
            .unwrap()
            .to_utc();
        let mut cfg = reservation(t);
        cfg["checkin"]["hour"] = json!(9);
        assert!(reserved(&cfg, t));
        assert!(!reserved(&cfg, t - chrono::Duration::milliseconds(1)));
        assert!(!reserved(&cfg, t + chrono::Duration::days(1)));
        for (k, v) in [
            ("enabled", json!("true")),
            ("revision", json!("old")),
            ("start", json!("2026-12-31")),
            ("date", json!("2026-12-31")),
            ("start", json!("2026-02-29")),
            ("state", json!("confirmed")),
        ] {
            let mut local = cfg.clone();
            local["checkin"]["doubao"][k] = v;
            assert!(!reserved(&local, t));
        }
        for h in [json!(-1), json!(24), json!("9"), json!(5.1)] {
            let mut local = cfg.clone();
            local["checkin"]["hour"] = h;
            assert!(!reserved(&local, t))
        }
        for cookie in ["", "   ", "x\ny", "x\0b"] {
            cfg["providers"]["doubao"]["cookie"] = json!(cookie);
            assert!(!reserved(&cfg, t))
        }
    }
    #[test]
    fn no_claim_on_ambiguous_signin_or_guard_failure() {
        let cfg = reservation(Utc::now());
        let mut multiple = task(false);
        let duplicate = multiple["data"]["tasks"][0].clone();
        multiple["data"]["tasks"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        let mut inconsistent = task(false);
        inconsistent["data"]["tasks"][0]["task_status"] = json!(3);
        for response in [
            Err(Error::Network),
            Ok(Value::Null),
            Ok(multiple),
            Ok(inconsistent),
            Ok(json!({"code":0})),
            Ok(task(false)),
        ] {
            let api = Fixture::new([response]);
            assert_eq!(doubao(&api, &cfg, &|_| false, || panic!()), "skipped");
            assert_eq!(api.calls.borrow().len(), 1);
        }
        let api = Fixture::one(task(true));
        assert_eq!(doubao(&api, &cfg, &|_| panic!(), || panic!()), "already");
        let api = Fixture::new([]);
        let r = run(&api, &cfg, &[], &|_| panic!()).unwrap();
        assert_eq!(list(&r["results"]).len(), 2);
        assert!(!r.to_string().contains("doubao"));
    }
    #[test]
    fn one_claim_readback_only_even_after_timeout() {
        let cfg = reservation(Utc::now());
        for (claim, after, expected) in [
            (Err(Error::Timeout), Ok(task(true)), "confirmed"),
            (Err(Error::Timeout), Err(Error::Timeout), "unconfirmed"),
            (Ok(json!({"code":0})), Ok(task(false)), "unconfirmed"),
            (Ok(json!({"code":8})), Ok(task(false)), "rejected"),
        ] {
            let api = Fixture::new([Ok(task(false)), claim, after]);
            assert_eq!(doubao(&api, &cfg, &|id| id == "doubao", || {}), expected);
            let calls = api.calls.borrow();
            assert_eq!(calls.len(), 3);
            assert_eq!(calls[0].url, calls[2].url);
            assert!(calls[1].url.contains("landing/checkin"));
            for req in calls.iter() {
                assert!(!req.url.contains("device_id"));
                assert!(req.headers.contains_key("cookie"));
                assert!(!req.headers.contains_key("x-device-id"));
            }
        }
    }
    #[test]
    fn trae_and_workbuddy_report_contract_and_no_retries() {
        let cfg = json!({"providers":{"trae":{"token":"fixture-secret","deviceId":"demo"},"workbuddy":{"token":"fixture-secret"}}});
        let trae = json!({"code":0,"checked_in":false,"enable":true});
        let wb = json!({"code":0,"data":{"today_checked_in":false,"active":true}});
        let api = Fixture::new([
            Ok(trae.clone()),
            Ok(json!({"code":0,"data":{"points":12}})),
            Ok(wb.clone()),
            Ok(json!({"code":0,"data":{"today_credit":8,"streak_days":4}})),
        ]);
        let result = run(&api, &cfg, &[], &|_| true).unwrap();
        assert_eq!(result["results"][0]["points"], 12.);
        assert_eq!(result["results"][1]["provider"], "workbuddy");
        assert_eq!(result["results"][1]["points"], 8.);
        assert_eq!(result["results"][1]["streak"], 4);
        assert!(!result.to_string().contains("fixture-secret"));
        let api = Fixture::one(json!({"code":0,"checked_in":true,"credits":2600}));
        let signed = run(&api, &cfg, &["trae".into()], &|_| panic!()).unwrap();
        assert_eq!(signed["results"][0]["status"], "already");
        assert!(signed["results"][0]["points"].is_null());
        let api = Fixture::new([
            Ok(json!({"code":0,"checked_in":false,"credits":2600})),
            Ok(json!({"code":0})),
            Ok(
                json!({"code":0,"data":{"today_checked_in":false,"daily_credit":30,"streak_days":4}}),
            ),
            Ok(json!({"code":0})),
        ]);
        let result = run(&api, &cfg, &[], &|_| true).unwrap();
        assert_eq!(api.calls.borrow().len(), 4);
        for i in [0, 1] {
            assert_eq!(result["results"][i]["status"], "ok");
            assert!(result["results"][i]["points"].is_null());
            assert!(result["results"][i]["streak"].is_null());
        }
        for (id, ready) in [("trae", trae), ("workbuddy", wb)] {
            for data in [
                json!({}),
                json!({"code":401,"message":"fixture-secret"}),
                json!({"checked_in":null,"data":{"today_checked_in":"false"}}),
            ] {
                let api = Fixture::one(data);
                let r = run(&api, &cfg, &[id.into()], &|_| panic!()).unwrap();
                assert_eq!(r["results"][0]["status"], "failed");
                assert!(!r.to_string().contains("fixture-secret"));
            }
            let api = Fixture::one(ready.clone());
            let r = run(&api, &cfg, &[id.into()], &|_| false).unwrap();
            assert_eq!(r["results"][0]["status"], "skipped");
            let api = Fixture::new([Ok(ready), Err(Error::Timeout)]);
            let r = run(&api, &cfg, &[id.into(), id.into()], &|_| true).unwrap();
            assert_eq!(r["results"][0]["status"], "failed");
            assert_eq!(api.calls.borrow().len(), 2);
        }
    }
}
