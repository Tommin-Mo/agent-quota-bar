use aqb_services::*;
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::PathBuf,
    process::Command,
    thread,
};
use tempfile::TempDir;
fn config() -> (TempDir, PathBuf, Value) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    let cfg = load_config(&p).unwrap();
    (d, p, cfg)
}
fn snap(rows: Value) -> Value {
    json!({"schema":1,"updatedAt":"2026-12-29T08:00:00Z","providers":rows})
}
fn window(label: &str, left: f64) -> Value {
    json!({"kind":"percent","label":label,"remainingPercent":left,"usedPercent":100.-left})
}
fn row(id: &str, metrics: Value) -> Value {
    json!({"id":id,"name":id,"status":"ok","metrics":metrics})
}
fn points(id: &str, amount: f64, currency: &str) -> Value {
    row(
        id,
        json!([{"kind":"credit","label":"余额","value":amount,"headlineValue":amount.to_string(),"currency":currency}]),
    )
}
#[test]
fn concurrent_settings_preserve_different_keys_and_legacy() {
    let (_d, p, base) = config();
    let mut legacy = base.clone();
    legacy["other"] = json!({"untouched":7});
    fs::write(&p, legacy.to_string()).unwrap();
    thread::scope(|s| {
        for changes in [
            json!({"checkin.hour":17}),
            json!({"refreshSeconds":90}),
            json!({"designTheme":"glass"}),
            json!({"style.warningPercent":12.2}),
        ] {
            let p = &p;
            let base = &base;
            s.spawn(move || save_config(p, base, &changes).unwrap());
        }
    });
    let cfg = read_config(&p).unwrap();
    assert_eq!(cfg["other"]["untouched"], 7);
    assert_eq!(cfg["designTheme"], "glass");
    assert_eq!(cfg["refreshSeconds"], 90);
    assert_eq!(cfg["checkin"]["hour"], 17);
    assert_eq!(thresholds(&cfg), (12.2, 11.2));
    assert_eq!(
        fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::read_dir(p.parent().unwrap().join("backups"))
            .unwrap()
            .count(),
        1
    );
}
#[test]
fn bad_settings_never_persist() {
    let (_d, p, cfg) = config();
    for bad in [
        json!({"menuBarMode":"x"}),
        json!({"style.warningPercent":1}),
        json!({"style.dangerPercent":44.5}),
        json!({"style.thresholds.trae":100001}),
        json!({"style.thresholds.workbuddy":"123"}),
        json!({"checkin.hour":24}),
        json!({"proxy":"file:///etc"}),
        json!({"proxy":"https://example.invalid:0"}),
        json!({"designTheme":"x"}),
        json!({"providerOrder":["a","a"]}),
        json!({"checkin.doubao.enabled":true}),
        json!({"checkin.doubao.date":"2026-01-10"}),
        json!({"providers.codex.accounts":[]}),
        json!({"providers.codex.clientMode":"installed"}),
        json!({"providers.local.clientMode":"manual"}),
        json!({"providers.doubao.clientMode":"installed"}),
        json!({"providers.trae.clientMode":"auto"}),
        json!({"providers.workbuddy.clientMode":true}),
        json!({"providers.doubao.cookie":"line\nbreak"}),
        json!({"notifications.enabled":1}),
        json!({"style.dangerColor":"#42"}),
        json!({"refreshSeconds":29}),
        json!({"providers.doubao.enabled":false,"providers.doubao.cookie":"fixture","checkin.doubao.enabled":true}),
    ] {
        assert!(save_config(&p, &cfg, &bad).is_err(), "{bad}");
        assert_eq!(read_config(&p).unwrap(), cfg)
    }
    assert!(valid_proxy("socks5h://127.0.0.1:7890"));
}
#[test]
fn preserve_corruption_and_reject_symlink() {
    let (d, p, cfg) = config();
    fs::write(&p, b"[broken").unwrap();
    assert!(read_config(&p).is_err());
    assert!(save_config(&p, &cfg, &json!({"refreshSeconds":60})).is_err());
    load_config(&p).unwrap();
    assert!(fs::read_dir(d.path()).unwrap().flatten().any(|e| e
        .file_name()
        .to_string_lossy()
        .starts_with("config.json.corrupt-")
        && fs::read(e.path()).unwrap() == b"[broken"));
    let link = d.path().join("linked.json");
    symlink(&p, &link).unwrap();
    assert!(load_config(&link).is_err());
    let backups = d.path().join("backups");
    symlink(d.path(), &backups).unwrap();
    assert!(save_config(&p, &cfg, &json!({"appearance":"dark"})).is_err());
    assert_eq!(read_config(&p).unwrap(), cfg);
}
#[test]
fn lock_child() {
    let Some(root) = std::env::var_os("AQB_TEST_PRIVATE_FIXTURE") else {
        return;
    };
    let path = PathBuf::from(root).join("config.json");
    // This child must fail before any read/write, not dispatch even a simulated provider.
    assert!(run_checkin(&path, "manual", |_, _, _| panic!(
        "concurrent writer reported ready"
    ))
    .is_err());
}
#[test]
fn lock_cross_process_and_callback_unlocked() {
    let (d, p, base) = config();
    save_config(
        &p,
        &base,
        &json!({"providers.workbuddy.clientMode":"installed"}),
    )
    .unwrap();
    run_checkin(&p, "manual", |cfg, ids, _| {
        assert_eq!(ids, ["workbuddy"]);
        assert!(Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "lock_child"])
            .env("AQB_TEST_PRIVATE_FIXTURE", d.path())
            .output()
            .unwrap()
            .status
            .success());
        save_config(&p, cfg, &json!({"appearance":"dark"}))?;
        Ok(json!({"results":[]}))
    })
    .unwrap();
    assert_eq!(read_config(&p).unwrap()["appearance"], "dark");
}
#[test]
fn projected_account_login_modes_are_independent() {
    let (_d, p, cfg) = config();
    let cfg = save_config(
        &p,
        &cfg,
        &json!({"providers.opencode.cookie":"legacy","providers.opencode.workspaceId":"workspace"}),
    )
    .unwrap();
    let action = json!({"op":"add","provider":"opencode","id":"A","label":"Example","credentials":{"apiKey":"go"}});
    let candidate = account_candidate(&cfg, &action).unwrap();
    assert_eq!(candidate["providers"]["opencode"]["mode"], "go");
    assert_eq!(read_config(&p).unwrap(), cfg);
    let cfg = update_account(&p, &cfg, &action).unwrap();
    assert_eq!(cfg["providers"]["opencode"]["cookie"], "");
    assert_eq!(cfg["providers"]["opencode"]["workspaceId"], "");
    let back = update_account(
        &p,
        &cfg,
        &json!({"op":"activate","provider":"opencode","id":"default"}),
    )
    .unwrap();
    assert_eq!(back["providers"]["opencode"]["apiKey"], "");
    assert_eq!(back["providers"]["opencode"]["mode"], "zen");
    assert_ne!(
        back["providers"]["opencode"]["selectionRevision"],
        cfg["providers"]["opencode"]["selectionRevision"]
    );
    assert!(update_account(
        &p,
        &cfg,
        &json!({"op":"remove","provider":"opencode","id":"A"})
    )
    .is_err());
    assert!(save_config(&p, &back, &json!({"providers.opencode.apiKey":"other"})).is_err());
    assert!(update_account(
        &p,
        &back,
        &json!({"op":"remove","provider":"opencode","id":"default"})
    )
    .is_err());
    assert_eq!(read_config(&p).unwrap(), back);
    let one = update_account(
        &p,
        &back,
        &json!({"op":"remove","provider":"opencode","id":"A"}),
    )
    .unwrap();
    let none = update_account(
        &p,
        &one,
        &json!({"op":"remove","provider":"opencode","id":"default"}),
    )
    .unwrap();
    assert!(active_account(&none, "opencode").is_null());
}
#[test]
fn additions_rebase_and_updates_invalidate() {
    let (_d, p, cfg) = config();
    let add = |id: &str, active: bool| json!({"op":"add","provider":"claude","id":id,"makeActive":active,"credentials":{"token":id}});
    let base = update_account(&p, &cfg, &add("A", true)).unwrap();
    update_account(&p, &base, &add("B", false)).unwrap();
    let b = update_account(&p, &base, &add("C", false)).unwrap();
    assert_eq!(accounts(&b, "claude").as_array().unwrap().len(), 3);
    let id = &b["providers"]["claude"]["activeAccount"];
    assert_eq!(*id, "A");
    assert_eq!(
        base["providers"]["claude"]["selectionRevision"],
        b["providers"]["claude"]["selectionRevision"]
    );
    let updated = update_account(
        &p,
        &b,
        &json!({"op":"update","provider":"claude","id":id,"credentials":{"token":"new-fixture"}}),
    )
    .unwrap();
    assert!(updated["providers"]["claude"]["quotaRevision"].is_string());
    assert!(update_account(
        &p,
        &updated,
        &json!({"op":"add","provider":"claude","credentials":{"token":" "}})
    )
    .is_err());
    assert_eq!(read_config(&p).unwrap(), updated);
}
#[test]
fn late_add_cannot_replace_another_selection_or_returned_wallet() {
    let (_d, p, cfg) = config();
    let add = |id: &str, active: bool| json!({"op":"add","provider":"deepseek","id":id,"makeActive":active,"credentials":{"apiKey":id}});
    let first = update_account(&p, &cfg, &add("A", true)).unwrap();
    assert!(update_account(&p, &cfg, &add("stale", true)).is_err());
    assert_eq!(read_config(&p).unwrap(), first);
    let base = update_account(&p, &first, &add("B", false)).unwrap();
    let switch = |id: &str| json!({"op":"activate","provider":"deepseek","id":id});
    let b = update_account(&p, &base, &switch("B")).unwrap();
    assert!(update_account(&p, &base, &add("C", true)).is_err());
    assert_eq!(read_config(&p).unwrap(), b);
    let back = update_account(&p, &b, &switch("A")).unwrap();
    assert!(update_account(&p, &base, &add("C", true)).is_err());
    assert_eq!(read_config(&p).unwrap(), back);
    let changed = update_account(
        &p,
        &back,
        &json!({"op":"update","provider":"deepseek","id":"A","credentials":{"apiKey":"updated"}}),
    )
    .unwrap();
    assert!(update_account(&p, &back, &add("C", true)).is_err());
    assert_eq!(read_config(&p).unwrap(), changed);
}
#[test]
fn codex_login_references_are_distinct_by_effective_path_not_display_label() {
    let (_d, p, _cfg) = config();
    let legacy = json!({"providers":{"codex":{"enabled":true,"useLocalLogin":true}}});
    fs::write(&p, legacy.to_string()).unwrap();
    let add =
        |fields: Value| json!({"op":"add","provider":"codex","label":"Test","credentials":fields});
    for source in [
        json!({"useLocalLogin":true}),
        json!({"authPath":"~/.codex/./auth.json"}),
        json!({"codexHome":".codex/"}),
    ] {
        assert!(update_account(&p, &legacy, &add(source)).is_err());
        assert_eq!(read_config(&p).unwrap(), legacy);
    }
    let saved = update_account(
        &p,
        &legacy,
        &add(json!({"authPath":"/fixture/one/auth.json"})),
    )
    .unwrap();
    for source in [
        json!({"authPath":"/fixture/one/auth.json"}),
        json!({"codexHome":"/fixture//one/."}),
    ] {
        let reason = update_account(&p, &saved, &add(source)).unwrap_err();
        assert!(!reason.contains("fixture"));
        assert_eq!(read_config(&p).unwrap(), saved);
    }
    let next = update_account(
        &p,
        &saved,
        &add(json!({"authPath":"/fixture/two/auth.json"})),
    )
    .unwrap();
    let edit = |dir: &str| json!({"op":"update","provider":"codex","id":next["providers"]["codex"]["activeAccount"],"credentials":{"codexHome":dir}});
    assert!(update_account(&p, &next, &edit("/fixture/one")).is_err());
    assert_eq!(read_config(&p).unwrap(), next);
    assert!(account_candidate(&next, &edit("/fixture/two")).is_ok());
    assert!(account_candidate(&next, &add(json!({"token":"fixture"}))).is_ok());
    assert!(account_candidate(&next, &add(json!({"authPath":"/fixture/One/auth.json"}))).is_ok());
}
#[test]
fn local_login_path_honored_and_never_leaked_to_other_account() {
    let cfg = account_candidate(
        &default_config(),
        &json!({"op":"add","provider":"codex","credentials":{"authPath":"/fixture/test"}}),
    )
    .unwrap();
    assert_eq!(cfg["providers"]["codex"]["useLocalLogin"], true);
    let cfg = account_candidate(
        &cfg,
        &json!({"op":"add","provider":"codex","credentials":{"token":"fixture"}}),
    )
    .unwrap();
    assert_eq!(cfg["providers"]["codex"]["useLocalLogin"], false);
    assert_eq!(cfg["providers"]["codex"]["authPath"], "");
}
#[test]
fn retired_doubao_settings_cannot_be_reenabled_or_disable_quota_reads() {
    let (_d, p, cfg) = config();
    let cfg = save_config(&p, &cfg, &json!({"providers.doubao.cookie":"fixture"})).unwrap();
    assert!(!needs_doubao_reader(&cfg));
    for value in [json!(true), json!(false), json!("true"), Value::Null] {
        let patch = json!({"providers.doubao.cookie":"replaced","checkin.doubao.enabled":value});
        assert!(save_config(&p, &cfg, &patch).is_err());
        assert_eq!(read_config(&p).unwrap(), cfg);
    }
    let next = save_config(&p, &cfg, &json!({"providers.doubao.cookie":""})).unwrap();
    assert!(needs_doubao_reader(&next));
    assert_ne!(
        cfg["providers"]["doubao"]["quotaRevision"],
        next["providers"]["doubao"]["quotaRevision"]
    );
}
#[test]
fn recent_codex_activity_wins_over_older_doubao_without_a_quota_delta() {
    let now = 1_798_567_200;
    let mut cfg = default_config();
    cfg["lastActiveProvider"] = json!("doubao");
    cfg["lastActiveAt"] = json!(now - 3600);
    let quota = snap(json!([
        points("doubao", 7., ""),
        row("codex", json!([window("5 小时", 74.)]))
    ]));
    let mut selector = MenuSelector::default();
    assert_eq!(selector.select(&cfg, &quota, now)["providerID"], "doubao");
    let recent = json!({"codex":now - 10,"scores":{"doubao":99}});
    let result = selector.select_startup(&cfg, &quota, &recent, now);
    assert_eq!(result["providerID"], "codex");
    assert_eq!(result["remaining"], 74.);
}

