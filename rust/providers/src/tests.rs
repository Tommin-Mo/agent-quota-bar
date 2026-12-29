use super::*;
use std::{cell::RefCell, collections::VecDeque, fs, os::unix::fs::symlink};
use tempfile::tempdir;

pub(crate) struct Fixture {
    pub calls: RefCell<Vec<http::Request>>,
    replies: RefCell<VecDeque<Result<Value>>>,
}
impl Fixture {
    pub fn new(replies: impl IntoIterator<Item = Result<Value>>) -> Self {
        Self {
            calls: RefCell::new(vec![]),
            replies: RefCell::new(replies.into_iter().collect()),
        }
    }
    pub fn one(value: Value) -> Self {
        Self::new([Ok(value)])
    }
    fn count(&self) -> usize {
        self.calls.borrow().len()
    }
}
impl http::Api for Fixture {
    fn send(&self, request: http::Request) -> Result<Value> {
        // No network and no debug printing of credentials, even in a failing test.
        assert!(!request.url.contains("fixture-secret"));
        self.calls.borrow_mut().push(request);
        self.replies
            .borrow_mut()
            .pop_front()
            .expect("unexpected request")
    }
}

#[test]
fn complete_snapshot_contract_and_order() {
    let dir = tempdir().unwrap();
    let cfg = json!({"serviceStatusEnabled":false,"providers":{
        "claude":{"token":"fixture-secret"},
        "codex":{"token":"fixture-secret","accountId":"test","activeAccount":"chosen","selectionRevision":"r","quotaRevision":"q"},
        "opencode":{"apiKey":"fixture-secret"},
        "deepseek":{"apiKey":"fixture-secret"},
        "workbuddy":{"token":"fixture-secret","uid":"demo"},
        "trae":{"edition":"cn","token":"fixture-secret","userId":"trae-user"},
        "doubao":{"cookie":"fixture-secret"}
    }});
    let api=Fixture::new([
        json!({"five_hour":{"utilization":10},"seven_day":{"utilization":"80"},"seven_day_opus":{"utilization":50},
            "limits":[{"kind":"weekly_scoped","group":"weekly","scope":{"model":{"display_name":"Opus"}},"percent":10}]}),
        json!({"rate_limit":{"allowed":false,"primary_window":{"used_percent":0,"limit_window_seconds":18000},
            "secondary_window":{"used_percent":100,"limit_window_seconds":604800}},"plan_type":"plus"}),
        json!({"credits":[{"status":"available","expires_at":"2000-01-01T01:00:00Z"},{"status":"available"}]}),
        json!({"accounts":{"test":{"entitlement":{"expires_at":"2030-01-01T00:00:00Z"},"last_active_subscription":{"will_renew":false}}}}),
        json!({"balance_infos":[{"currency":"USD","total_balance":"-12"}]}),
        json!({"usage":{"rolling":{"percent":0},"daily":{"used":1,"limit":2},"weekly":{"percent":17,"resetsAt":"2026-11-23T00:00:00Z"},"monthly":{"percent":80}}}),
        json!({"user_entitlement_pack_list":[{"display_desc":"demo","entitlement_base_info":{"quota":{"premium_model_fast_request_limit":10}},"usage":{"premium_model_fast_request_usage":2}}],
            "usage_summary":{"total_amount":100,"consumed_amount":2.79}}),
        json!({"data":{"data":{"Packages":[{"CycleCapacitySize":500,"CycleCapacityRemainPrecise":"498.85"},{"ExpireTime":1}]}}}),
        json!({"code":0,"data":{"total_remaining_amount":"5,432","summaries":[{"title":"套餐","remaining_amount":5000}]}}),
    ].map(Ok));
    let result = collect_with(&api, &cfg, dir.path(), dir.path(), &[]).unwrap();
    assert_eq!(result["schema"], 1);
    assert_eq!(api.count(), 9);
    assert!(!result.to_string().contains("fixture-secret"));
    let r = list(&result["providers"]);
    assert_eq!(r.len(), 7);
    for (item, (id, _)) in r.iter().zip(BUILTINS) {
        assert_eq!(item["id"], id);
        assert!(metrics::iso(&item["sampledAt"]).is_some());
        assert!(matches!(string(&item["status"]), "ok" | "warn"));
    }
    assert_eq!(list(&r[0]["metrics"]).len(), 3);
    assert_eq!(r[1]["status"], "warn");
    assert_eq!(r[1]["metrics"][0]["remainingPercent"], 100.);
    assert_eq!(r[1]["metrics"][0]["detail"], "");
    assert_eq!(r[1]["metrics"][2]["value"], "1");
    assert_eq!(r[1]["localAccountID"], "chosen:q");
    assert_eq!(r[1]["selectionRevision"], "r");
    assert_eq!(r[1]["subscriptionWillRenew"], false);
    assert_eq!(r[2]["balance"], -12.);
    assert_eq!(r[2]["metrics"][0]["headlineValue"], "$-12.00");
    let go = list(&r[3]["metrics"]);
    assert_eq!(
        go.iter().map(|m| string(&m["label"])).collect::<Vec<_>>(),
        ["5 小时", "每日", "本周", "本月"]
    );
    assert_eq!(go[2]["remainingPercent"], 83.);
    assert_eq!(
        go[2]["resetAt"],
        metrics::iso(&json!("2026-11-23T00:00:00Z")).unwrap()
    );
    assert_eq!(r[4]["presentation"]["primary"], "积分 97.21");
    assert_eq!(r[4]["consumed"], 2.79);
    assert_eq!(r[5]["metrics"][0]["value"], 498.);
    assert!((r[5]["consumed"].as_f64().unwrap() - 1.15).abs() < 1e-8);
    assert_eq!(r[6]["balance"], 5432.);
    assert!(!api
        .calls
        .borrow()
        .iter()
        .any(|req| req.url.contains("campaign/") || req.url.contains("checkin")));
}

