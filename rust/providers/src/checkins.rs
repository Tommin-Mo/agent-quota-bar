//! The scheduler owns the persistent lock. Requests here never retry a claim.
use crate::{
    balances::{trae_request, trae_status},
    field,
    http::{Api, Request},
    metrics::num,
    now, token, Error, Result,
};
use serde_json::{json, Value};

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

pub(crate) fn run(
    api: &dyn Api,
    config: &Value,
    only: &[String],
    guard: &dyn Fn(&str) -> bool,
) -> Result<Value, String> {
    if !config.is_object() {
        return Err("签到配置无效".to_owned());
    }
    if only
        .iter()
        .any(|id| !aqb_services::CHECKIN_PROVIDERS.contains(&id.as_str()))
    {
        return Err("签到服务范围无效".into());
    }
    let mut results = vec![];
    for id in aqb_services::CHECKIN_PROVIDERS {
        if !only.is_empty() && !only.iter().any(|s| s == id) {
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
            _ if aqb_services::installed_client(id, cfg) => {
                crate::client::checkin(config, id, guard)
            }
            "trae" => trae(api, cfg, guard),
            "workbuddy" => workbuddy(api, cfg, guard),
            _ => return Err("签到服务范围无效".into()),
        };
        results.push(row.unwrap_or_else(|e| result(id, "failed", &e.message())));
    }
    Ok(json!({"schema":1,"updatedAt":now(),"results":results}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Fixture;
    #[test]
    fn retired_doubao_cannot_trigger_an_api_request() {
        let cfg = json!({"providers":{"doubao":{"cookie":"<fixture>"}, "trae":{"token":"<fixture>","deviceId":"<fixture>"}, "workbuddy":{"token":"<fixture>"}}});
        for only in [
            vec!["doubao".into()],
            vec!["trae".into(), "doubao".into()],
            vec!["unknown".into()],
        ] {
            let api = Fixture::new([]);
            assert!(run(&api, &cfg, &only, &|_| panic!("unexpected grant")).is_err());
            assert!(api.calls.borrow().is_empty());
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