#[test]
fn menu_frontmost_overrides_background_spend_without_saving_or_replaying_it() {
    let now = 1_798_567_200;
    let mut cfg = default_config();
    cfg["lastActiveProvider"] = json!("doubao");
    let quota = |balance, at| {
        let mut doubao = points("doubao", balance, "");
        doubao["balance"] = json!(balance);
        doubao["sampledAt"] = json!(at);
        snap(json!([
            doubao,
            row("codex", json!([window("5 小时", 76.)]))
        ]))
    };
    let mut s = MenuSelector::default();
    assert_eq!(
        s.select(&cfg, &quota(200., now), now)["providerID"],
        "doubao"
    );
    s.set_frontmost(Some("codex".into()));
    let menu = s.select(&cfg, &quota(200., now), now);
    assert_eq!(menu["providerID"], "codex");
    assert_eq!(menu["changes"], json!({}));
    let refreshed = quota(20., now + 3);
    let menu = s.select(&cfg, &refreshed, now + 3);
    assert_eq!(menu["providerID"], "codex");
    assert_eq!(menu["changes"], json!({}));
    s.set_frontmost(None);
    assert_eq!(s.select(&cfg, &refreshed, now + 5)["providerID"], "codex");
    for bad in [
        json!(now + 3),
        json!(now + 1),
        json!(now + 120),
        json!("bad"),
    ] {
        let mut replay = quota(1., now + 3);
        replay["providers"][0]["sampledAt"] = bad;
        assert_eq!(s.select(&cfg, &replay, now + 6)["providerID"], "codex");
    }
    let mut cached = quota(1., now + 7);
    cached["providers"][0]["cached"] = json!(true);
    assert_eq!(s.select(&cfg, &cached, now + 7)["providerID"], "codex");
    assert_eq!(
        s.select(&cfg, &quota(1., now + 8), now + 1000)["providerID"],
        "codex"
    );
    s.set_frontmost(Some("doubao".into()));
    assert_eq!(
        s.select(&cfg, &refreshed, now + 1001)["providerID"],
        "doubao"
    );
}