#[test]
fn explicit_cli_permission_and_safe_failures() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(".codex");
    fs::create_dir(&path).unwrap();
    fs::write(
        path.join("auth.json"),
        json!({"tokens":{"access_token":"fixture-secret","account_id":"demo"}}).to_string(),
    )
    .unwrap();
    let api = Fixture::new([Err(Error::Http(403))]);
    for cfg in [
        json!({}),
        json!({"authPath":"~/.codex/auth.json","useLocalLogin":false}),
        json!({"useLocalLogin":"true"}),
    ] {
        assert!(subscriptions::codex(&api, &cfg, dir.path()).is_err());
        assert_eq!(api.count(), 0);
    }
    let cfg = json!({"providers":{"codex":{"useLocalLogin":true}},"serviceStatusEnabled":false});
    let r = collect_with(&api, &cfg, dir.path(), dir.path(), &["codex".into()]).unwrap();
    assert_eq!(r["providers"][0]["status"], "error");
    assert!(!r.to_string().contains("fixture-secret"));
    assert_eq!(api.count(), 1);
    assert_eq!(api.calls.borrow()[0].headers["chatgpt-account-id"], "demo");
}

#[test]
fn no_accounts_disabled_or_invalid_settings() {
    let dir = tempdir().unwrap();
    let cfg = json!({"hiddenProviders":["doubao"],"providers":{
        "workbuddy":{"autoCookie":true},
        "codex":{"enabled":false,"token":"fixture-secret","quotaRevision":"revision"},
        "doubao":{"cookie":""}
    }});
    let r = collect(&cfg, dir.path(), &[]).unwrap();
    let rows = list(&r["providers"]);
    assert_eq!(rows[1]["status"], "disabled");
    assert_eq!(rows[1]["localAccountID"], "revision");
    assert_eq!(rows[5]["status"], "unconfigured");
    assert_eq!(rows[6]["status"], "disabled");
    assert!(collect(&Value::Null, dir.path(), &[]).is_err());
    assert_eq!(
        collect(&cfg, dir.path(), &["other".into()]).unwrap()["providers"],
        json!([])
    );
    let api = Fixture::new([]);
    for t in ["a\nb", "abc\r", "a\0b"] {
        assert!(balances::deepseek(&api, &json!({"apiKey":t})).is_err());
    }
    assert_eq!(api.count(), 0);
}

