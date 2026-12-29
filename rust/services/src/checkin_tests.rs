use super::*;
use std::{
    cell::Cell,
    fs,
    panic::{catch_unwind, AssertUnwindSafe},
};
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
fn ok() -> Value {
    json!({"results":[{"provider":"doubao","state":"confirmed"}]})
}
fn no(_: &Value, _: &[String], _: &dyn Fn(&str) -> bool) -> ServiceResult {
    panic!("unexpected checkin")
}
#[test]
fn day_boundaries_and_malformed_schedules() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let cfg = read_config(&path).unwrap();
    assert_eq!(beijing_day(fixed("2026-12-28T15:59:59Z")), "2026-12-28");
    assert_eq!(beijing_day(fixed("2026-12-28T16:00:00Z")), "2026-12-29");
    assert!(!doubao_due(&cfg, fixed("2026-12-29T00:59:59Z")));
    assert!(doubao_due(&cfg, fixed("2026-12-29T01:00:00Z")));
    for (k, v) in [
        ("checkin.doubao.revision", json!("new")),
        ("checkin.doubao.date", json!("2026-12-30")),
        ("checkin.doubao.date", json!("2026-02-29")),
        ("checkin.doubao.start", json!("2026-13-01")),
        ("checkin.doubao.start", json!("2026-12-30")),
        ("checkin.doubao.start", json!("2026-2-3")),
        ("checkin.hour", json!(24)),
        ("checkin.hour", json!(-1)),
        ("checkin.hour", json!("9")),
        ("providers.doubao.enabled", json!(false)),
        ("providers.doubao.cookie", json!(" Cookie: ")),
        ("providers.doubao.cookie", json!("a\nb")),
        ("providers.doubao.cookie", json!(false)),
        ("providers.doubao.quotaRevision", json!("new")),
        ("checkin.doubao.enabled", json!(1)),
    ] {
        let mut c = cfg.clone();
        set(&mut c, k, v).unwrap();
        assert!(!doubao_due(&c, t), "{k}")
    }
}
#[test]
fn booking_precedes_callback_and_no_retry_all_states() {
    for state in [
        "confirmed",
        "already",
        "rejected",
        "skipped",
        "unconfirmed",
        "bad-response",
        "network-error",
    ] {
        let (_dir, path) = setup();
        let t = fixed(NOW);
        run_with_clock(&path, "auto", &|| t, &mut no).unwrap();
        let response = run_with_clock(&path, "background", &|| t, &mut |candidate, only, guard| {
            assert_eq!(only, ["doubao"]);
            assert_eq!(candidate, &read_config(&path).unwrap());
            assert_eq!(candidate["checkin"]["doubao"]["state"], "pending");
            assert_eq!(candidate["checkin"]["doubao"]["date"], "2026-12-29");
            assert!(guard("doubao"));
            assert!(!guard("doubao"));
            assert!(!guard("trae"));
            assert!(run_with_clock(&path, "background", &|| t, &mut no).is_err());
            if state == "network-error" {
                Err("synthetic".to_owned())
            } else {
                Ok(json!({"results":[{"provider":"doubao","state":state}]}))
            }
        })
        .unwrap();
        let expected = if matches!(state, "bad-response" | "network-error") {
            "unconfirmed"
        } else {
            state
        };
        assert_eq!(response["doubaoState"], expected);
        run_with_clock(&path, "background", &|| t + 3600, &mut no).unwrap();
        let cfg = read_config(&path).unwrap();
        assert_eq!(cfg["checkin"]["doubao"]["state"], expected);
        assert_eq!(cfg["checkin"]["lastDate"], "");
        assert!(doubao_due(&cfg, t + 86400));
    }
}
#[test]
fn crash_after_booking_keeps_pending() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let failed = catch_unwind(AssertUnwindSafe(|| {
        let _ = run_with_clock(&path, "background", &|| t, &mut |_, _, _| {
            panic!("simulated crash")
        });
    }));
    assert!(failed.is_err());
    run_with_clock(&path, "background", &|| t + 1200, &mut no).unwrap();
    let cfg = read_config(&path).unwrap();
    assert_eq!(cfg["checkin"]["doubao"]["state"], "pending");
    assert!(text(&checkin_status(&cfg, t), "doubaoStatus").contains("不重试"));
}
#[test]
fn revoked_during_query_and_day_rollover_cancel_claim() {
    for changes in [
        json!({"providers.doubao.cookie":"replaced"}),
        json!({"checkin.doubao.enabled":false}),
        json!({"checkin.hour":12}),
        json!({}),
    ] {
        let (_dir, path) = setup();
        let t = Cell::new(fixed(NOW));
        run_with_clock(&path, "background", &|| t.get(), &mut |cfg, _, guard| {
            if changes == json!({}) {
                t.set(t.get() + 86400)
            } else {
                save_config(&path, cfg, &changes)?;
            }
            assert!(!guard("doubao"));
            Ok(json!({"results":[{"provider":"doubao","state":"skipped"}]}))
        })
        .unwrap();
        let cfg = read_config(&path).unwrap();
        assert_ne!(cfg["checkin"]["doubao"]["state"], "confirmed");
        assert!(!doubao_due(&cfg, fixed(NOW)));
    }
}
#[test]
fn foreground_never_dispatches_doubao_and_results_stay_separate() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let r=run_with_clock(&path,"manual",&||t,&mut |_,only,guard|{
        assert_eq!(only,["trae","workbuddy"]);assert!(guard("trae"));assert!(!guard("doubao"));
        Ok(json!({"results":[{"provider":"trae","status":"already"},{"provider":"workbuddy","status":"ok","points":10,"streak":7}]}))
    }).unwrap();
    assert_eq!(r["refresh"], true);
    run_with_clock(&path, "manual", &|| t, &mut no).unwrap();
    run_with_clock(&path, "background", &|| t, &mut |_, only, _| {
        assert_eq!(only, ["doubao"]);
        Ok(ok())
    })
    .unwrap();
    let cfg = read_config(&path).unwrap();
    let status = checkin_status(&cfg, t);
    assert_eq!(status["completed"], true);
    assert_eq!(status["results"]["trae"], "已签到");
    assert_eq!(cfg["checkin"]["workbuddyStreak"], 7);
    assert_eq!(status["doubaoStatus"], "今日已签");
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
fn legacy_results_and_beijing_reservations_survive_upgrade() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["doubao"]["date"] = json!(beijing_day(t));
    cfg["checkin"]["doubao"]["state"] = json!("pending");
    cfg["checkin"]["auto"] = json!(true);
    cfg["checkin"]["hour"] = json!(0);
    cfg["checkin"]["resultDate"] = json!(day(t));
    cfg["checkin"]["lastSummary"] = json!("Trae 已签 · WorkBuddy 失败 · 豆包 未领取");
    cfg["checkin"]["results"] = json!({"trae":"already","workbuddy":"failed","doubao":"failed"});
    fs::write(&path, cfg.to_string()).unwrap();
    let cfg = load_config(&path).unwrap();
    assert_eq!(cfg["checkin"]["doubao"]["state"], "pending");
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
fn only_due_doubao_worker_waits_for_both_client_deadlines() {
    let (_dir, path) = setup();
    let at = fixed("2026-12-29T01:00:00Z");
    let wait = |mode: &str, time| checkin_lock_timeout(&path, mode, &|| time);
    assert_eq!(wait("manual", at), Duration::ZERO);
    assert_eq!(wait("auto", at), Duration::ZERO);
    assert_eq!(wait("background", at - 1), Duration::ZERO);
    let timeout = wait("background", at);
    assert!(timeout > Duration::from_secs(2 * 36));
    assert_eq!(timeout, Duration::from_secs(80));
    run_with_clock(&path, "background", &|| at, &mut |_, _, guard| {
        assert!(guard("doubao"));
        Ok(ok())
    })
    .unwrap();
    assert_eq!(wait("background", at + 3600), Duration::ZERO);
}