#[test]
fn menu_frontmost_requires_a_visible_available_service_in_auto_mode() {
    let now = 1_798_567_200;
    let mut cfg = default_config();
    cfg["lastActiveProvider"] = json!("doubao");
    let mut quota = snap(json!([
        points("doubao", 0., ""),
        row("codex", json!([window("5 小时", 76.)]))
    ]));
    let select = |cfg: &Value, quota: &Value| {
        let mut s = MenuSelector::default();
        s.set_frontmost(Some("codex".into()));
        s.select_startup(cfg, quota, &json!({"codex":now}), now)["providerID"].clone()
    };
    assert_eq!(select(&cfg, &quota), "codex");
    cfg["menuBarMode"] = json!("merged");
    assert_eq!(select(&cfg, &quota), "doubao");
    cfg["menuBarMode"] = json!("fixed");
    cfg["menuBarProvider"] = json!("doubao");
    assert_eq!(select(&cfg, &quota), "doubao");
    cfg["menuBarMode"] = json!("auto");
    cfg["hiddenProviders"] = json!(["codex"]);
    assert_eq!(select(&cfg, &quota), "doubao");
    cfg["hiddenProviders"] = json!([]);
    cfg["providers"]["codex"]["enabled"] = json!(false);
    assert_eq!(select(&cfg, &quota), "doubao");
    cfg["providers"]["codex"]["enabled"] = json!(true);
    quota["providers"][1]["status"] = json!("error");
    assert_eq!(select(&cfg, &quota), "doubao");
    quota["providers"][1]["status"] = json!("ok");
    quota["providers"][1]["metrics"] = json!([]);
    assert_eq!(select(&cfg, &quota), "doubao");
}