#[test]
fn hidden_doubao_keeps_web_balance_but_never_uses_the_client() {
    let dir = tempdir().unwrap();
    let api = Fixture::one(json!({"code":0,"data":{"total_remaining_amount":"5,432"}}));
    let fetch = |enabled: bool, cookie: &str| {
        let cfg = json!({"hiddenProviders":["doubao"],"providers":{"doubao":{
            "enabled":enabled,"cookie":cookie,"clientBalance":123
        }}});
        let batch = collect_with(&api, &cfg, dir.path(), dir.path(), &["doubao".into()]).unwrap();
        assert!(!batch.to_string().contains("fixture-secret"));
        batch["providers"][0].clone()
    };
    let web = fetch(true, "Cookie: fixture-secret");
    assert_eq!(web["status"], "ok");
    assert_eq!(web["balance"], 5432.);
    assert_eq!(web["presentation"]["visible"], false);
    for cookie in ["", "   ", "Cookie: ", "x\ny"] {
        assert_eq!(fetch(true, cookie)["status"], "disabled");
    }
    assert_eq!(fetch(false, "fixture-secret")["status"], "disabled");
    assert_eq!(api.count(), 1);
    assert!(api.calls.borrow()[0].url.contains("quota_balance"));
}

#[test]
fn missing_amounts_never_become_zero() {
    for value in [
        json!(null),
        json!(false),
        json!([]),
        json!(""),
        json!(" "),
        json!("0x8"),
        json!("NaN"),
        json!("1,2"),
    ] {
        let api =
            Fixture::one(json!({"balance_infos":[{"total_balance":value,"granted_balance":20}]}));
        let row = balances::deepseek(&api, &json!({"apiKey":"fixture-secret"})).unwrap();
        assert_eq!(row["metrics"][0]["kind"], "text");
        assert!(row.get("balance").is_none());
        let api = Fixture::one(
            json!({"code":0,"data":{"total_remaining_amount":value,"total_earned_amount":1}}),
        );
        assert!(balances::doubao(&api, &json!({"cookie":"fixture-secret"})).is_err());
    }
    let api = Fixture::one(json!({"balance_infos":[{"currency":9,"total_balance":"23"}]}));
    assert!(balances::deepseek(&api, &json!({"apiKey":"fixture-secret"})).is_err());
    let row = balances::doubao(&Fixture::new([]), &json!({"clientBalance":0})).unwrap();
    assert_eq!(row["balance"], 0.);
    let api = Fixture::one(json!({"code":0,"data":{"total_remaining_amount":"0"}}));
    assert_eq!(
        balances::doubao(&api, &json!({"cookie":"fixture-secret"})).unwrap()["balance"],
        0.
    );
}

#[test]
fn quota_windows_keep_independent_missing_and_zero() {
    let dir = tempdir().unwrap();
    for used in [
        json!(null),
        json!(""),
        json!(" "),
        json!(false),
        json!(-3),
        json!(0),
        json!(100),
    ] {
        let api = Fixture::new([
            Ok(
                json!({"rate_limit":{"primary_window":{"used_percent":used,"limit_window_seconds":86400}}}),
            ),
            Err(Error::Timeout),
            Err(Error::Network),
        ]);
        let result = subscriptions::codex(&api, &json!({"token":"fixture-secret"}), dir.path());
        if let Some(n) = used.as_f64().filter(|n| *n >= 0.) {
            let row = result.unwrap();
            assert_eq!(row["metrics"][0]["remainingPercent"], 100. - n);
            assert_eq!(row["metrics"][0]["label"], "每日");
        } else {
            assert!(result.is_err())
        }
    }
    let api = Fixture::one(json!({"usage":{"daily":{},"weekly":{"used":10,"limit":0}}}));
    let r = subscriptions::opencode(&api, &json!({"apiKey":"fixture-secret"})).unwrap();
    assert_eq!(r["metrics"], json!([]));
    assert_eq!(r["status"], "warn");
}

#[test]
fn go_usage_distinguishes_entitlement_from_bad_credentials() {
    for (status, cause, auth) in [(403, "Go 额度访问受限", false), (401, "Go 密钥无效", true)]
    {
        let api = Fixture::new([Err(Error::Http(status))]);
        let cfg = json!({"apiKey":"fixture-secret"});
        let issue = subscriptions::opencode(&api, &cfg).unwrap_err();
        let failure = issue.row("opencode");
        let msg = string(&failure["error"]);
        assert_eq!(aqb_services::safe_failure("opencode", msg), cause);
        assert_eq!(aqb_services::is_authentication_error(msg), auth);
        assert_eq!(api.count(), 1);
        assert_eq!(
            api.calls.borrow()[0].url,
            "https://opencode.ai/inference/go/v1/usage"
        );
        assert!(!failure.to_string().contains("fixture-secret"));
        assert!(list(&failure["metrics"]).is_empty());
    }
}

