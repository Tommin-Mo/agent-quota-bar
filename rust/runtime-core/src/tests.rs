use super::*;
use chrono::DateTime;
use refresh::{commit, find};
use std::{cell::Cell, io::Write, path::PathBuf};
use tempfile::{tempdir, TempDir};
fn isolated() -> (TempDir, PathBuf, Value) {
    let home = tempdir().unwrap();
    let path = home.path().join("config.json");
    let mut cfg = services::default_config();
    for id in services::PROVIDERS {
        cfg["providers"][id]["enabled"] = json!(false)
    }
    cfg["serviceStatusEnabled"] = json!(false);
    store(&path, &cfg);
    (home, path, cfg)
}
fn store(path: &Path, cfg: &Value) {
    fs::write(path, serde_json::to_vec(cfg).unwrap()).unwrap()
}
fn snapshot(id: &str, t: i64, left: u32) -> Value {
    let at = DateTime::from_timestamp_millis(t)
        .unwrap()
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    json!({"schema":1,"updatedAt":at,"providers":[{"name":id,"id":id,"status":"ok","sampledAt":at,
        "metrics":[{"label":"本周","kind":"percent","remainingPercent":left,"usedPercent":100-left}]}]})
}
fn time() -> i64 {
    Utc::now().timestamp_millis()
}
#[test]
fn startup_fast_is_read_only_even_with_missing_config() {
    let home = tempdir().unwrap();
    let path = home.path().join("config.json");
    let fast = fast_startup(home.path(), &path).unwrap();
    assert!(fast["snapshot"].is_null());
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
    let result = startup(home.path(), &path).unwrap();
    assert_eq!(result["history"]["entries"], json!([]));
    assert_eq!(result["spending"], json!({}));
    assert_eq!(result["local"], json!({}));
    assert_eq!(result["config"], fast["config"]);
    fs::write(&path, "{").unwrap();
    assert!(fast_startup(home.path(), &path).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "{");
}
#[test]
fn targeted_concurrent_batches_and_late_return() {
    let (home, path, mut cfg) = isolated();
    for id in ["codex", "opencode"] {
        cfg["providers"][id]["enabled"] = json!(true)
    }
    store(&path, &cfg);
    let at = time();
    std::thread::scope(|s| {
        for (id, left) in [("codex", 99), ("opencode", 40), ("codex", 67)] {
            let (home, path, cfg) = (home.path(), &path, &cfg);
            s.spawn(move || {
                let t = at + if left == 67 { 1 } else { 0 };
                commit(
                    home,
                    path,
                    &Value::Null,
                    cfg,
                    &[id.into()],
                    &snapshot(id, t, left),
                    false,
                )
                .unwrap();
            });
        }
    });
    let files = ["last-snapshot.json", "history.json"].map(|p| home.path().join(p));
    let before = files.each_ref().map(|p| fs::read(p).unwrap());
    let current = commit(
        home.path(),
        &path,
        &Value::Null,
        &cfg,
        &[],
        &snapshot("codex", at - 200, 13),
        false,
    )
    .unwrap();
    assert_eq!(
        find(&current["snapshot"], "codex").unwrap()["metrics"][0]["remainingPercent"],
        67
    );
    assert_eq!(
        find(&current["snapshot"], "opencode").unwrap()["metrics"][0]["remainingPercent"],
        40
    );
    assert_eq!(before, files.each_ref().map(|p| fs::read(p).unwrap()));
    assert_eq!(
        rows(&history(home.path(), &path, false).unwrap()["history"]["entries"]).len(),
        2
    );
}
#[test]
fn account_changed_during_collection() {
    let (home, path, cfg) = isolated();
    let mut current = cfg.clone();
    current["providers"]["codex"]["selectionRevision"] = json!("new");
    store(&path, &current);
    let out = commit(
        home.path(),
        &path,
        &Value::Null,
        &cfg,
        &[],
        &snapshot("codex", time(), 89),
        false,
    )
    .unwrap();
    assert!(out["snapshot"].is_null());
    assert!(!home.path().join("history.json").exists());
    assert!(!home.path().join("last-snapshot.json").exists());
}
#[test]
fn gui_reads_cached_data_while_a_preexisting_sampler_finishes_before_the_next_fetch() {
    let (home, path, mut cfg) = isolated();
    let sample = lock(&path, "usage.flock").unwrap();
    let (start, started) = std::sync::mpsc::sync_channel(0);
    let (done, result) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let p = path.as_path();
        let dir = home.path();
        scope.spawn(move || {
            start.send(()).unwrap();
            done.send(refresh_fast(dir, p, &Value::Null, &[])).unwrap();
        });
        started.recv().unwrap();
        let early = result.recv_timeout(Duration::from_millis(150));
        let preview = fast_startup(dir, p).unwrap();
        assert_eq!(preview["config"], cfg);
        // Save a change during the handoff. A deferred collection must use it.
        cfg["refreshSeconds"] = json!(180);
        store(p, &cfg);
        drop(sample);
        assert!(matches!(
            early,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        let reply = result
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(reply["config"]["refreshSeconds"], 180);
    });
}
#[test]
fn full_batch_reads_hidden_feed_and_defers_only_visible_doubao() {
    let (home, path, mut cfg) = isolated();
    cfg["hiddenProviders"] = json!(["backup"]);
    cfg["providers"]["doubao"]["enabled"] = json!(true);
    store(&path, &cfg);
    let feeds = home.path().join("agents");
    fs::create_dir_all(&feeds).unwrap();
    store(
        &feeds.join("backup.json"),
        &json!({"schema":1,"name":"backup","updatedAt":stamp(),
            "metrics":[{"label":"本周","type":"percent","remaining":78}]}),
    );
    let out = refresh_fast(home.path(), &path, &Value::Null, &[]).unwrap();
    assert_eq!(out["pendingDoubao"], true);
    assert!(find(&out["snapshot"], "doubao").is_none());
    assert_eq!(find(&out["snapshot"], "backup").unwrap()["status"], "ok");
    let only = refresh_fast(home.path(), &path, &out["snapshot"], &["doubao".into()]).unwrap();
    assert_eq!(only["snapshot"], out["snapshot"]);
    assert_eq!(only["pendingDoubao"], true);
    cfg["hiddenProviders"] = json!(["doubao"]);
    store(&path, &cfg);
    let idle = refresh_doubao(home.path(), &path, &out["snapshot"]).unwrap();
    assert_eq!(idle["pendingDoubao"], false);
    assert_eq!(idle["snapshot"], out["snapshot"]);
    fs::remove_file(feeds.join("backup.json")).unwrap();
    std::thread::sleep(Duration::from_millis(2));
    let result = refresh(home.path(), &path, &out["snapshot"], &[]).unwrap();
    assert!(find(&result["snapshot"], "backup").is_none());
    assert_eq!(
        find(&result["snapshot"], "doubao").unwrap()["status"],
        "disabled"
    );
    assert!(rows(&result["warnings"]).is_empty());
}
#[test]
fn toggling_visibility_only_cancels_client_reads_not_web_balances() {
    let (home, _, mut cfg) = isolated();
    cfg["providers"]["doubao"]["enabled"] = json!(true);
    let mut hidden = cfg.clone();
    hidden["hiddenProviders"] = json!(["doubao"]);
    let ids = ["doubao".to_owned()];
    let inactive = refresh::collect(home.path(), home.path(), &hidden, &ids, || {
        panic!("hidden services must not read the screen")
    })
    .unwrap();
    assert_eq!(inactive["providers"][0]["status"], "disabled");
    let reading = snapshot("doubao", time(), 75);
    for web in [false, true] {
        if web {
            cfg["providers"]["doubao"]["cookie"] = json!("fixture");
            hidden["providers"]["doubao"]["cookie"] = json!("fixture");
        }
        for (from, to) in [(&cfg, &hidden), (&hidden, &cfg)] {
            let fresh = refresh::fresh(from, to, &Value::Null, &reading, &ids);
            assert_eq!(find(&fresh, "doubao").is_some(), web);
        }
    }
}