#[test]
fn old_future_or_superseded_codex_activity_does_not_override_recent_choice() {
    let now = 1_798_567_200;
    let mut cfg = default_config();
    cfg["lastActiveProvider"] = json!("doubao");
    let quota = snap(json!([
        points("doubao", 7., ""),
        row("codex", json!([window("5 小时", 74.)]))
    ]));
    for (event, saved) in [
        (now - 1800, now - 3600),
        (now + 1, now - 3600),
        (now - 10, now - 5),
    ] {
        cfg["lastActiveAt"] = json!(saved);
        let activity = json!({"codex":event});
        let menu = MenuSelector::default().select_startup(&cfg, &quota, &activity, now);
        assert_eq!(menu["providerID"], "doubao");
    }
}

#[test]
fn menu_switch_only_after_spend_and_cooldown() {
    let mut cfg = default_config();
    cfg["lastActiveProvider"] = json!("workbuddy");
    let mut s = MenuSelector::default();
    let make = |a: f64, b: f64| {
        let mut p = points("workbuddy", a, "");
        p["balance"] = json!(a);
        snap(json!([
            p,
            row("codex", json!([window("本周", b), window("本周", b)]))
        ]))
    };
    for (t, a, b, id) in [
        (0, 500., 18., "workbuddy"),
        (1, 600., 90., "workbuddy"),
        (2, 600., 80., "codex"),
        (3, 550., 80., "codex"),
        (4, 550., 80., "workbuddy"),
    ] {
        assert_eq!(s.select(&cfg, &make(a, b), t)["providerID"], id);
    }
    cfg["menuBarMode"] = json!("fixed");
    cfg["menuBarProvider"] = json!("codex");
    cfg["hiddenProviders"] = json!(["codex"]);
    assert_eq!(s.select(&cfg, &make(10., 80.), 10)["value"], "!");
}
#[test]
fn startup_uses_seven_local_dates_and_obeys_real_deltas() {
    let now = 1_798_567_200;
    let date = |days| {
        chrono::DateTime::from_timestamp(now, 0)
            .unwrap()
            .with_timezone(&chrono::Local)
            .date_naive()
            .checked_sub_days(chrono::Days::new(days))
            .unwrap()
            .to_string()
    };
    let cfg = default_config();
    let history = json!({"entries":[
        {"date":date(0),"provider":"codex","cost":0.3},
        {"date":date(6),"provider":"codex","activeIntervals":1,"dailyDelta":1},
        {"date":date(0),"provider":"opencode","activeIntervals":2,"dailyTotals":{"积分":0.01}},
        {"date":date(7),"provider":"deepseek","activeIntervals":50},
        {"date":"bad-date","provider":"deepseek","activeIntervals":50},
        {"date":date(2),"provider":"deepseek","tokens":{"input":1}},
        {"date":date(1),"provider":"hidden","activeIntervals":50}
    ]});
    let quota = |left| {
        snap(json!([
            points("deepseek", 0.3, "CNY"),
            row("opencode", json!([window("5 小时", left)])),
            row("codex", json!([window("本周", 60.)]))
        ]))
    };
    let stale = prepare_activity(&history, Some((now - 7 * 86400) * 1000), now);
    let fresh = prepare_activity(&history, Some(now * 1000 - 10), now);
    let mut s = MenuSelector::default();
    assert_eq!(s.select(&cfg, &quota(89.), now)["providerID"], "deepseek");
    let startup = s.select_startup(&cfg, &quota(89.), &stale, now);
    assert_eq!(startup["providerID"], "codex");
    assert_eq!(startup["changes"]["lastActiveProvider"], "codex");
    let mut s = MenuSelector::default();
    assert_eq!(
        s.select_startup(&cfg, &quota(89.), &fresh, now)["providerID"],
        "opencode"
    );
    let mut s = MenuSelector::default();
    s.select(&cfg, &quota(89.), now);
    assert_eq!(
        s.select(&cfg, &quota(87.), now + 1)["providerID"],
        "opencode"
    );
    assert_eq!(
        s.select_startup(&cfg, &quota(87.), &stale, now + 2)["providerID"],
        "opencode"
    );
    let mut cfg = cfg;
    cfg["lastActiveProvider"] = json!("codex");
    let mut s = MenuSelector::default();
    assert_eq!(
        s.select_startup(&cfg, &quota(89.), &fresh, now)["providerID"],
        "codex"
    );
    cfg["lastActiveAt"] = json!(now - 7 * 86400);
    assert_eq!(
        MenuSelector::default().select_startup(&cfg, &quota(89.), &fresh, now)["providerID"],
        "opencode"
    );
    cfg["hiddenProviders"] = json!(["codex", "opencode"]);
    assert_eq!(
        MenuSelector::default().select_startup(&cfg, &quota(89.), &fresh, now)["providerID"],
        "deepseek"
    );
}
#[test]
fn old_feed_becomes_cached_without_another_usage_event() {
    let mut p = snap(json!([
        points("sample", 12., ""),
        points("codex", 12., ""),
        points("other", 3., "")
    ]));
    p["providers"][2]["cached"] = json!(true);
    let t = chrono::DateTime::parse_from_rfc3339(p["updatedAt"].as_str().unwrap())
        .unwrap()
        .timestamp();
    refresh_feed_age(&mut p, t + 900);
    assert!(p["providers"][0]["cached"].is_null());
    assert_eq!(p["providers"][2]["cached"], true);
    refresh_feed_age(&mut p, t + 901);
    assert_eq!(p["providers"][0]["cached"], true);
    assert!(p["providers"][1]["cached"].is_null());
    assert_eq!(p["providers"][2]["cached"], true);
    assert_eq!(p["providers"][0]["balance"], Value::Null);
    assert_eq!(p["providers"][0]["metrics"][0]["value"], 12.);
    assert_eq!(p["updatedAt"], "2026-12-29T08:00:00Z");
    refresh_feed_age(&mut Value::Null, t);
}
#[test]
fn risk_primary_are_distinct_and_currency_sensitive() {
    let c = default_config();
    let p = row("codex", json!([window("本周", 10.), window("5 小时", 90.)]));
    let info = provider_presentation(&c, &p);
    assert_eq!(info["primaryMetric"]["label"], "5 小时");
    assert_eq!(info["riskMetric"]["label"], "本周");
    assert_eq!(quota_percent_text(&c, 0.2), "<1");
    assert_eq!(quota_percent_text(&c, 99.6), ">99");
    assert_eq!(quota_percent_text(&c, 45.2), "45.2");
    for (currency, value, alert) in [("CNY", 2., true), ("USD", 2., false), ("USD", 0., true)] {
        let got = quota_alert(&c, &points("deepseek", value, currency));
        assert_eq!(got.is_some(), alert);
        assert!(got.is_none_or(|(_, s)| s.contains(currency)));
    }
    let m = json!({"kind":"percent","windowSeconds":1000,"resetAt":1500000,"usedPercent":80});
    assert_eq!(quota_pace(&m, "", 1000)["status"], "fast");
    assert!(quota_pace(&m, "", 1500).is_null());
}
#[test]
fn targeted_and_network_refresh_preserve_source_timestamp() {
    let cfg = default_config();
    let previous = snap(json!([
        row("codex", json!([window("本周", 25.)])),
        points("deepseek", 4., "CNY")
    ]));
    let mut failed = snap(
        json!([{"id":"deepseek","name":"DeepSeek","status":"error","error":"连接超时","metrics":[]}]),
    );
    failed["updatedAt"] = json!("2026-12-29T09:00:00Z");
    let m = merge_snapshot(&cfg, &previous, &failed, &["deepseek".into()]);
    assert_eq!(m["providers"][1]["cached"], true);
    assert_eq!(m["providers"][1]["sampledAt"], previous["updatedAt"]);
    assert_eq!(most_urgent(&cfg, &m), ["codex"]);
    assert_eq!(m["isOffline"], false);
    let mut old = snap(json!([points("deepseek", 20., "CNY")]));
    old["providers"][0]["sampledAt"] = json!("2026-12-29T06:30:00Z");
    let m = merge_snapshot(&cfg, &m, &old, &["deepseek".into()]);
    assert_eq!(remaining_number(&m["providers"][1]), Some(4.));
}
#[test]
fn widget_follows_service_order_and_per_service_observations() {
    let (dir, _, mut cfg) = config();
    cfg["providerOrder"] = json!(["workbuddy", "codex", "trae", "deepseek"]);
    cfg["hiddenProviders"] = json!(["trae"]);
    let mut w = points("workbuddy", 42., "积分");
    w["sampledAt"] = json!("2026-12-29T07:41:12.342Z");
    w["cached"] = json!(true);
    let first = points("deepseek", 0.1, "CNY");
    let snapshot = snap(json!([
        first,
        points("trae", 1., "积分"),
        w,
        row("codex", json!([window("本周", 43.)])),
        w
    ]));
    save_widget(dir.path(), &cfg, &snapshot).unwrap();
    let file = fs::read(dir.path().join("widget-values.json")).unwrap();
    let saved: Value = serde_json::from_slice(&file).unwrap();
    let rows = saved["providers"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["workbuddy", "codex", "deepseek"]
    );
    assert_eq!(rows[0]["sampledAt"], w["sampledAt"]);
    assert_eq!(rows[0]["cached"], true);
    assert_eq!(rows[1]["sampledAt"], snapshot["updatedAt"]);
}

