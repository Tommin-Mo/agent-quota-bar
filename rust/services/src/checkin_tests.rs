use super::*;
use std::fs;
use tempfile::TempDir;
fn fixed(s: &str) -> i64 {
    unix(&json!(s)).unwrap()
}
const NOW: &str = "2026-12-29T01:10:00Z";
fn setup() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let mut cfg = default_config();
    cfg["providers"]["trae"]["token"] = json!("fixture");
    cfg["providers"]["trae"]["deviceId"] = json!("fixture");
    cfg["providers"]["workbuddy"]["token"] = json!("fixture");
    cfg["checkin"]["auto"] = json!(false);
    cfg["providers"]["doubao"]["cookie"] = json!("fixture=placeholder");
    cfg["checkin"]["doubao"] = json!({"enabled":true,"start":"2026-12-29"});
    fs::write(&path, cfg.to_string()).unwrap();
    (dir, path)
}
fn no(_: &Value, _: &[String], _: &dyn Fn(&str) -> bool) -> ServiceResult {
    panic!("unexpected checkin")
}
#[test]
fn malformed_schedules_cannot_dispatch_a_background_checkin() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["auto"] = json!(true);
    for h in [json!(24), json!(-1), json!("9"), json!(5.1), Value::Null] {
        cfg["checkin"]["hour"] = h;
        fs::write(&path, cfg.to_string()).unwrap();
        for mode in ["auto", "background"] {
            let r = run_with_clock(&path, mode, &|| t, &mut no).unwrap();
            assert_eq!(r["skipped"], "disabled");
        }
        assert_eq!(read_config(&path).unwrap(), cfg);
    }
}
#[test]
fn only_supported_clients_appear_in_claims_and_receipts() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let r=run_with_clock(&path,"manual",&||t,&mut |_,only,guard|{
        assert_eq!(only,["trae","workbuddy"]);assert!(guard("trae"));assert!(!guard("doubao"));
        Ok(json!({"results":[{"provider":"trae","status":"already"},{"provider":"workbuddy","status":"ok","points":10,"streak":7}]}))
    }).unwrap();
    assert_eq!(r["refresh"], true);
    run_with_clock(&path, "manual", &|| t, &mut no).unwrap();
    run_with_clock(&path, "background", &|| t, &mut no).unwrap();
    let cfg = read_config(&path).unwrap();
    let status = checkin_status(&cfg, t);
    assert_eq!(status["completed"], true);
    assert_eq!(status["results"]["trae"], "已签到");
    assert_eq!(cfg["checkin"]["workbuddyStreak"], 7);
    assert!(!status.to_string().contains("doubao"));
    assert_eq!(status["statusText"], "Trae 已签 · WorkBuddy +10");
    assert!(next_check(&cfg, t) >= t + 900);
}
#[test]
fn failed_provider_retries_only_after_cooldown_with_no_raw_errors() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    save_config(
        &path,
        &read_config(&path).unwrap(),
        &json!({"checkin.auto":true,"checkin.hour":0}),
    )
    .unwrap();
    let r=run_with_clock(&path,"auto",&||t,&mut|_,_,_|Ok(json!({"results":[{"provider":"trae","status":"ok"},{"provider":"workbuddy","status":"failed","message":"synthetic-error-payload"}]}))).unwrap();
    assert_eq!(r["refresh"], false);
    assert!(!fs::read_to_string(&path)
        .unwrap()
        .contains("synthetic-error-payload"));
    let r = run_with_clock(&path, "auto", &|| t + 1200, &mut no).unwrap();
    assert_eq!(r["skipped"], "cooldown");
    run_with_clock(&path, "auto", &|| t + 1800, &mut |_, ids, _| {
        assert_eq!(ids, ["workbuddy"]);
        Ok(json!({"results":[{"provider":"workbuddy","status":"inactive"}]}))
    })
    .unwrap();
    let cfg = read_config(&path).unwrap();
    let status = checkin_status(&cfg, t + 1800);
    assert_eq!(status["completed"], true);
    assert_eq!(status["results"]["trae"], "已签到");
    assert_eq!(status["results"]["workbuddy"], "无签到");
}
#[test]
fn mixed_receipt_summary_expires_at_local_midnight() {
    let (_dir, path) = setup();
    let t = Local
        .with_ymd_and_hms(2026, 12, 29, 23, 59, 59)
        .earliest()
        .unwrap()
        .timestamp();
    run_with_clock(&path, "manual", &|| t, &mut |_, _, guard| {
        assert!(guard("trae"));
        Ok(json!({"results":[
            {"provider":"trae","status":"ok","points":10},
            {"provider":"workbuddy","status":"failed"}
        ]}))
    })
    .unwrap();
    let mut cfg = read_config(&path).unwrap();
    let summary = "Trae +10 · WorkBuddy 失败";
    assert_eq!(checkin_status(&cfg, t)["statusText"], summary);
    let next = checkin_status(&cfg, t + 1);
    assert_eq!(next["statusText"], "今日待签到");
    assert_eq!(next["results"]["trae"], "待签到");
    assert_eq!(next["results"]["workbuddy"], "待签到");
    assert_eq!(next["canClaim"], true);

    // A new attempt can start before it replaces yesterday's receipt.
    cfg["checkin"]["lastAttempt"] = json!(iso(t + 1));
    assert_eq!(checkin_status(&cfg, t + 1)["statusText"], "今日待签到");
    // Older reports lack resultDate but have a timestamp for the attempt.
    cfg["checkin"].as_object_mut().unwrap().remove("resultDate");
    cfg["checkin"]["lastAttempt"] = json!(iso(t));
    assert_eq!(checkin_status(&cfg, t)["results"]["trae"], "结果待确认");
    cfg["checkin"].as_object_mut().unwrap().remove("claimDates");
    assert_eq!(checkin_status(&cfg, t)["statusText"], summary);
    assert_eq!(checkin_status(&cfg, t + 1)["statusText"], "今日待签到");
}