#[test]
fn due_background_waits_for_foreground_then_revalidates_once() {
    let t = fixed("2026-12-29T01:00:00Z");
    for revoke in [false, true] {
        let (_dir, path) = setup();
        let foreground = files::lock(&path, ".checkin.flock", false).unwrap();
        let file = path.clone();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if revoke {
                let base = read_config(&file).unwrap();
                save_config(&file, &base, &json!({"checkin.doubao.enabled":false})).unwrap();
            }
            drop(foreground);
        });
        let mut calls = 0;
        let report = run_with_clock(&path, "background", &|| t, &mut |_, only, guard| {
            calls += 1;
            assert_eq!(only, ["doubao"]);
            assert!(guard("doubao"));
            assert!(!guard("doubao"));
            Ok(ok())
        });
        release.join().unwrap();
        let report = report.unwrap();
        assert_eq!(calls, usize::from(!revoke));
        if revoke {
            assert!(report["doubaoState"].is_null());
        } else {
            assert_eq!(report["doubaoState"], "confirmed");
        }
        run_with_clock(&path, "background", &|| t + 3600, &mut no).unwrap();
    }
}
#[test]
fn schedule_survives_gui_saves_across_beijing_midnight_and_0900() {
    let (_dir, path) = setup();
    let mut cfg = read_config(&path).unwrap();
    let previous =
        json!({"enabled":true,"start":"2026-12-29","date":"2026-12-28","state":"confirmed"});
    cfg["checkin"]["doubao"] = previous.clone();
    cfg["checkin"]["claimDates"] = json!({"workbuddy":"2026-12-28"});
    fs::write(&path, cfg.to_string()).unwrap();
    let mut before = load_config(&path).unwrap();
    for time in [
        "2026-12-28T15:59:59Z",
        "2026-12-28T16:00:00Z",
        "2026-12-29T00:59:59Z",
    ] {
        let t = fixed(time);
        before = save_config(
            &path,
            &before,
            &json!({"lastActiveProvider":"codex","lastActiveAt":time}),
        )
        .unwrap();
        run_with_clock(&path, "background", &|| t, &mut no).unwrap();
        assert_eq!(read_config(&path).unwrap()["checkin"]["doubao"], previous);
    }
    let t = fixed("2026-12-29T01:00:01Z");
    let baseline = save_config(
        &path,
        &before,
        &json!({"lastActiveProvider":"workbuddy","lastActiveAt":iso(t)}),
    )
    .unwrap();
    run_with_clock(&path, "auto", &|| t, &mut no).unwrap();
    let report = run_with_clock(&path, "background", &|| t, &mut |_, only, guard| {
        assert_eq!(only, ["doubao"]);
        let cfg = save_config(&path, &baseline, &json!({"appearance":"light"})).unwrap();
        assert_eq!(cfg["checkin"]["doubao"]["state"], "pending");
        assert!(guard("doubao"));
        Ok(ok())
    })
    .unwrap();
    assert_eq!(report["doubaoState"], "confirmed");
    let after = save_config(&path, &baseline, &json!({"lastActiveProvider":"trae"})).unwrap();
    assert_eq!(after["checkin"]["doubao"]["date"], "2026-12-29");
    assert_eq!(after["checkin"]["doubao"]["state"], "confirmed");
    assert_eq!(after["checkin"]["claimDates"], cfg["checkin"]["claimDates"]);
    run_with_clock(&path, "background", &|| t + 3600, &mut no).unwrap();
    assert_eq!(read_config(&path).unwrap(), after);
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
        cfg["checkin"]["doubao"]["enabled"] = json!(false);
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
    cfg["checkin"]["doubao"]["enabled"] = json!(false);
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
fn due_doubao_gets_one_turn_before_slow_clients_cross_beijing_midnight() {
    let (_dir, path) = setup();
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["auto"] = json!(true);
    // Both services are eligible whatever the machine's local time zone.
    cfg["checkin"]["hour"] = json!(0);
    fs::write(&path, cfg.to_string()).unwrap();
    let start = fixed("2026-12-29T15:59:50Z");
    let t = Cell::new(start);
    let mut calls = 0;
    let report = run_with_clock(
        &path,
        "background",
        &|| t.get(),
        &mut |candidate, ids, guard| {
            calls += 1;
            if calls == 1 {
                assert_eq!(ids, ["doubao"]);
                assert_eq!(candidate["checkin"]["doubao"]["date"], "2026-12-29");
                assert!(guard("doubao"));
                assert!(!guard("doubao"));
                return Ok(ok());
            }
            assert_eq!(ids, ["trae", "workbuddy"]);
            assert!(!guard("doubao"));
            t.set(start + 20);
            Ok(json!({"results":[]}))
        },
    )
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(report["doubaoState"], "confirmed");
    let after = read_config(&path).unwrap();
    assert_eq!(after["checkin"]["doubao"]["date"], "2026-12-29");
    assert!(!doubao_due(&after, start));
    assert!(doubao_due(&after, t.get()));
}

#[test]
fn worker_crossing_the_scheduled_hour_still_reserves_once() {
    let (_dir, path) = setup();
    let due = fixed("2026-12-29T01:00:00Z");
    let t = Cell::new(due - 1);
    let report = run_with_clock(
        &path,
        "background",
        &|| t.replace(due),
        &mut |_, ids, guard| {
            assert_eq!(ids, ["doubao"]);
            assert!(guard("doubao"));
            assert!(!guard("doubao"));
            Ok(ok())
        },
    )
    .unwrap();
    assert_eq!(report["doubaoState"], "confirmed");
    run_with_clock(&path, "background", &|| due, &mut no).unwrap();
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

#[test]
fn suspended_doubao_never_advertises_a_working_schedule() {
    let (_dir, path) = setup();
    let t = fixed(NOW);
    for (key, value, reason) in [
        ("enabled", json!(false), "停用"),
        ("cookie", json!(""), "登录"),
    ] {
        let mut cfg = read_config(&path).unwrap();
        cfg["providers"]["doubao"][key] = value;
        let state = checkin_status(&cfg, t);
        assert_eq!(state["doubaoEnabled"], true);
        assert!(text(&state, "doubaoStatus").contains(reason));
        assert!(!doubao_due(&cfg, t));
    }
}

#[test]
fn legacy_doubao_evidence_blocks_only_the_matching_beijing_day() {
    let (_dir, path) = setup();
    let t = fixed("2026-12-29T16:00:10Z");
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["hour"] = json!(0);
    cfg["checkin"]["resultDate"] = json!(day(t));
    cfg["checkin"]["lastAttempt"] = json!(iso(t));
    cfg["checkin"]["results"]["doubao"] = json!("ok");
    assert!(!doubao_due(&cfg, t));
    assert!(doubao_due(&cfg, t + 86400));
    assert_ne!(checkin_status(&cfg, t)["doubaoStatus"], "今日已签");
    for (key, val) in [
        ("lastAttempt", json!(iso(t - 20))),
        ("lastAttempt", json!(iso(t + 1))),
        ("lastAttempt", json!(day(t))),
        ("lastAttempt", json!("broken")),
        ("resultDate", json!(day(t + 86400))),
        ("results", json!({"doubao":"failed"})),
        ("resultOwners", json!({"doubao":["","other"]})),
    ] {
        let mut bad = cfg.clone();
        bad["checkin"][key] = val;
        assert!(doubao_due(&bad, t), "{key}");
    }
    let mut switched = cfg.clone();
    switched["providers"]["doubao"]["quotaRevision"] = json!("new");
    switched["checkin"]["doubao"]["revision"] = json!("new");
    assert!(doubao_due(&switched, t));
    fs::write(&path, cfg.to_string()).unwrap();
    run_with_clock(&path, "background", &|| t, &mut no).unwrap();
    run_with_clock(&path, "manual", &|| t, &mut |_, ids, _| {
        assert_eq!(ids, ["trae", "workbuddy"]);
        Ok(json!({"results":[]}))
    })
    .unwrap();
    assert_eq!(
        read_config(&path).unwrap()["checkin"]["doubao"]["state"],
        "unconfirmed"
    );
    run_with_clock(&path, "background", &|| t, &mut no).unwrap();
}

#[test]
fn upgrading_a_matching_receipt_reserves_without_claiming_success() {
    let (_dir, path) = setup();
    let now = Utc::now().timestamp();
    let mut cfg = read_config(&path).unwrap();
    cfg["checkin"]["doubao"]["start"] = json!(beijing_day(now));
    cfg["checkin"]["resultDate"] = json!(day(now));
    cfg["checkin"]["lastAttempt"] = json!(iso(now));
    cfg["checkin"]["results"]["doubao"] = json!("already");
    fs::write(&path, cfg.to_string()).unwrap();
    let loaded = load_config(&path).unwrap();
    assert_eq!(loaded["checkin"]["doubao"]["date"], beijing_day(now));
    assert_eq!(loaded["checkin"]["doubao"]["state"], "unconfirmed");
    assert_eq!(loaded["checkin"]["results"]["doubao"], "");
    assert_eq!(load_config(&path).unwrap(), loaded);
}