#[test]
fn revisions_cache_and_widget_redaction() {
    let (d, _p, mut cfg) = config();
    let mut row = points("deepseek", 15., "CNY");
    cfg["providers"]["deepseek"]["activeAccount"] = json!("A");
    row["localAccountID"] = json!("A");
    row["token"] = json!("synthetic-sensitive");
    row["account"] = json!("fixture-account");
    let snap = snap(json!([row]));
    save_cache(d.path(), &snap).unwrap();
    let cached = load_cache(d.path(), &cfg).unwrap();
    assert_eq!(cached["providers"][0]["cached"], true);
    assert!(cached["providers"][0]["token"].is_null());
    save_widget(d.path(), &cfg, &snap).unwrap();
    assert!(!fs::read_to_string(d.path().join("widget-values.json"))
        .unwrap()
        .contains("fixture-account"));
    for k in ["selectionRevision", "quotaRevision"] {
        let mut c = cfg.clone();
        c["providers"]["deepseek"][k] = json!("changed");
        assert!(load_cache(d.path(), &c).unwrap().is_null());
    }
    let mut bad = snap.clone();
    bad["schema"] = json!(42);
    assert!(save_cache(d.path(), &bad).is_err());
}
#[test]
fn notification_acknowledged_only_on_success_and_forgery_rejected() {
    let (_d, p, cfg) = config();
    let cfg = save_config(&p, &cfg, &json!({"notifications.enabled":true})).unwrap();
    let mut c = cfg.clone();
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-29T08:00:00Z")
        .unwrap()
        .timestamp();
    let mut r = points("workbuddy", 4., "");
    r["subscriptionUntil"] = json!("2026-12-30T08:00:00Z");
    let s = snap(json!([r]));
    let sent = notification_candidates(&cfg, &s, now);
    assert_eq!(sent.as_array().unwrap().len(), 2);
    assert_eq!(notification_candidates(&cfg, &s, now), sent);
    for candidate in sent.as_array().unwrap() {
        c = mark_notified(&p, candidate).unwrap();
    }
    assert_eq!(notification_candidates(&c, &s, now), json!([]));
    assert_eq!(
        notification_candidates(&c, &s, now + 86400)[0]["kind"],
        "stale"
    );
    let mut forged = sent[0].clone();
    forged["path"] = json!("checkin.doubao.enabled");
    assert!(mark_notified(&p, &forged).is_err());
    assert_ne!(
        quota_dedupe_path("trae", "A"),
        quota_dedupe_path("trae", "B")
    );
}
#[test]
fn schedule_and_queued_work() {
    let mut s = RefreshScheduler::default();
    let cfg = default_config();
    s.record(&cfg, 1000, true);
    assert_eq!(s.next(), 1060);
    s.record(&cfg, 1060, false);
    assert_eq!(s.next(), 1120);
    assert!(s.full_due(1300));
    assert!(!s.on_open(1100, true, false, false));
    s.set_offline(true, 1100);
    assert_eq!(s.next(), 1130);
    assert!(!s.on_open(1200, false, true, false));
    let mut q = RefreshQueue::default();
    q.enqueue(&["trae".into()]);
    q.enqueue(&["codex".into()]);
    assert_eq!(q.take().unwrap(), ["codex", "trae"]);
    q.enqueue(&[]);
    q.enqueue(&["workbuddy".into()]);
    assert!(q.take().unwrap().is_empty());
}
#[test]
fn unrelated_provider_age_survives_every_partial_refresh() {
    let cfg = default_config();
    let previous = snap(json!([
        row("codex", json!([window("本周", 25.)])),
        points("deepseek", 4., "CNY")
    ]));
    let mut update = snap(json!([points("deepseek", 3., "CNY")]));
    update["updatedAt"] = json!("2026-12-30T09:00:00Z");
    let merged = merge_snapshot(&cfg, &previous, &update, &["deepseek".into()]);
    assert_eq!(merged["providers"][0]["sampledAt"], previous["updatedAt"]);
    assert_eq!(merged["providers"][1]["sampledAt"], update["updatedAt"]);
}
#[test]
fn invalid_samples_never_replace_a_valid_reading() {
    let cfg = default_config();
    let previous = snap(json!([points("deepseek", 4., "CNY")]));
    let invalid = snap(json!([{"id":"deepseek","name":"DeepSeek","status":"ok","metrics":false}]));
    let merged = merge_snapshot(&cfg, &previous, &invalid, &[]);
    assert_eq!(remaining_number(&merged["providers"][0]), Some(4.));
    assert_eq!(merged["providers"][0]["cached"], true);
}
#[test]
fn strict_attachment_of_credential_revision_and_legacy_fields() {
    let cfg = json!({"providers":{"claude":{"token":"old","accounts":[{"id":"acct","extra":true,"token":"old"}],"activeAccount":"acct"}}});
    let changed = account_candidate(
        &cfg,
        &json!({"op":"update","id":"acct","provider":"claude","credentials":{"token":"new"}}),
    )
    .unwrap();
    assert!(changed["providers"]["claude"]["accounts"][0]["token"].is_null());
    assert_eq!(changed["providers"]["claude"]["accounts"][0]["extra"], true);
    assert_eq!(changed["providers"]["claude"]["token"], "new");
}