#[test]
fn revoked_login_does_not_write_old_result() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let r = run_with_clock(&path, "manual", &|| t, &mut |cfg, _, guard| {
        save_config(&path, cfg, &json!({"providers.trae.enabled":false}))?;
        assert!(!guard("trae"));
        Ok(json!({"results":[]}))
    });
    assert!(r.is_err());
    assert_eq!(read_config(&path).unwrap()["checkin"]["lastDate"], "");
}
#[test]
fn scheduled_time_respects_local_days() {
    let t = Local
        .with_ymd_and_hms(2026, 12, 29, 7, 0, 0)
        .earliest()
        .unwrap()
        .timestamp();
    let mut cfg = default_config();
    cfg["providers"]["workbuddy"]["token"] = json!("fixture");
    assert_eq!(next_check(&cfg, t), t + 2 * 3600 + 60);
    assert_eq!(next_check(&cfg, t + 7200), t + 8100);
    cfg["checkin"]["lastDate"] = json!(day(t));
    assert_eq!(next_check(&cfg, t), t + 86400 + 7200 + 60);
    cfg["checkin"]["lastSummary"] = json!("Trae 失败");
    assert_eq!(checkin_status(&cfg, t)["completed"], false);
}
#[test]
fn due_and_timer_skip_unconfigured_accounts_active_cooldown_and_sent_claims() {
    let t = Local
        .with_ymd_and_hms(2026, 12, 29, 10, 0, 0)
        .earliest()
        .unwrap()
        .timestamp();
    let mut cfg = default_config();
    assert_eq!(checkin_status(&cfg, t)["due"], false);
    assert!(next_check(&cfg, t) > t + 3600);
    cfg["providers"]["workbuddy"]["token"] = json!("fixture");
    assert_eq!(checkin_status(&cfg, t)["due"], true);
    cfg["checkin"]["lastAttempt"] = json!(iso(t - 60));
    assert_eq!(checkin_status(&cfg, t)["due"], false);
    assert_eq!(next_check(&cfg, t), t + 1740);
    cfg["checkin"]["claimDates"] = json!({"workbuddy":day(t)});
    assert_eq!(checkin_status(&cfg, t + 1800)["due"], false);
    assert!(next_check(&cfg, t) > t + 3600);
}