#[test]
fn ocr_override_must_be_real_not_from_disk() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["doubao"] = json!({"enabled":true,"clientBalance":990});
    store(&path, &cfg);
    let collect = |reading| {
        refresh::collect(
            home.path(),
            home.path(),
            &cfg,
            &["doubao".to_owned()],
            || reading,
        )
        .unwrap()
    };
    let bad = collect(Err("权限未授予"));
    assert_eq!(bad["providers"][0]["status"], "error");
    assert!(bad["providers"][0]["balance"].is_null());
    let good = collect(Ok(812));
    assert_eq!(good["providers"][0]["balance"].as_f64(), Some(812.));
    assert_eq!(services::read_config(&path).unwrap(), cfg);
    assert!(!home.path().join("last-snapshot.json").exists());
}
#[test]
fn corrupt_or_newer_cache_is_preserved() {
    let (home, path, cfg) = isolated();
    let cache = home.path().join("last-snapshot.json");
    let newer = json!({"schema":100,"providers":[]});
    store(&cache, &newer);
    let out = commit(
        home.path(),
        &path,
        &Value::Null,
        &cfg,
        &[],
        &snapshot("codex", time(), 92),
        false,
    )
    .unwrap();
    assert!(!rows(&out["warnings"]).is_empty());
    assert_eq!(
        fs::read(cache).unwrap(),
        serde_json::to_vec(&newer).unwrap()
    );
}
#[test]
fn notification_rejected_then_delivered_once() {
    let (_home, path, mut cfg) = isolated();
    cfg["providers"]["codex"]["enabled"] = json!(true);
    cfg["notifications"]["enabled"] = json!(true);
    store(&path, &cfg);
    let mut out = json!({"snapshot":snapshot("codex",time(),1),"config":cfg,"notified":0});
    assert!(refresh::notify(&path, &mut out, |_, _| Err("fixture".into())).is_err());
    assert_eq!(out["notified"], 0);
    let count = Cell::new(0);
    for _ in 0..2 {
        refresh::notify(&path, &mut out, |_, _| {
            count.set(count.get() + 1);
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(count.get(), 1);
    assert_eq!(out["notified"], 1);
}
#[test]
fn manual_automated_and_cross_process_guards() {
    let (home, path, mut cfg) = isolated();
    for id in ["workbuddy", "trae", "doubao"] {
        cfg["providers"][id]["enabled"] = json!(true)
    }
    cfg["checkin"]["auto"] = json!(false);
    store(&path, &cfg);
    let fixture = |_: &Value, ids: &[String], guard: &dyn Fn(&str) -> bool| {
        assert_eq!(ids.len(), 2);
        assert!(!guard("doubao"));
        assert!(guard("workbuddy") && guard("trae"));
        Ok(
            json!({"results":[{"provider":"trae","status":"ok"},{"provider":"workbuddy","status":"already"}]}),
        )
    };
    let disabled = jobs::checkin_with(&path, "auto", |_, _, _| unreachable!()).unwrap();
    assert_eq!(disabled["report"]["skipped"], "disabled");
    let held = lock(&path, "checkin.flock").unwrap();
    assert!(jobs::checkin_with(&path, "manual", |_, _, _| unreachable!()).is_err());
    drop(held);
    // Enabling a row alone does not configure an account. A manual request
    // must not silently search for another source of credentials.
    let unconfigured = jobs::checkin_with(&path, "manual", |_, _, _| unreachable!()).unwrap();
    assert_eq!(unconfigured["report"]["skipped"], "no-eligible-provider");
    for id in ["workbuddy", "trae"] {
        cfg["providers"][id]["clientMode"] = json!("installed");
    }
    store(&path, &cfg);
    let out = jobs::checkin_with(&path, "manual", fixture).unwrap();
    assert_eq!(out["refresh"], true);
    let repeated = jobs::checkin_with(&path, "manual", |_, _, _| unreachable!()).unwrap();
    assert_eq!(repeated["report"]["skipped"], "already");
    assert!(checkin_background(home.path(), &path).is_err());
    assert!(usage_sample(home.path(), &path).is_err());
    assert!(jobs::checkin_with(&path, "unknown", |_, _, _| unreachable!()).is_err())
}

fn event(total: i64) -> String {
    let row = json!({"timestamp":stamp(),"payload":{"type":"token_count","info":{
        "last_token_usage":{"input_tokens":9,"cached_input_tokens":2,"output_tokens":1,"total_tokens":10},
        "total_token_usage":{"total_tokens":total}}}});
    format!("{row}\n")
}
fn samples(bytes: usize) {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["codex"]["enabled"] = json!(true);
    store(&path, &cfg);
    let rollout = home
        .path()
        .join(".codex/sessions/fixture-00000000-0000-4000-8000-000000000001.jsonl");
    fs::create_dir_all(rollout.parent().unwrap()).unwrap();
    let mut file = File::create(&rollout).unwrap();
    let block = format!("{{\"blank\":\"{}\"}}\n", "a".repeat(65523));
    for _ in 0..bytes / block.len() {
        file.write_all(block.as_bytes()).unwrap()
    }
    let line = event(10);
    file.write_all(line.as_bytes()).unwrap();
    let size = file.metadata().unwrap().len();
    let day = aqb_data::today();
    let run = |live: bool| {
        let now = Instant::now();
        let v = history(home.path(), &path, live).unwrap();
        let elapsed = now.elapsed();
        (v["local"][&day]["tokens"].as_i64(), elapsed)
    };
    let baseline = Instant::now();
    let _fast = fast_startup(home.path(), &path).unwrap();
    let first = baseline.elapsed();
    assert_eq!(run(false).0, None);
    let cold = run(true);
    assert_eq!(cold.0, Some(10));
    let warm = run(true);
    assert_eq!(warm.0, Some(10));
    let more = format!("{line}{}", event(20));
    file.write_all(more.as_bytes()).unwrap();
    let cache = run(false);
    assert_eq!(cache.0, Some(10));
    let append = run(true);
    assert_eq!(append.0, Some(20));
    let reopened = run(false);
    assert_eq!(reopened.0, Some(20));
    eprintln!("Synthetic {size} bytes, startup={first:?} scan={:?} unchanged={:?} cached={:?} append({})={:?} read_saved={:?}",
        cold.1,warm.1,cache.1,more.len(),append.1,reopened.1);
}
#[test]
fn read_only_without_scan_then_deduplicated_increment() {
    samples(65536)
}
#[test]
#[ignore = "synthetic throughput: 256 MiB temporary file"]
fn synthetic_performance() {
    samples(256 * 1024 * 1024)
}

#[test]
fn background_ambiguous_result_reserves_today_without_retry() {
    let (_home, path, mut cfg) = isolated();
    cfg["providers"]["doubao"] = json!({"enabled":true,"cookie":"<fixture>"});
    cfg["checkin"] = json!({"hour":0,"auto":true,"doubao":{"enabled":true,"start":"2020-01-01"}});
    store(&path, &cfg);
    let out = jobs::checkin_with(&path, "background", |c, only, guard| {
        assert_eq!(only, &["doubao"]);
        assert_eq!(c["checkin"]["doubao"]["state"], "pending");
        assert!(!guard("workbuddy"));
        assert!(guard("doubao"));
        assert!(!guard("doubao"));
        Err("fixture timeout".into())
    })
    .unwrap();
    assert_eq!(out["report"]["doubaoState"], "unconfirmed");
    assert_eq!(
        out["config"]["checkin"]["doubao"]["date"],
        services::beijing_day(Utc::now().timestamp())
    );
    let again = jobs::checkin_with(&path, "background", |_, _, _| unreachable!()).unwrap();
    assert!(again["report"]["doubaoState"].is_null())
}

#[test]
fn sampled_rows_limited_to_five_and_unchanged_account() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["codex"]["enabled"] = json!(true);
    cfg["providers"]["opencode"]["enabled"] = json!(true);
    store(&path, &cfg);
    let out = jobs::sample_with(home.path(), &path, |config, _, _, only| {
        assert_eq!(
            only,
            &["deepseek", "trae", "workbuddy", "codex", "opencode"]
        );
        assert_eq!(config["serviceStatusEnabled"], false);
        let mut new = cfg.clone();
        new["providers"]["opencode"]["selectionRevision"] = json!("new");
        store(&path, &new);
        let mut batch = snapshot("codex", time(), 80);
        for id in ["opencode", "claude"] {
            batch["providers"]
                .as_array_mut()
                .unwrap()
                .push(snapshot(id, time(), 98)["providers"][0].clone());
        }
        Ok(batch)
    })
    .unwrap();
    assert_eq!(out["sampled"], 1);
    let cache = home
        .path()
        .join("Library/Application Support/AgentQuotaBar/widget-values.json");
    let widget: Value = serde_json::from_slice(&fs::read(cache).unwrap()).unwrap();
    assert_eq!(rows(&widget["providers"]).len(), 1);
    assert_eq!(widget["providers"][0]["id"], "codex");
    assert_eq!(widget["providers"][0]["cached"], false);
    let history = aqb_data::load_history(home.path()).unwrap();
    assert_eq!(rows(&history["entries"]).len(), 1);
    assert_eq!(history["entries"][0]["provider"], "codex");
    assert!(!home.path().join("last-snapshot.json").exists());
}

#[test]
fn spending_survives_network_fallback_and_late_packets() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["workbuddy"]["enabled"] = json!(true);
    store(&path, &cfg);
    let start = chrono::Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(chrono::Local)
        .earliest()
        .unwrap()
        .timestamp_millis();
    let make = |delta: i64, consumed: u32| {
        let mut batch = snapshot("workbuddy", start + delta, 50);
        let p = &mut batch["providers"][0];
        p["consumed"] = json!(consumed);
        p["balance"] = json!(100 - consumed);
        p["metrics"] = json!([{"kind":"credit","label":"积分","value":100-consumed}]);
        batch
    };
    let apply = |batch: &Value| {
        commit(
            home.path(),
            &path,
            &Value::Null,
            &cfg,
            &["workbuddy".into()],
            batch,
            false,
        )
        .unwrap()
    };
    assert_eq!(
        apply(&make(1, 12))["spending"]["workbuddy"].as_f64(),
        Some(0.)
    );
    assert_eq!(
        apply(&make(3, 18))["spending"]["workbuddy"].as_f64(),
        Some(6.)
    );
    assert_eq!(
        apply(&make(2, 35))["spending"]["workbuddy"].as_f64(),
        Some(6.)
    );
    let mut unavailable = snapshot("workbuddy", start + 10, 5);
    unavailable["providers"][0]["status"] = json!("error");
    unavailable["providers"][0]["error"] = json!("timeout");
    unavailable["providers"][0]["metrics"] = json!([]);
    let retained = apply(&unavailable);
    assert_eq!(retained["snapshot"]["providers"][0]["cached"], true);
    assert_eq!(retained["snapshot"]["providers"][0]["balance"], 82);
    assert_eq!(retained["spending"]["workbuddy"].as_f64(), Some(6.));
    assert_eq!(
        apply(&make(11, 20))["spending"]["workbuddy"].as_f64(),
        Some(8.)
    );
}
#[test]
fn invalid_service_configuration_cannot_trigger_collection() {
    let (home, path, _) = isolated();
    for invalid in [
        json!({"providers":0}),
        json!({"providers":{"doubao":"x"}}),
        json!({"providers":{"codex":{"enabled":"yes"}}}),
    ] {
        assert!(refresh::validate(&invalid).is_err());
        assert!(verify_provider(home.path(), &path, &invalid, "doubao").is_err());
    }
    assert!(verify_provider(home.path(), &path, &json!({}), "unknown").is_err());
}

#[test]
fn unchanged_feed_can_expire_without_a_second_sample() {
    let (home, path, cfg) = isolated();
    let mut previous = snapshot("other", time() - 901000, 56);
    previous["providers"][0]["cached"] = json!(false);
    let mut incoming = previous.clone();
    incoming["providers"][0]["cached"] = json!(true);
    let out = commit(
        home.path(),
        &path,
        &previous,
        &cfg,
        &["other".into()],
        &incoming,
        false,
    )
    .unwrap();
    assert_eq!(out["snapshot"]["providers"][0]["cached"], true);
    assert_eq!(
        out["snapshot"]["providers"][0]["sampledAt"],
        previous["providers"][0]["sampledAt"]
    );
    assert!(!home.path().join("history.json").exists());
}

#[test]
fn full_refresh_retires_deleted_feed_even_without_newer_samples() {
    let (home, path, cfg) = isolated();
    let mut prev = snapshot("removed", time(), 90);
    prev["providers"]
        .as_array_mut()
        .unwrap()
        .push(snapshot("codex", time(), 80)["providers"][0].clone());
    services::save_cache(home.path(), &prev).unwrap();
    let next = json!({"schema":1,"updatedAt":stamp(),"providers":[]});
    let out = commit(home.path(), &path, &prev, &cfg, &[], &next, false).unwrap();
    assert!(find(&out["snapshot"], "removed").is_none());
    assert!(find(&services::load_cache(home.path(), &cfg).unwrap(), "removed").is_none());
    assert!(!home.path().join("history.json").exists());
}

#[test]
fn history_reuses_live_details_only_for_the_same_archive_and_settings() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["codex"]["enabled"] = json!(true);
    store(&path, &cfg);
    let file = home.path().join(".codex/sessions/example.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let day = aqb_data::today();
    let model = json!({"timestamp":stamp(),"payload":{"type":"thread_settings_applied","thread_settings":{"model":"fixture-model"}}});
    fs::write(&file, format!("{model}\n{}", event(10))).unwrap();
    let live = history(home.path(), &path, true).unwrap();
    let saved = home.path().join("local-usage.json");
    assert!(live["localKey"].is_string());
    assert!(!fs::read_to_string(&saved)
        .unwrap()
        .contains("fixture-model"));
    assert_eq!(live["local"][&day]["models"], json!(["fixture-model"]));
    assert_eq!(live["local"][&day]["retainedSources"], json!([]));
    let quota_only = history_with_local(home.path(), &path, &live).unwrap();
    assert_eq!(quota_only, live);
    let cold = history(home.path(), &path, false).unwrap();
    assert_eq!(cold["local"][&day]["models"], json!([]));
    assert_eq!(cold["local"][&day]["retainedSources"], json!(["codex"]));
    cfg["providers"]["codex"]["enabled"] = json!(false);
    store(&path, &cfg);
    assert_eq!(
        history_with_local(home.path(), &path, &live).unwrap()["local"],
        json!({})
    );
    cfg["providers"]["codex"]["enabled"] = json!(true);
    store(&path, &cfg);
    fs::write(&file, format!("{}{}", event(10), event(20))).unwrap();
    let refreshed = history(home.path(), &path, true).unwrap();
    assert_ne!(refreshed["localKey"], live["localKey"]);
    let current = history_with_local(home.path(), &path, &live).unwrap();
    assert_eq!(current["local"][&day]["tokens"], 20);
    assert_eq!(current["local"][&day]["models"], json!([]));
    fs::remove_file(saved).unwrap();
    assert_eq!(
        history_with_local(home.path(), &path, &refreshed).unwrap()["local"],
        json!({})
    );
}

#[test]
fn removed_feed_cannot_be_recreated_by_a_delayed_response() {
    let (home, path, cfg) = isolated();
    let incoming = snapshot("removed", time(), 70);
    let out = commit(
        home.path(),
        &path,
        &Value::Null,
        &cfg,
        &[],
        &incoming,
        false,
    )
    .unwrap();
    assert!(find(&out["snapshot"], "removed").is_none());
    assert!(!home.path().join("history.json").exists());
}

#[test]
fn failed_observation_blocks_late_success_without_changing_history() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["workbuddy"]["enabled"] = json!(true);
    store(&path, &cfg);
    let start = time();
    let apply = |prior: &Value, delta: i64, consumed: u32, failure: bool| {
        let mut batch = snapshot("workbuddy", start + delta, 50);
        let p = &mut batch["providers"][0];
        if failure {
            p["status"] = json!("error");
            p["metrics"] = json!([]);
            p["error"] = json!("timeout fixture-private-message");
        } else {
            p["consumed"] = json!(consumed);
            p["balance"] = json!(100 - consumed);
            p["metrics"] = json!([{"kind":"credit","label":"积分","value":100-consumed}]);
        }
        commit(
            home.path(),
            &path,
            prior,
            &cfg,
            &["workbuddy".into()],
            &batch,
            false,
        )
        .unwrap()
    };
    let first = apply(&Value::Null, 0, 8, false);
    let before = ["usage.json", "history.json"].map(|p| fs::read(home.path().join(p)).unwrap());
    apply(&first["snapshot"], 4, 0, true);
    // An overlapping task began before the failed query and returns afterwards.
    let late = apply(&first["snapshot"], 2, 82, false);
    assert_eq!(late["snapshot"]["providers"][0]["balance"], 92);
    assert_eq!(late["snapshot"]["providers"][0]["cached"], true);
    assert_eq!(
        before,
        ["usage.json", "history.json"].map(|p| fs::read(home.path().join(p)).unwrap())
    );
    assert_eq!(
        apply(&late["snapshot"], 5, 11, false)["spending"]["workbuddy"].as_f64(),
        Some(3.)
    );
}