#[test]
fn trae_edition_is_a_preference_not_an_account() {
    let (_, _, mut cfg) = config();
    assert!(accounts(&cfg, "trae").as_array().unwrap().is_empty());
    assert!(active_account(&cfg, "trae").is_null());
    let add =
        json!({"op":"add","provider":"trae","credentials":{"edition":"cn","token":"fixture"}});
    let next = account_candidate(&cfg, &add).unwrap();
    assert_eq!(accounts(&next, "trae").as_array().unwrap().len(), 1);
    for field in ["token", "account"] {
        cfg["providers"]["trae"][field] = json!("fixture");
        let next = account_candidate(&cfg, &add).unwrap();
        assert_eq!(accounts(&next, "trae").as_array().unwrap().len(), 2);
        cfg["providers"]["trae"][field] = json!(" ");
    }
    cfg["providers"]["trae"]["accounts"] =
        json!([{"id":"explicit","credentials":{"edition":"cn"}}]);
    assert_eq!(active_account(&cfg, "trae")["id"], "explicit");
}

#[test]
fn mirror_disagreement_blocks_old_values_until_reactivated() {
    let mut cfg = json!({"providers":{"claude":{"activeAccount":"A","token":"old","accounts":[{"id":"A","credentials":{"token":"current"}}]}}});
    let mut reading = row("claude", json!([window("本周", 20.)]));
    reading["localAccountID"] = json!("A");
    let snapshot = snap(json!([reading]));
    assert!(current_accounts(&cfg, &snapshot)["providers"]
        .as_array()
        .unwrap()
        .is_empty());
    cfg = account_candidate(&cfg, &json!({"op":"activate","provider":"claude","id":"A"})).unwrap();
    assert_eq!(cfg["providers"]["claude"]["token"], "current");
    assert!(cfg["providers"]["claude"]["quotaRevision"].is_string());
    assert!(current_accounts(&cfg, &snapshot)["providers"]
        .as_array()
        .unwrap()
        .is_empty());
    let same =
        account_candidate(&cfg, &json!({"op":"activate","provider":"claude","id":"A"})).unwrap();
    assert_eq!(
        same["providers"]["claude"]["quotaRevision"],
        cfg["providers"]["claude"]["quotaRevision"]
    );
}

#[test]
fn ambiguous_accounts_never_fall_back_to_another_user() {
    for p in [
        json!({"accounts":[{"id":"A"}],"activeAccount":"removed"}),
        json!({"accounts":[{"id":"A"}],"activeAccount":false}),
        json!({"accounts":[{"id":"A"}],"activeAccount":null}),
        json!({"accounts":[{"id":"A"},{"id":"A"}]}),
        json!({"accounts":[{"id":"A"},{"id":"A"}],"activeAccount":"A"}),
        json!({"accounts":[null,{"id":"B"}]}),
    ] {
        let cfg = json!({"providers":{"claude":p}});
        assert!(active_account(&cfg, "claude").is_null());
        assert!(!account_mirror_matches("claude", &p));
    }
    let cfg = json!({"providers":{"claude":{"accounts":[{"id":"A"},{"id":"B"}]}}});
    assert_eq!(active_account(&cfg, "claude")["id"], "A");
    assert!(account_mirror_matches(
        "claude",
        &cfg["providers"]["claude"]
    ));
}