#[test]
fn sent_claim_is_single_use_and_unknown_outcomes_are_retained() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    run_with_clock(&path, "manual", &|| t, &mut |_, _, guard| {
        assert!(guard("trae"));
        assert!(!guard("trae"));
        assert!(guard("workbuddy"));
        assert!(!guard("workbuddy"));
        Err("connection interrupted".into())
    })
    .unwrap();
    run_with_clock(&path, "manual", &|| t, &mut no).unwrap();
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["auto"] = json!(true);
    cfg["checkin"]["hour"] = json!(0);
    fs::write(&path, cfg.to_string()).unwrap();
    run_with_clock(&path, "auto", &|| t + 1800, &mut no).unwrap();
    let status = checkin_status(&cfg, t);
    assert_eq!(status["completed"], false);
    assert_eq!(status["results"]["trae"], "结果待确认");
    run_with_clock(&path, "auto", &|| t + 86400, &mut |_, ids, guard| {
        assert_eq!(ids, ["trae", "workbuddy"]);
        assert!(guard("trae"));
        Ok(json!({"results":[]}))
    })
    .unwrap();
}
#[test]
fn old_doubao_only_receipt_does_not_settle_other_clients() {
    for migrate in [false, true] {
        for reserved in [false, true] {
            let (_dir, path) = setup();
            let t = fixed(NOW);
            let mut cfg = read_config(&path).unwrap();
            let c = &mut cfg["checkin"];
            c["hour"] = json!(0);
            c["auto"] = json!(true);
            c["resultDate"] = json!(day(t));
            c["lastDate"] = json!(day(t));
            c["lastSummary"] = json!("豆包 已签");
            c["results"] = json!({"doubao":"already"});
            if reserved {
                c["claimDates"] = json!({"trae":day(t)});
            }
            fs::write(&path, cfg.to_string()).unwrap();
            if migrate {
                cfg = load_config(&path).unwrap();
            }
            let status = checkin_status(&cfg, t);
            assert_eq!(status["completed"], false, "migration={migrate}");
            assert_eq!(status["due"], true);
            let mut called = false;
            run_with_clock(&path,"background",&||t,&mut |_,ids,guard| {
                called = true;
                assert_eq!(ids.contains(&"trae".into()),!reserved);
                assert!(ids.contains(&"workbuddy".into()));
                assert_eq!(guard("trae"),!reserved);
                assert!(!guard("doubao"));
                assert!(guard("workbuddy"));
                Ok(json!({"results":[{"provider":"trae","status":"already"},{"provider":"workbuddy","status":"already"}]}))
            }).unwrap();
            assert!(called);
            run_with_clock(&path, "manual", &|| t, &mut no).unwrap();
        }
    }
}

#[test]
fn partial_or_undated_legacy_data_never_clears_a_shared_receipt() {
    let t = fixed(NOW);
    for results in [
        json!({}),
        json!({"doubao":""}),
        json!({"doubao":"ok","trae":"ok","workbuddy":"already"}),
        Value::Null,
    ] {
        let (_dir, path) = setup();
        let mut cfg = read_config(&path).unwrap();
        cfg["checkin"]["lastDate"] = json!(day(t));
        cfg["checkin"]["resultDate"] = json!(day(t));
        cfg["checkin"]["results"] = results;
        fs::write(&path, cfg.to_string()).unwrap();
        for candidate in [cfg, load_config(&path).unwrap()] {
            assert_eq!(candidate["checkin"]["lastDate"], day(t));
            assert_eq!(checkin_status(&candidate, t)["canClaim"], false);
        }
        run_with_clock(&path, "manual", &|| t, &mut no).unwrap();
    }
}