#[test]
fn failed_observation_keeps_redacted_diagnostic_across_restart() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["doubao"]["enabled"] = json!(true);
    store(&path, &cfg);
    let at = time();
    let prev = snapshot("doubao", at, 95);
    let mut next = snapshot("doubao", at + 1, 35);
    let row = &mut next["providers"][0];
    row["status"] = json!("error");
    row["metrics"] = json!([]);
    row["error"] = json!("未授权屏幕录制，请检查系统设置 fixture-private-message");
    let apply = |prior: &Value, incoming: &Value| {
        commit(
            home.path(),
            &path,
            prior,
            &cfg,
            &["doubao".into()],
            incoming,
            false,
        )
        .unwrap()
    };
    let failure = apply(&prev, &next);
    for view in [
        failure,
        fast_startup(home.path(), &path).unwrap(),
        startup(home.path(), &path).unwrap(),
    ] {
        let row = &view["snapshot"]["providers"][0];
        assert_eq!(row["refreshError"], "缺少屏幕录制权限");
        assert_eq!(row["sampledAt"], prev["updatedAt"]);
        assert_eq!(row["refreshFailedAt"], next["updatedAt"]);
        assert_eq!(row["cached"], true);
        assert!(!row.to_string().contains("fixture-private-message"));
    }
    assert!(!home.path().join("history.json").exists());
    let latest = apply(&prev, &snapshot("doubao", at + 3, 80));
    assert!(latest["snapshot"]["providers"][0]["refreshError"].is_null());
    assert!(latest["snapshot"]["providers"][0]["refreshFailedAt"].is_null());
}