#[test]
fn installed_clients_require_explicit_mode_and_one_guard_per_day() {
    let (_temp, path, cfg) = config();
    let requested = json!({"providers.trae.clientMode":"installed",
        "providers.workbuddy.clientMode":"installed", "checkin.hour":0});
    let cfg = save_config(&path, &cfg, &requested).unwrap();
    let now = chrono::Utc::now().timestamp();
    assert_eq!(checkin_status(&cfg, now)["due"], true);
    for id in ["trae", "workbuddy"] {
        let p = &cfg["providers"][id];
        assert!(installed_client(id, p));
        assert!(!installed_client("doubao", p));
        assert!(!installed_client("other", p));
        for (k, v) in [
            ("accounts", json!([])),
            ("activeAccount", json!("A")),
            ("token", json!("fixture")),
            ("cookie", json!("fixture")),
            ("token", json!(null)),
            ("clientMode", json!("manual")),
            ("clientMode", json!(true)),
        ] {
            let mut changed = p.clone();
            changed[k] = v;
            assert!(!installed_client(id, &changed));
        }
    }
    for bad in [json!(null), json!([]), json!("off"), json!(false)] {
        let mut malformed = cfg.clone();
        malformed["checkin"] = bad;
        assert_eq!(checkin_status(&malformed, now)["due"], false);
    }
    let disabled = validate_settings(
        &cfg,
        &json!({"providers.trae.enabled":false,"providers.workbuddy.enabled":false}),
    )
    .unwrap();
    assert_eq!(checkin_status(&disabled, now)["due"], false);
    let manual = validate_settings(
        &cfg,
        &json!({"providers.trae.clientMode":"manual","providers.workbuddy.clientMode":"manual"}),
    )
    .unwrap();
    assert_eq!(checkin_status(&manual, now)["due"], false);
    let report = run_checkin(&path, "background", |_, ids, guard| {
        assert_eq!(ids, &["trae", "workbuddy"]);
        assert!(!guard("other"));
        for id in ids {
            assert!(guard(id));
            assert!(!guard(id));
        }
        Ok(json!({"results":[]}))
    })
    .unwrap();
    assert_eq!(report["results"][0]["status"], "failed");
    assert_eq!(report["results"][1]["status"], "failed");
    assert_eq!(
        checkin_status(&read_config(&path).unwrap(), now)["due"],
        false
    );
    run_checkin(&path, "manual", |_, _, _| panic!("cannot repeat a claim")).unwrap();
}
#[test]
fn installed_agent_cannot_report_success_without_a_claim_reservation() {
    let (_temp, path, cfg) = config();
    save_config(
        &path,
        &cfg,
        &json!({"providers.workbuddy.clientMode":"installed",
        "providers.trae.enabled":false,"checkin.hour":0}),
    )
    .unwrap();
    let report = run_checkin(&path, "auto", |_, _, _| {
        Ok(json!({
            "results":[{"provider":"workbuddy","status":"ok","points":100,"streak":99}]
        }))
    })
    .unwrap();
    assert_eq!(report["results"][0]["status"], "failed");
    assert!(report["results"][0]["points"].is_null());
    assert_eq!(read_config(&path).unwrap()["checkin"]["workbuddyStreak"], 0);
    let report = run_checkin(&path, "manual", |_, _, guard| {
        assert!(guard("workbuddy"));
        Ok(json!({"results":[{"provider":"workbuddy","status":"ok","points":7}]}))
    })
    .unwrap();
    assert_eq!(report["results"][0]["status"], "ok");
}
#[test]
fn removing_last_account_never_silently_switches_to_installed_login() {
    for (id, fields) in [
        ("trae", json!({"edition":"cn","token":"fixture"})),
        ("workbuddy", json!({"token":"fixture"})),
        ("codex", json!({"useLocalLogin":true})),
    ] {
        let (_dir, path, mut cfg) = config();
        let opt_in = json!({(format!("providers.{id}.clientMode")):"installed"});
        if id != "codex" {
            cfg = save_config(&path, &cfg, &opt_in).unwrap();
        }
        let cfg = update_account(
            &path,
            &cfg,
            &json!({"op":"add","provider":id,"id":"fixture","credentials":fields}),
        )
        .unwrap();
        assert!(!installed_client(id, &cfg["providers"][id]));
        let cfg = update_account(
            &path,
            &cfg,
            &json!({"op":"remove","provider":id,"id":"fixture"}),
        )
        .unwrap();
        let p = &cfg["providers"][id];
        assert!(!installed_client(id, p));
        assert!(active_account(&cfg, id).is_null());
        if id == "codex" {
            assert_eq!(p["useLocalLogin"], false);
            assert!(p.get("clientMode").is_none());
            assert!(validate_settings(&cfg, &opt_in).is_err());
        } else {
            assert_eq!(p["clientMode"], "manual");
            assert!(p.get("accounts").is_none());
            assert!(p.get("activeAccount").is_none());
            let cfg = save_config(&path, &cfg, &opt_in).unwrap();
            assert!(installed_client(id, &cfg["providers"][id]));
        }
    }
}

#[test]
fn legacy_mirror_rules_support_local_login_and_reject_ambiguity() {
    for p in [
        json!({"token":"one"}),
        json!({"authPath":"/fixture","accounts":[{"authPath":"/fixture"}]}),
        json!({"authPath":"/fixture","useLocalLogin":true,"accounts":[{"credentials":{"authPath":"/fixture"}}]}),
        json!({"activeAccount":"A","token":"one","accounts":[{"id":"A","credentials":{"token":"one"}}]}),
    ] {
        assert!(account_mirror_matches("codex", &p));
    }
    for p in [
        json!({"activeAccount":"missing","accounts":[{"id":"different"}]}),
        json!({"activeAccount":"A","accounts":[{"id":"A"},{"id":"A"}]}),
        json!({"activeAccount":"A","token":"one","accounts":[{"id":"A","credentials":{"token":"two"}}]}),
        json!({"authPath":"/fixture","useLocalLogin":false,"accounts":[{"credentials":{"authPath":"/fixture"}}]}),
        json!({"accounts":[{"credentials":false}]}),
    ] {
        assert!(!account_mirror_matches("codex", &p));
    }
    let mut op = json!({"apiKey":"one","cookie":"two","mode":"zen","accounts":[{"credentials":{"apiKey":"one","cookie":"two","mode":"zen"}}]});
    assert!(account_mirror_matches("opencode", &op));
    op["mode"] = json!("go");
    assert!(!account_mirror_matches("opencode", &op));
}