#[test]
fn upgrade_retires_opt_in_but_preserves_receipts_and_the_quota_account() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["doubao"]["date"] = json!("2026-12-29");
    cfg["checkin"]["doubao"]["revision"] = json!("old");
    cfg["checkin"]["claimDates"] = json!({"trae":day(t),"doubao":"2026-12-29"});
    cfg["checkin"]["resultOwners"] = json!({"trae":["",""],"doubao":["","old"]});
    cfg["checkin"]["doubao"]["state"] = json!("pending");
    cfg["checkin"]["auto"] = json!(true);
    cfg["checkin"]["hour"] = json!(0);
    cfg["checkin"]["resultDate"] = json!(day(t));
    cfg["checkin"]["lastSummary"] = json!("Trae 已签 · WorkBuddy 失败 · 豆包 未领取");
    cfg["checkin"]["results"] = json!({"trae":"already","workbuddy":"failed","doubao":"failed"});
    fs::write(&path, cfg.to_string()).unwrap();
    let cfg = load_config(&path).unwrap();
    assert_eq!(
        cfg["checkin"]["doubao"],
        json!({"date":"2026-12-29","state":"pending"})
    );
    assert_eq!(cfg["checkin"]["claimDates"], json!({"trae":day(t)}));
    assert_eq!(cfg["checkin"]["resultOwners"], json!({"trae":["",""]}));
    assert_eq!(
        cfg["checkin"]["results"],
        json!({"trae":"already","workbuddy":"failed"})
    );
    assert_eq!(cfg["checkin"]["lastSummary"], "Trae 已签 · WorkBuddy 失败");
    assert_eq!(cfg["providers"]["doubao"]["cookie"], "fixture=placeholder");
    assert_eq!(load_config(&path).unwrap(), cfg);
    run_with_clock(&path, "background", &|| t, &mut |_, ids, guard| {
        assert_eq!(ids, ["workbuddy"]);
        assert!(!guard("trae"));
        assert!(!guard("doubao"));
        Ok(json!({"results":[{"provider":"workbuddy","status":"already"}]}))
    })
    .unwrap();
    run_with_clock(&path, "background", &|| t + 2, &mut no).unwrap();
}

#[test]
fn no_configured_auto_accounts_do_not_trigger_work_or_disk_writes() {
    let (_dir, path) = setup();
    let mut cfg = default_config();
    cfg["checkin"]["hour"] = json!(0);
    cfg["providers"]["trae"]["token"] = json!("fixture");
    cfg["providers"]["workbuddy"]["cookie"] = json!("fixture");
    fs::write(&path, cfg.to_string()).unwrap();
    let t = fixed(NOW);
    for mode in ["auto", "background"] {
        let report = run_with_clock(&path, mode, &|| t, &mut no).unwrap();
        assert_eq!(report["skipped"], "no-eligible-provider");
    }
    assert_eq!(read_config(&path).unwrap(), cfg);
}

#[test]
fn mismatched_accounts_never_reach_a_claim_callback() {
    let (_dir, path) = setup();
    let mut cfg = read_config(&path).unwrap();
    cfg["providers"]["workbuddy"]["enabled"] = json!(false);
    cfg["providers"]["trae"]["accounts"] = json!([{"id":"active","credentials":{"edition":"cn","token":"different","deviceId":"fixture"}}]);
    cfg["providers"]["trae"]["activeAccount"] = json!("active");
    cfg["checkin"]["auto"] = json!(true);
    cfg["checkin"]["hour"] = json!(0);
    fs::write(&path, cfg.to_string()).unwrap();
    let t = fixed(NOW);
    for mode in ["manual", "auto"] {
        let report = run_with_clock(&path, mode, &|| t, &mut no).unwrap();
        assert_eq!(report["skipped"], "no-eligible-provider");
    }
    assert_eq!(checkin_status(&cfg, t)["results"]["trae"], "请重新选择账户");
}
#[test]
fn overlapping_jobs_do_not_queue_a_second_claim() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let before = read_config(&path).unwrap();
    let _foreground = files::lock(&path, ".checkin.flock", false).unwrap();
    for mode in ["manual", "auto", "background"] {
        assert!(run_with_clock(&path, mode, &|| t, &mut no).is_err());
    }
    assert_eq!(read_config(&path).unwrap(), before);
}