#[test]
fn malformed_batch_does_not_write_any_ledger() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["codex"]["enabled"] = json!(true);
    store(&path, &cfg);
    let mut batch = snapshot("codex", time(), 50);
    batch["providers"][0]["metrics"][0]["remainingPercent"] = json!(101);
    let out = commit(home.path(), &path, &Value::Null, &cfg, &[], &batch, false).unwrap();
    assert!(!home.path().join("history.json").exists());
    assert!(!home.path().join("last-snapshot.json").exists());
    assert!(!rows(&out["warnings"]).is_empty());
}

#[test]
fn interleaved_wallet_switches_use_own_revision_for_cache_spend_and_history() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["deepseek"]["enabled"] = json!(true);
    let change = |base: &Value, op: &str, id: &str, key: &str| {
        let mut action = json!({"op":op, "id":id,"provider":"deepseek"});
        if !key.is_empty() {
            action["credentials"] = json!({"apiKey":key});
        }
        let next = services::account_candidate(base, &action).unwrap();
        store(&path, &next);
        next
    };
    let start = time();
    let make = |cfg: &Value, n: i64, amount: u32| {
        let mut result = snapshot("deepseek", start + n, 50);
        let row = &mut result["providers"][0];
        let service = &cfg["providers"]["deepseek"];
        row["selectionRevision"] = service["selectionRevision"].clone();
        row["localAccountID"] = json!(format!(
            "{}:{}",
            text(&service["activeAccount"]),
            text(&service["quotaRevision"])
        ));
        row["balance"] = json!(amount);
        row["metrics"] = json!([{"kind":"credit","label":"余额","value":amount,"currency":"CNY"}]);
        result
    };
    let publish = |cfg: &Value, previous: &Value, n: i64, amount: u32| {
        commit(
            home.path(),
            &path,
            previous,
            cfg,
            &["deepseek".into()],
            &make(cfg, n, amount),
            false,
        )
        .unwrap()
    };
    let a = change(&cfg, "add", "a", "fixture-a");
    let a1 = publish(&a, &Value::Null, 1, 100);
    let b = change(&a, "add", "b", "fixture-b");
    assert!(fast_startup(home.path(), &path).unwrap()["snapshot"].is_null());
    let b1 = publish(&b, &a1["snapshot"], 2, 10);
    assert_eq!(b1["spending"]["deepseek"], 0.);
    let b2 = publish(&b, &b1["snapshot"], 3, 8);
    assert_eq!(b2["spending"]["deepseek"], 2.);
    let back = change(&b, "activate", "a", "");
    let a2 = publish(&back, &b2["snapshot"], 4, 97);
    assert_eq!(a2["spending"]["deepseek"], 3.);
    // Both other wallets and earlier visits to the same one are stale.
    for (old, source) in [(&a1, &a), (&b2, &b)] {
        let rejected = publish(source, &old["snapshot"], 9, 1);
        assert_eq!(rejected["snapshot"]["providers"][0]["balance"], 97);
        assert_eq!(rejected["spending"]["deepseek"], 3.);
        let latest = latest_snapshot(&back, &a2["snapshot"], &make(source, 9, 1));
        assert_eq!(latest["providers"][0]["balance"], 97);
    }
    let updated = change(&back, "update", "b", "fixture-new-b");
    let bnew = change(&updated, "activate", "b", "");
    assert!(fast_startup(home.path(), &path).unwrap()["snapshot"].is_null());
    let other = publish(&bnew, &a2["snapshot"], 5, 1);
    assert_eq!(other["spending"]["deepseek"], 0.);
    let last = change(&bnew, "activate", "a", "");
    let final_a = publish(&last, &other["snapshot"], 6, 96);
    assert_eq!(final_a["spending"]["deepseek"], 4.);
    let startup = startup(home.path(), &path).unwrap();
    assert_eq!(startup["spending"]["deepseek"], 4.);
    assert_eq!(startup["history"]["entries"][0]["dailyTotals"]["CNY"], 6.);
}