#[test]
fn editing_an_inactive_wallet_does_not_reuse_its_previous_history_identity() {
    let cfg = json!({"providers":{"claude":{"activeAccount":"A","quotaRevision":"legacy","token":"first","accounts":[
        {"id":"A","credentials":{"token":"first"}},{"id":"B","credentials":{"token":"second"}}
    ]}}});
    let change = |cfg: &Value, id: &str| {
        account_candidate(cfg, &json!({"op":"activate","provider":"claude","id":id})).unwrap()
    };
    let rev = |cfg: &Value| cfg["providers"]["claude"]["quotaRevision"].clone();
    let old_b = change(&cfg, "B");
    let a = change(&old_b, "A");
    assert_eq!(rev(&cfg), rev(&a));
    let edit = account_candidate(&a,&json!({"op":"update","provider":"claude","id":"B","label":"New","credentials":{"token":"different"}})).unwrap();
    assert_eq!(rev(&edit), rev(&cfg));
    let b = change(&edit, "B");
    assert_ne!(rev(&b), rev(&old_b));
    assert_eq!(rev(&b), rev(&change(&change(&b, "A"), "B")));
    assert_eq!(rev(&a), rev(&change(&b, "A")));
    let rename = account_candidate(
        &b,
        &json!({"op":"update","provider":"claude","id":"B","label":"Lab"}),
    )
    .unwrap();
    assert_eq!(rev(&rename), rev(&b));
}

#[test]
fn audit_implicit_first_wallet_is_preserved_during_a_b_a() {
    let d = tempfile::tempdir().unwrap();
    let mut cfg = json!({"providers":{"deepseek":{"apiKey":"fixture-a","accounts":[
      {"id":"A","credentials":{"apiKey":"fixture-a"}},{"id":"B","credentials":{"apiKey":"fixture-b"}}
    ]}}});
    for (n, (id, v)) in [("", 100), ("", 90), ("B", 50), ("A", 80)]
        .into_iter()
        .enumerate()
    {
        if !id.is_empty() {
            cfg = account_candidate(
                &cfg,
                &json!({"provider":"deepseek","op":"activate","id":id}),
            )
            .unwrap();
        }
        let p = &cfg["providers"]["deepseek"];
        assert!(account_mirror_matches("deepseek", p));
        let mut row = points("deepseek", v as f64, "CNY");
        row["localAccountID"] = json!(aqb_data::local_account_id(p));
        row["balance"] = json!(v);
        row["selectionRevision"] = p["selectionRevision"].clone();
        let mut s = snap(json!([row]));
        s["updatedAt"] = json!(chrono::Local::now()
            .date_naive()
            .and_hms_opt(0, 0, n as u32)
            .unwrap()
            .and_local_timezone(chrono::Local)
            .earliest()
            .unwrap()
            .to_rfc3339());
        aqb_data::record(d.path(), &s, &cfg).unwrap();
        let history = aqb_data::load_history(d.path()).unwrap();
        let usage = aqb_data::spending(d.path(), &s).unwrap();
        assert_eq!(usage["deepseek"], [0., 10., 0., 20.][n]);
        assert_eq!(
            history["entries"][0]["dailyTotals"]["CNY"]
                .as_f64()
                .unwrap_or(0.),
            [0., 10., 10., 20.][n]
        );
    }
    let altered=account_candidate(&cfg,&json!({"provider":"deepseek","op":"update","id":"A","credentials":{"apiKey":"fixture-changed"}})).unwrap();
    assert!(!aqb_data::local_account_id(&altered["providers"]["deepseek"]).is_empty());
}
#[test]
fn audit_removing_last_legacy_account_invalidates_its_cached_balance() {
    for (id, p) in [
        ("deepseek", json!({"apiKey":"fixture"})),
        ("workbuddy", json!({"token":"fixture"})),
        ("claude", json!({"token":"fixture"})),
    ] {
        let cfg = json!({"providers":{(id):p}});
        let before = snap(json!([points(id, 42., "CNY")]));
        let next =
            account_candidate(&cfg, &json!({"provider":id,"op":"remove","id":"default"})).unwrap();
        assert_eq!(accounts(&next, id), json!([]));
        assert_eq!(current_accounts(&next, &before)["providers"], json!([]));
    }
}

#[test]
fn switch_requires_measured_quota_even_for_a_warning() {
    let (_dir, path, mut cfg) = config();
    cfg["providers"]["trae"] = json!({
        "activeAccount":"A", "token":"fixture-a", "edition":"cn",
        "accounts":[
            {"id":"A","credentials":{"token":"fixture-a","edition":"cn"}},
            {"id":"B","credentials":{"token":"fixture-b","edition":"cn"}}
        ]
    });
    fs::write(&path, cfg.to_string()).unwrap();
    let attempt = |metric: Value| {
        let next = AccountSwitch::prepare(&cfg, "trae", "B").unwrap();
        let mut sample = row("trae", json!([metric]));
        sample["status"] = json!("warn");
        sample["localAccountID"] = json!("B");
        sample["selectionRevision"] =
            next.query(&cfg)["providers"]["trae"]["selectionRevision"].clone();
        sample["sampledAt"] = json!(chrono::Utc::now().to_rfc3339());
        next.commit(&path, &sample)
    };
    for placeholder in [
        json!({"kind":"text","label":"积分","value":"未返回积分"}),
        json!({"kind":"credit","label":"积分","value":"0"}),
        json!({"kind":"credit","label":"积分","value":-1}),
        json!({"kind":"percent","label":"本周"}),
    ] {
        assert!(attempt(placeholder).is_err());
        assert_eq!(read_config(&path).unwrap(), cfg);
    }
    let zero = json!({"kind":"credit","label":"积分","value":0});
    let committed = attempt(zero).unwrap();
    assert_eq!(committed["providers"]["trae"]["activeAccount"], "B");
}