#[test]
fn zen_org_and_billing_are_scoped() {
    let cfg = json!({"mode":"zen","cookie":"fixture-secret"});
    let api = Fixture::new([
        Ok(json!({"data":[{"orgId":"demo"}]})),
        Ok(json!({"data":{"balanceMicroCents":123000000}})),
        Ok(json!({"week":{"usedPercent":25}})),
    ]);
    let r = subscriptions::opencode(&api, &cfg).unwrap();
    assert_eq!(r["metrics"][0]["value"], 1.23);
    assert_eq!(r["metrics"][1]["label"], "本周");
    assert_eq!(api.calls.borrow()[2].headers["x-org-id"], "demo");
    let ambiguous = Fixture::one(json!([{"id":"one"},{"id":"two"}]));
    assert!(subscriptions::opencode(&ambiguous, &cfg).is_err());
    assert_eq!(ambiguous.count(), 1);
}
#[test]
fn workbuddy_partial_packages_and_expiry() {
    let cfg = json!({"token":"fixture-secret"});
    for bad in [
        json!({}),
        json!({"CycleCapacityRemain":false}),
        json!({"CycleCapacityRemain":-1}),
    ] {
        let api = Fixture::one(json!({"data":{"packages":[{"CapacityRemain":40},bad]}}));
        assert!(balances::workbuddy(&api, &cfg).is_err());
    }
    let api = Fixture::one(
        json!({"data":{"Packages":[{"CycleCapacityRemain":0,"CycleCapacitySize":1000},{"ExpireTime":1}]}}),
    );
    let row = balances::workbuddy(&api, &cfg).unwrap();
    assert_eq!(row["consumed"], 1000.);
    assert_eq!(row["metrics"][0]["value"], 0.);
    let later = chrono::Utc::now().timestamp_millis() + 60_000;
    let api = Fixture::one(json!({"data":{"Packages":[
        {"CycleCapacityRemain":12,"ExpireTime":later},
        {"CycleCapacityRemain":0,"ExpireTime":later-10_000},
        {"CycleCapacityRemain":9,"ExpireTime":later+60_000}
    ]}}));
    let row = balances::workbuddy(&api, &cfg).unwrap();
    assert!(row.get("consumed").is_none());
    assert_eq!(row["packageExpiresAt"], later);
}
#[test]
fn local_feeds_validate_schema_freshness_type_and_symlinks() {
    let dir = tempdir().unwrap();
    let agents = dir.path().join("agents");
    fs::create_dir(&agents).unwrap();
    for f in [
        "constructor",
        "doubao",
        "all",
        "A",
        "bad.id",
        "quota",
        "_test",
    ] {
        fs::write(agents.join(format!("{f}.json")), b"{}").unwrap()
    }
    let path = agents.join("demo-agent.json");
    symlink(&path, agents.join("linked.json")).unwrap();
    let put = |m: Value, t: &str| {
        fs::write(
            &path,
            json!({"schema":1,"name":"Demo","updatedAt":t,"metrics":m}).to_string(),
        )
        .unwrap();
    };
    let stamp = now();
    let w = json!({"type":"percent","label":"本周","remaining":83});
    put(
        json!([w,{"type":"percent","label":"每日","remaining":0}]),
        &stamp,
    );
    let ids = feed_ids(dir.path());
    assert_eq!(ids, ["demo-agent"]);
    let r = collect_in(&json!({}), dir.path(), dir.path(), &ids).unwrap();
    let row = &r["providers"][0];
    assert_eq!(row["name"], "Demo");
    assert_eq!(row["sampledAt"], stamp);
    assert_eq!(row["presentation"]["tier"], 0);
    let read = || feeds::read(dir.path(), "demo-agent", Utc::now().timestamp_millis());
    put(
        json!([{"type":"balance","label":"金额","remaining":2.5,"currency":"CNY"}]),
        &stamp,
    );
    assert_eq!(read().unwrap()["metrics"][0]["headlineValue"], "¥2.50");
    put(
        json!([{"type":"points","label":"积分","remaining":0}]),
        "2000-01-01T00:00:00Z",
    );
    assert_eq!(read().unwrap()["cached"], true);
    for bad in [
        json!([]),
        json!([w, w]),
        json!([w,{"type":"percent","label":"本周 ","remaining":1}]),
        json!([{"type":"percent","label":"日","remaining":"0"}]),
        json!([{"type":"points","label":"积分","remaining":1.5}]),
        json!([{"type":"percent","label":"日","remaining":101}]),
    ] {
        put(bad, &stamp);
        assert!(read().is_err());
    }
    put(json!([w]), "2999-01-01T00:00:00Z");
    assert!(read().is_err());
    fs::write(&path, vec![b' '; 65537]).unwrap();
    assert!(read().is_err());
    assert!(feeds::read(dir.path(), "linked", 0).is_err());
}
#[test]
fn opencode_cost_uses_one_week_and_excludes_future_rows() {
    let dir = tempdir().unwrap();
    let path = aqb_data::database_path(dir.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch("CREATE TABLE session_message(type TEXT,time_created INTEGER,data TEXT);")
        .unwrap();
    let t = Utc::now().timestamp_millis();
    for (time, value) in [
        (
            t,
            json!({"cost":2,"tokens":{"cacheRead":80,"cacheWrite":20}}),
        ),
        (
            t / 1000,
            json!({"cost":1,"tokens":{"cache":{"read":4},"cacheRead":4}}),
        ),
        (t + 86400000, json!({"cost":6})),
        (t - 8 * 86400000, json!({"cost":9})),
    ] {
        db.execute(
            "INSERT INTO session_message VALUES ('assistant',?1,?2)",
            rusqlite::params![time, value.to_string()],
        )
        .unwrap();
    }
    let result = cost::summary(dir.path()).unwrap();
    assert_eq!(result["today"], 3.);
    assert_eq!(result["last7Days"], 3.);
    assert_eq!(result["tokens"]["today"]["cacheRead"], 84);
    assert_eq!(result["tokens"]["today"]["cacheWrite"], 20);
    let cfg = json!({"providers":{"opencode":{"costEnabled":false}}});
    assert!(
        collect(&cfg, dir.path(), &["opencode".into()]).unwrap()["providers"][0]
            .get("cost")
            .is_none()
    );
}
#[test]
fn thresholds_cover_percent_extremes_and_mixed_cash() {
    for (n, s) in [
        (0., "0%"),
        (0.4, "<1%"),
        (83., "83%"),
        (99.6, ">99%"),
        (100., "100%"),
    ] {
        assert_eq!(metrics::percent_text(n), s)
    }
    let present = |v: f64| {
        presentation(&json!({"id":"opencode","status":"ok","metrics":[{"kind":"percent","label":"本周","remainingPercent":v}]}),
        &json!({"style":{"warningPercent":54.945605,"dangerPercent":20.034567}}))["tier"].clone()
    };
    assert_eq!(present(54.92), 3);
    assert_eq!(present(54.9), 2);
    assert_eq!(present(20.02), 2);
    let v = presentation(
        &json!({"id":"deepseek","status":"warn","metrics":[{"kind":"credit","value":0}]}),
        &json!({"hiddenProviders":["deepseek"]}),
    );
    assert_eq!(v["score"], 0.);
    assert_eq!(v["visible"], false);
}

#[test]
fn import_validates_pure_data_before_any_persistence() {
    let feed = json!({"schema":1,"name":"演示服务 A","updatedAt":now(),
        "metrics":[{"type":"percent","label":"5 小时","remaining":53.4,"resetAt":"2025-01-01T09:30:00+08:00"}]});
    let encoded = serde_json::to_vec(&feed).unwrap();
    assert_eq!(validate_feed("demo-3", &encoded).unwrap(), feed);
    for id in [
        "",
        "catalog",
        "codex",
        "../demo",
        "A",
        "a.json",
        "constructor",
        "quota",
        "all",
    ] {
        assert!(validate_feed(id, &encoded).is_err());
    }
    assert!(validate_feed("demo", &[0xff]).is_err());
    let mut long = encoded.clone();
    long.resize(65537, b' ');
    assert!(validate_feed("demo", &long).is_err());
    for (key, val) in [
        ("name", json!("豆包")),
        ("name", json!(" Codex ")),
        ("name", json!("https://example.invalid")),
        ("name", json!("标签\u{202e}")),
        ("updatedAt", json!("2025-01-01T09:30:00")),
        ("url", json!("https://example.invalid")),
        ("script", json!(true)),
        ("command", json!({})),
        ("headers", json!([])),
    ] {
        let mut data = feed.clone();
        data[key] = val;
        assert!(
            validate_feed("demo", data.to_string().as_bytes()).is_err(),
            "{key}"
        );
    }
    for (key, val) in [
        ("url", json!("https://example.invalid")),
        ("resetAt", json!("x")),
        ("label", json!("file:///tmp/a")),
        ("label", json!("a | bash=b")),
        ("label", json!("<script>")),
        ("label", json!("www.example.invalid")),
        ("currency", json!("USD")),
        ("remaining", json!(null)),
    ] {
        let mut data = feed.clone();
        data["metrics"][0][key] = val;
        assert!(
            validate_feed("demo", data.to_string().as_bytes()).is_err(),
            "{key}"
        );
    }
    for m in [
        json!({"type":"points","label":"积分","remaining":0}),
        json!({"type":"balance","label":"余额","currency":"USD","remaining":1.25}),
    ] {
        let mut data = feed.clone();
        data["metrics"] = json!([m]);
        assert_eq!(
            validate_feed("demo", data.to_string().as_bytes()).unwrap(),
            data
        );
    }
}

#[test]
fn currencies_remain_separate_and_missing_units_are_not_cny() {
    let cfg = json!({"apiKey":"fixture-secret"});
    let row = balances::deepseek(
        &Fixture::one(json!({"balance_infos":[
        {"currency":"usd","total_balance":"0.0193"},
        {"currency":"CNY","total_balance":"12"}]})),
        &cfg,
    )
    .unwrap();
    assert_eq!(row["balance"], 0.0193);
    assert_eq!(row["metrics"][0]["currency"], "USD");
    assert_eq!(row["metrics"][1]["headlineValue"], "¥12.00");
    assert_eq!(
        list(&row["metrics"])
            .iter()
            .filter(|m| m["kind"] == "credit")
            .count(),
        1
    );
    let unknown = balances::deepseek(
        &Fixture::one(json!({"balance_infos":[{"total_balance":"1"}]})),
        &cfg,
    )
    .unwrap();
    assert_eq!(unknown["metrics"][0]["kind"], "text");
    assert!(unknown.get("balance").is_none());
    assert!(!unknown.to_string().contains('¥'));
    assert_eq!(metrics::money(13.52, "CAD"), "CAD 13.52");
}
#[test]
fn accounting_keeps_unrounded_wallet_samples() {
    let zen = balances_for_zen(12345678);
    assert_eq!(zen["balance"], 0.12345678);
    assert_eq!(zen["headline"], "$0.12");
    let wb = balances::workbuddy(
        &Fixture::one(json!({"data":{"Packages":[{"CycleCapacityRemainPrecise":"432.91"}]}})),
        &json!({"token":"fixture-secret"}),
    )
    .unwrap();
    assert_eq!(wb["balance"], 432.91);
    assert_eq!(wb["headline"], "432");
    assert!(wb.get("consumed").is_none());
}
fn balances_for_zen(micro: u64) -> Value {
    let api = Fixture::new([Ok(json!({"balanceMicroCents":micro})), Err(Error::Network)]);
    subscriptions::opencode(
        &api,
        &json!({"cookie":"fixture-secret","workspaceId":"example"}),
    )
    .unwrap()
}
#[test]
fn codex_reset_seconds_millis_iso_and_relative_are_consistent() {
    let dir = tempdir().unwrap();
    let before = Utc::now().timestamp_millis();
    let api = Fixture::new([
        Ok(json!({"rate_limit":{
            "primary_window":{"used_percent":10,"limit_window_seconds":18000,"reset_at":"1800000000","reset_after_seconds":3},
            "secondary_window":{"used_percent":60,"limit_window_seconds":604800,"reset_at":1800000000000_i64},
            "monthly_window":{"used_percent":25,"limit_window_seconds":2592000,"reset_at":"2027-01-15T08:00:00Z"},
            "individual_window":{"used_percent":90,"limit_window_seconds":7200,"reset_after_seconds":120}}})),
        Err(Error::Timeout),
        Err(Error::Network),
    ]);
    let row = subscriptions::codex(&api, &json!({"token":"fixture-secret"}), dir.path()).unwrap();
    let after = Utc::now().timestamp_millis();
    let m = &row["metrics"];
    for i in 0..3 {
        assert_eq!(m[i]["resetAt"], 1_800_000_000_000_i64)
    }
    assert!((before + 120_000..=after + 120_000).contains(&m[3]["resetAt"].as_i64().unwrap()));
}
#[test]
fn expired_auth_does_not_trigger_fallback_or_another_account_query() {
    let dir = tempdir().unwrap();
    let cfg = json!({"token":"fixture-secret","accountId":"team"});
    let usage = json!({"rate_limit":{"primary_window":{"used_percent":20}}});
    for status in [401, 403, 429] {
        let api = Fixture::new([
            Ok(usage.clone()),
            Err(Error::Http(status)),
            Err(Error::Timeout),
        ]);
        let row = subscriptions::codex(&api, &cfg, dir.path()).unwrap();
        assert_eq!(api.count(), 2);
        assert_eq!(row["metrics"][0]["remainingPercent"], 80.);
        let api = Fixture::new([Err(Error::Http(status))]);
        assert!(subscriptions::claude(&api, &cfg).is_err());
        assert_eq!(api.count(), 1);
        let api = Fixture::new([Err(Error::Http(status))]);
        assert!(subscriptions::opencode(
            &api,
            &json!({"apiKey":"fixture-secret","cookie":"fixture-other"})
        )
        .is_err());
        assert_eq!(api.count(), 1);
    }
    let api = Fixture::new([
        Ok(usage),
        Err(Error::Network),
        Ok(json!({"accounts":{"default":{"entitlement":{"expires_at":"2027-12-02T00:00:00Z"}}}})),
    ]);
    let row = subscriptions::codex(&api, &cfg, dir.path()).unwrap();
    assert!(row["subscriptionUntil"].is_null());
}

#[test]
fn mismatch_between_selected_account_and_flat_credentials_never_leaves_device() {
    let dir = tempdir().unwrap();
    let mut cfg = json!({"providers":{"workbuddy":{
        "activeAccount":"b","token":"fixture-old","accounts":[
            {"id":"a","credentials":{"token":"fixture-old"}},
            {"id":"b","credentials":{"token":"fixture-new"}}]}}});
    let request = || Fixture::new([Err(Error::Network)]);
    let api = request();
    let ids = ["workbuddy".into()];
    let snap = collect_with(&api, &cfg, dir.path(), dir.path(), &ids).unwrap();
    assert_eq!(api.count(), 0);
    assert_eq!(snap["providers"][0]["status"], "unconfigured");
    let api = request();
    let r = checkins::run(&api, &cfg, &ids, &|_| panic!("no claim expected")).unwrap();
    assert_eq!(api.count(), 0);
    assert_eq!(r["results"][0]["status"], "failed");
    cfg["providers"]["workbuddy"]["token"] = json!("fixture-new");
    let api = request();
    collect_with(&api, &cfg, dir.path(), dir.path(), &ids).unwrap();
    assert_eq!(api.count(), 1);
    assert!(api.calls.borrow()[0].headers["authorization"] == "Bearer fixture-new");
}

#[test]
fn providers_reject_inconsistent_or_unknown_accounts_before_network() {
    let api = Fixture::new([]);
    let d = tempdir().unwrap();
    let cfg = json!({"providers":{"trae":{"edition":42,"token":"fixture-secret"},"opencode":{"mode":"unexpected","apiKey":"fixture-secret"}},"serviceStatusEnabled":false});
    let r = collect_with(
        &api,
        &cfg,
        d.path(),
        d.path(),
        &["trae".into(), "opencode".into()],
    )
    .unwrap();
    assert_eq!(api.count(), 0);
    assert!(list(&r["providers"]).iter().all(|r| r["status"] == "error"));
}

#[test]
fn partial_service_responses_cannot_imply_valid_new_data() {
    let api = Fixture::one(json!({"balance_infos":[{"currency":"CNY","granted_balance":"2.5"}]}));
    let row = balances::deepseek(&api, &json!({"apiKey":"fixture-secret"})).unwrap();
    assert_eq!(row["status"], "warn");
    assert!(row.get("balance").is_none());
    let api = Fixture::one(
        json!({"data":{"Packages":[{"ExpireTime":1,"CycleCapacityRemain":25,"CycleCapacitySize":100}]}}),
    );
    let row = balances::workbuddy(&api, &json!({"token":"fixture-secret"})).unwrap();
    assert_eq!(row["status"], "warn");
    assert!(row.get("consumed").is_none());
    let api = Fixture::one(json!({"code":0,"data":{"total_remaining_amount":-42}}));
    let deficit = balances::doubao(&api, &json!({"cookie":"fixture-secret"})).unwrap();
    assert_eq!(deficit["balance"], -42.);
    assert_eq!(deficit["status"], "warn");
}
#[test]
fn repeated_windows_never_overwrite_each_other_in_history() {
    let d = tempdir().unwrap();
    let api = Fixture::new([
        Ok(json!({"rate_limit":{
            "primary_window":{"used_percent":1,"limit_window_seconds":604800},
            "secondary_window":{"used_percent":2,"limit_window_seconds":604800},
            "tertiary_window":{"used_percent":3,"limit_window_seconds":604800}
        }})),
        Err(Error::Timeout),
        Err(Error::Timeout),
    ]);
    let r = subscriptions::codex(&api, &json!({"token":"fixture-secret"}), d.path()).unwrap();
    let labels = list(&r["metrics"])
        .iter()
        .map(|m| string(&m["label"]))
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(labels.len(), 3);
}

#[test]
fn local_login_migration_requires_enabled_provider_and_keeps_the_cli_file_read_only() {
    let d = tempdir().unwrap();
    let auth = d.path().join(".codex/auth.json");
    fs::create_dir(auth.parent().unwrap()).unwrap();
    let fixture =
        json!({"tokens":{"access_token":"fixture-secret","account_id":"demo"}}).to_string();
    fs::write(&auth, &fixture).unwrap();
    for provider in [
        json!({"enabled":false,"useLocalLogin":true}),
        json!({"enabled":true}),
        json!({"enabled":true,"useLocalLogin":false}),
        json!({"useLocalLogin":true,"authPath":"missing.json"}),
    ] {
        let api = Fixture::new([]);
        let cfg = json!({"providers":{"codex":provider},"serviceStatusEnabled":false});
        let r = collect_with(&api, &cfg, d.path(), d.path(), &["codex".into()]).unwrap();
        assert!(matches!(
            string(&r["providers"][0]["status"]),
            "disabled" | "unconfigured"
        ));
        assert_eq!(api.count(), 0);
    }
    let api = Fixture::new([
        Ok(
            json!({"rate_limit":{"primary_window":{"used_percent":20,"limit_window_seconds":604800}}}),
        ),
        Err(Error::Http(401)),
    ]);
    let cfg = json!({"providers":{"codex":{"enabled":true,"useLocalLogin":true}},"serviceStatusEnabled":false});
    let r = collect_with(&api, &cfg, d.path(), d.path(), &["codex".into()]).unwrap();
    assert_eq!(r["providers"][0]["presentation"]["primary"], "本周剩 80%");
    assert_eq!(api.count(), 2);
    assert!(!r.to_string().contains("fixture-secret"));
    assert!(fs::read_to_string(&auth).is_ok_and(|s| s == fixture));
}

#[test]
fn exported_utf8_json_with_a_single_bom_is_accepted_without_relaxing_schema() {
    let d = tempdir().unwrap();
    let dir = d.path().join("agents");
    fs::create_dir(&dir).unwrap();
    let data = json!({"schema":1,"name":"导入","updatedAt":now(),"metrics":[{"type":"points","remaining":3,"label":"积分"}]});
    let bytes = format!("\u{FEFF}{data}");
    assert_eq!(validate_feed("demo", bytes.as_bytes()).unwrap(), data);
    fs::write(dir.join("demo.json"), bytes.as_bytes()).unwrap();
    let row = feeds::read(d.path(), "demo", Utc::now().timestamp_millis()).unwrap();
    assert_eq!(row["balance"], 3.);
    assert!(validate_feed("demo", format!("\u{FEFF}{bytes}").as_bytes()).is_err());
    let mut bad = data;
    bad["script"] = json!("forbidden");
    assert!(validate_feed("demo", format!("\u{FEFF}{bad}").as_bytes()).is_err());
}