#[test]
fn cached_source_can_recover_without_rewriting_old_usage() {
    let (home, path, cfg) = isolated();
    let dir = home.path().join("agents");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sample.json");
    let original = json!({"schema":1,"name":"sample","updatedAt":stamp(),
        "metrics":[{"label":"本周","type":"percent","remaining":72}]});
    store(&file, &original);
    let read = |previous: &Value| {
        std::thread::sleep(Duration::from_millis(3));
        refresh_fast(home.path(), &path, previous, &["sample".into()]).unwrap()["snapshot"].take()
    };
    let first = read(&Value::Null);
    let ledger = fs::read(home.path().join("history.json")).unwrap();
    store(&file, &json!({}));
    let failed = read(&first);
    assert_eq!(
        services::cached_failure(&failed["providers"][0]),
        Some("额度文件不可读")
    );
    store(&file, &original);
    let recovered = read(&failed);
    assert_eq!(services::cached_failure(&recovered["providers"][0]), None);
    assert_ne!(recovered["providers"][0]["cached"], true);
    assert_eq!(
        recovered["providers"][0]["sampledAt"],
        original["updatedAt"]
    );
    assert_eq!(fs::read(home.path().join("history.json")).unwrap(), ledger);
    for (new, old) in [(&failed, &recovered), (&recovered, &failed)] {
        let merged = latest_snapshot(&cfg, new, old);
        assert_eq!(services::cached_failure(&merged["providers"][0]), None);
    }
}