#[test]
fn upgrade_removes_an_unused_opt_in_without_affecting_other_preferences() {
    let (_dir, path) = setup();
    let mut old = read_config(&path).unwrap();
    old["checkin"]["claimDates"] = json!({"workbuddy":"2026-12-28"});
    fs::write(&path, old.to_string()).unwrap();
    let loaded = load_config(&path).unwrap();
    assert!(loaded["checkin"].get("doubao").is_none());
    let saved = save_config(&path, &old, &json!({"appearance":"dark"})).unwrap();
    assert_eq!(saved["checkin"], loaded["checkin"]);
    assert_eq!(saved["checkin"]["claimDates"], old["checkin"]["claimDates"]);
    assert_eq!(saved["providers"], old["providers"]);
}

#[test]
fn manual_control_excludes_missing_disabled_or_reserved_accounts() {
    let t = fixed(NOW);
    let mut cfg = default_config();
    assert_eq!(checkin_status(&cfg, t)["canClaim"], false);
    cfg["providers"]["workbuddy"]["clientMode"] = json!("installed");
    cfg["checkin"]["auto"] = json!(false);
    assert_eq!(checkin_status(&cfg, t)["canClaim"], true);
    cfg["providers"]["workbuddy"]["enabled"] = json!(false);
    let status = checkin_status(&cfg, t);
    assert_eq!(status["canClaim"], false);
    assert_eq!(status["results"]["workbuddy"], "已停用");
    cfg["providers"]["workbuddy"]["enabled"] = json!(true);
    cfg["checkin"]["claimDates"]["workbuddy"] = json!(day(t));
    let status = checkin_status(&cfg, t);
    assert_eq!(status["canClaim"], false);
    assert_eq!(status["results"]["workbuddy"], "结果待确认");
}
#[test]
fn switching_wallet_preserves_one_per_day_without_misattributing_the_reward() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    run_with_clock(&path,"manual",&||t,&mut |_,_,guard|{
        assert!(guard("workbuddy"));
        Ok(json!({"results":[{"provider":"trae","status":"already"},{"provider":"workbuddy","status":"ok","points":10}]}))
    }).unwrap();
    let original = read_config(&path).unwrap();
    let mut cfg = original.clone();
    cfg["providers"]["workbuddy"]["quotaRevision"] = json!("changed-wallet");
    fs::write(&path, cfg.to_string()).unwrap();
    let status = checkin_status(&cfg, t);
    assert_eq!(status["results"]["workbuddy"], "其他账户已处理");
    assert_eq!(status["results"]["trae"], "已签到");
    assert!(!text(&status, "statusText").contains("+10"));
    assert_eq!(status["canClaim"], false);
    assert_eq!(status["completed"], false);
    run_with_clock(&path, "manual", &|| t, &mut no).unwrap();
    assert_eq!(
        checkin_status(&original, t)["results"]["workbuddy"],
        "已签到"
    );
    assert_eq!(checkin_status(&cfg, t + 86400)["canClaim"], true);
}
#[test]
fn a_legacy_receipt_gets_bound_before_reconnection() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["resultDate"] = json!(day(t));
    cfg["checkin"]["lastDate"] = json!(day(t));
    cfg["checkin"]["results"] = json!({"workbuddy":"ok","trae":"already"});
    fs::write(&path, cfg.to_string()).unwrap();
    let reconnected = save_config(
        &path,
        &cfg,
        &json!({"providers.workbuddy.token":"new-fixture"}),
    )
    .unwrap();
    let status = checkin_status(&reconnected, t);
    assert_eq!(status["results"]["workbuddy"], "其他账户已处理");
    assert_eq!(status["results"]["trae"], "已签到");
    assert_eq!(status["canClaim"], false);
    assert!(!reconnected["checkin"].to_string().contains("fixture"));
}

#[test]
fn new_service_can_claim_after_a_single_service_receipt() {
    for mode in ["manual", "auto", "background"] {
        let (_dir, path) = setup();
        let t = Local
            .with_ymd_and_hms(2026, 12, 29, 12, 0, 0)
            .earliest()
            .unwrap()
            .timestamp();
        let mut cfg = read_config(&path).unwrap();
        cfg["providers"]["workbuddy"]["enabled"] = json!(false);
        cfg["checkin"]["auto"] = json!(true);
        fs::write(&path, cfg.to_string()).unwrap();
        run_with_clock(&path, "manual", &|| t, &mut |_, ids, guard| {
            assert_eq!(ids, ["trae"]);
            assert!(guard("trae"));
            Ok(json!({"results":[{"provider":"trae","status":"ok"}]}))
        })
        .unwrap();
        let first = read_config(&path).unwrap();
        assert_eq!(checkin_status(&first, t)["completed"], true);
        let cfg = save_config(&path, &first, &json!({"providers.workbuddy.enabled":true})).unwrap();
        assert_eq!(checkin_status(&cfg, t)["due"], false);
        let now = t + COOLDOWN;
        let status = checkin_status(&cfg, now);
        assert_eq!(status["completed"], false);
        assert_eq!(status["due"], true);
        assert_eq!(status["canClaim"], true);
        assert_eq!(status["results"]["trae"], "已签到");
        assert_eq!(status["results"]["workbuddy"], "待签到");
        run_with_clock(&path, mode, &|| now, &mut |_, ids, guard| {
            assert_eq!(ids, ["workbuddy"]);
            assert!(!guard("trae"));
            assert!(guard("workbuddy"));
            assert!(!guard("workbuddy"));
            Ok(json!({"results":[{"provider":"workbuddy","status":"ok"}]}))
        })
        .unwrap();
        let after = read_config(&path).unwrap();
        assert_eq!(
            after["checkin"]["results"],
            json!({"trae":"ok","workbuddy":"ok"})
        );
        assert_eq!(
            after["checkin"]["claimDates"]["trae"],
            first["checkin"]["claimDates"]["trae"]
        );
        assert_eq!(checkin_status(&after, now)["completed"], true);
        run_with_clock(&path, "manual", &|| now, &mut no).unwrap();
    }
}

#[test]
fn clock_rollback_ignores_future_attempt_but_not_receipts_or_reservations() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["auto"] = json!(true);
    cfg["checkin"]["hour"] = json!(0);
    cfg["checkin"]["lastAttempt"] = json!(iso(t + 72 * 3600));
    assert_eq!(checkin_status(&cfg, t)["due"], true);
    for (key, date) in [
        ("lastDate", day(t)),
        ("lastDate", day(t + 86400)),
        ("resultDate", day(t + 86400)),
    ] {
        let mut receipt = cfg.clone();
        receipt["checkin"][key] = json!(date);
        fs::write(&path, receipt.to_string()).unwrap();
        let state = checkin_status(&receipt, t);
        assert_eq!(state["due"], false);
        assert_eq!(state["canClaim"], false);
        for mode in ["manual", "auto", "background"] {
            run_with_clock(&path, mode, &|| t, &mut no).unwrap();
        }
        assert_eq!(read_config(&path).unwrap(), receipt);
    }
    cfg["checkin"]["claimDates"]["trae"] = json!(day(t + 86400));
    fs::write(&path, cfg.to_string()).unwrap();
    run_with_clock(&path, "auto", &|| t, &mut |_, ids, guard| {
        assert_eq!(ids, ["workbuddy"]);
        assert!(!guard("trae"));
        assert!(guard("workbuddy"));
        Ok(json!({"results":[{"provider":"workbuddy","status":"ok"}]}))
    })
    .unwrap();
    let after = read_config(&path).unwrap();
    assert_eq!(
        after["checkin"]["claimDates"]["trae"],
        cfg["checkin"]["claimDates"]["trae"]
    );
    run_with_clock(&path, "manual", &|| t, &mut no).unwrap();
}