#[test]
fn future_dated_cache_cannot_block_current_refresh() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["codex"]["enabled"] = json!(true);
    store(&path, &cfg);
    let at = time();
    let old = snapshot("codex", at + 86400000, 4);
    services::save_cache(home.path(), &old).unwrap();
    let first = fast_startup(home.path(), &path).unwrap();
    let current = snapshot("codex", at, 65);
    let next = commit(
        home.path(),
        &path,
        &first["snapshot"],
        &cfg,
        &["codex".into()],
        &current,
        false,
    )
    .unwrap();
    assert_eq!(
        next["snapshot"]["providers"][0]["sampledAt"],
        current["updatedAt"]
    );
    assert_eq!(
        next["snapshot"]["providers"][0]["metrics"][0]["remainingPercent"],
        65
    );
}

#[test]
fn ui_callbacks_never_age_other_rows_or_restore_a_retired_feed() {
    let (home, path, cfg) = isolated();
    let at = time();
    let mut first = snapshot("codex", at - 5000, 80);
    first["providers"]
        .as_array_mut()
        .unwrap()
        .push(snapshot("old-feed", at - 100, 52)["providers"][0].clone());
    let update = snapshot("codex", at - 10, 70);
    let current = commit(home.path(), &path, &first, &cfg, &[], &update, false).unwrap();
    for (a, b) in [
        (&first, &current["snapshot"]),
        (&current["snapshot"], &first),
    ] {
        let chosen = latest_snapshot(&cfg, a, b);
        assert_eq!(rows(&chosen["providers"]).len(), 1);
        assert_eq!(chosen["providers"][0]["metrics"][0]["remainingPercent"], 70);
    }
    let current = &current["snapshot"];
    let mut other = snapshot("doubao", at, 42);
    let mut cached = current["providers"][0].clone();
    cached["cached"] = json!(true);
    other["providers"].as_array_mut().unwrap().push(cached);
    for (a, b) in [(current, &other), (&other, current)] {
        let chosen = latest_snapshot(&cfg, a, b);
        assert_ne!(find(&chosen, "codex").unwrap()["cached"], true);
        assert_eq!(
            find(&chosen, "codex").unwrap()["sampledAt"],
            update["updatedAt"]
        );
        assert_eq!(
            find(&chosen, "doubao").unwrap()["sampledAt"],
            other["updatedAt"]
        );
    }
}