#[test]
fn crossing_midnight_revokes_a_pending_grant_for_either_client() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let now = Cell::new(t);
    run_with_clock(&path, "manual", &|| now.get(), &mut |_, ids, guard| {
        assert_eq!(ids, ["trae", "workbuddy"]);
        now.set(t + 86400);
        assert!(!guard("trae"));
        assert!(!guard("workbuddy"));
        Err("expired".into())
    })
    .unwrap();
    assert!(read_config(&path).unwrap()["checkin"]["claimDates"].is_null());
}

#[test]
fn first_account_card_keeps_the_single_account_receipt() {
    let t = fixed(NOW);
    let mut cfg = default_config();
    cfg["checkin"]["resultDate"] = json!(day(t));
    cfg["checkin"]["results"] = json!({"workbuddy":"already"});
    cfg["checkin"]["resultOwners"] = json!({"workbuddy":["","revision"]});
    let p = json!({"activeAccount":"default","quotaRevision":"revision","accounts":[{"id":"default","fromSingleAccount":true}]});
    cfg["providers"]["workbuddy"] = p;
    let state = |c: &Value| checkin_status(c, t)["results"]["workbuddy"].clone();
    assert_eq!(state(&cfg), "已签到");
    cfg["providers"]["workbuddy"]["accounts"][0]["fromSingleAccount"] = json!(false);
    assert_eq!(state(&cfg), "其他账户已处理");
}

#[test]
fn a_changed_sibling_cannot_overwrite_or_discard_the_other_receipt() {
    let t = fixed(NOW);
    for reserved in [false, true] {
        let (_dir, path) = setup();
        let report = run_with_clock(&path, "manual", &|| t, &mut |cfg, ids, guard| {
            assert_eq!(ids, ["trae", "workbuddy"]);
            assert!(guard("trae"));
            if reserved {
                assert!(guard("workbuddy"));
                save_config(
                    &path,
                    cfg,
                    &json!({"providers.workbuddy.token":"other-fixture"}),
                )?;
            } else {
                save_config(&path, cfg, &json!({"providers.workbuddy.enabled":false}))?;
            }
            assert!(!guard("workbuddy"));
            Ok(
                json!({"results":[{"provider":"trae","status":"ok","points":5},
                      {"provider":"workbuddy","status":"ok","points":99,"streak":88}]}),
            )
        })
        .unwrap();
        assert_eq!(list(&report["results"]).len(), 1);
        assert_eq!(report["results"][0]["provider"], "trae");
        let cfg = read_config(&path).unwrap();
        assert_eq!(cfg["checkin"]["results"]["trae"], "ok");
        assert_ne!(cfg["checkin"]["results"]["workbuddy"], "ok");
        assert_eq!(cfg["checkin"]["workbuddyStreak"], 0);
        assert!(!text(&cfg["checkin"], "lastSummary").contains("+99"));
        let state = checkin_status(&cfg, t);
        assert_eq!(state["results"]["trae"], "已签到");
        if reserved {
            assert_eq!(cfg["checkin"]["claimDates"]["workbuddy"], day(t));
            assert_eq!(state["results"]["workbuddy"], "其他账户已处理");
        } else {
            assert_eq!(state["results"]["workbuddy"], "已停用");
        }
        run_with_clock(&path, "manual", &|| t, &mut no).unwrap();
    }
}