#[test]
fn delayed_account_error_cannot_relabel_current_wallet_or_rejuvenate_feed() {
    let cfg = json!({"providers":{"codex":{"activeAccount":"current","selectionRevision":"new"}}});
    let now = time();
    let mut live = snapshot("codex", now - 2, 79);
    live["providers"][0]["localAccountID"] = json!("current");
    live["providers"][0]["selectionRevision"] = json!("new");
    let mut other = snapshot("codex", now, 0);
    other["providers"][0]["localAccountID"] = json!("old");
    other["providers"][0]["selectionRevision"] = json!("old");
    other["isOffline"] = json!(true);
    other["errorMessage"] = json!("上个账户失败");
    let combined = latest_snapshot(&cfg, &live, &other);
    assert_eq!(combined["updatedAt"], live["updatedAt"]);
    assert!(combined["errorMessage"].is_null());
    assert_ne!(combined["isOffline"], true);
    let original = snapshot("sample", now - 902000, 58);
    let mut expired = original.clone();
    expired["providers"][0]["cached"] = json!(true);
    for (new, old) in [(&original, &expired), (&expired, &original)] {
        let combined = latest_snapshot(&cfg, new, old);
        assert_eq!(combined["providers"][0]["cached"], true);
    }
}

#[test]
fn incompatible_startup_cache_clears_previous_widget_without_touching_history() {
    let (home, path, mut cfg) = isolated();
    cfg["providers"]["codex"]["enabled"] = json!(true);
    store(&path, &cfg);
    let previous = snapshot("codex", time(), 72);
    services::save_cache(home.path(), &previous).unwrap();
    let mut current = fast_startup(home.path(), &path).unwrap();
    let widget = home
        .path()
        .join("Library/Application Support/AgentQuotaBar/widget-values.json");
    let read = || serde_json::from_slice::<Value>(&fs::read(&widget).unwrap()).unwrap();
    publish_widget(home.path(), &mut current);
    assert_eq!(read()["providers"][0]["id"], "codex");
    cfg["providers"]["codex"]["selectionRevision"] = json!("changed");
    store(&path, &cfg);
    let mut switched = startup(home.path(), &path).unwrap();
    assert!(switched["snapshot"].is_null());
    publish_widget(home.path(), &mut switched);
    assert_eq!(read()["providers"], json!([]));
    assert!(!home.path().join("history.json").exists());
}
