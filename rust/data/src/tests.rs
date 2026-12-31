use super::*;
use chrono::{DateTime, Days, Local, TimeDelta, TimeZone};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::{tempdir, TempDir};

fn time() -> DateTime<Local> {
    Local
        .from_local_datetime(&Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .unwrap()
}
fn ts(delta: i64) -> DateTime<Local> {
    time() + TimeDelta::seconds(delta)
}
fn meter(label: &str, used: f64, end: Option<i64>) -> Value {
    json!({"label":label,"kind":"percent","usedPercent":used,"remainingPercent":100.-used,"resetAt":end.map(|n|ts(n).timestamp_millis())})
}
fn provider(id: &str, metrics: Vec<Value>) -> Value {
    json!({"id":id,"name":"sample","status":"ok","metrics":metrics})
}
fn quota(id: &str, used: f64, end: Option<i64>) -> Value {
    provider(id, vec![meter("本周", used, end)])
}
fn wallet(id: &str, account: &str, n: f64, counter: Option<f64>) -> Value {
    let mut p = provider(
        id,
        vec![
            json!({"kind":"credit","label":"余额","currency":if id=="deepseek"{Some("CNY")}else{None},"value":n}),
        ],
    );
    p["balance"] = json!(n);
    p["consumed"] = json!(counter);
    p["account"] = json!(account);
    p
}
fn batch(values: Vec<Value>, delta: i64) -> Value {
    json!({"updatedAt":ts(delta).to_rfc3339(),"providers":values})
}
fn add(dir: &Path, delta: i64, values: Vec<Value>) {
    history::record_at(
        dir,
        &batch(values, delta),
        &json!({}),
        None,
        ts(delta).date_naive(),
    )
    .unwrap();
}
fn latest(dir: &Path, id: &str) -> Value {
    load_history(dir).unwrap()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|r| r["provider"] == id)
        .unwrap()
        .clone()
}

#[test]
fn month_grid_is_gregorian_monday_first_and_bounded() {
    let page = calendar::month_at("2024-02-15", calendar::day("2024-03-01").unwrap());
    assert_eq!(page["days"][3], "2024-02-01");
    assert_eq!(page["days"][31], "2024-02-29");
    assert_eq!(page["rows"], 5);
    assert_eq!(page["next"], "2024-03-01");
    assert_eq!(page["previous"], "2024-01-31");
    let anchor = calendar::day("2025-03-31").unwrap();
    let page = calendar::month_at("2099-12-31", anchor);
    assert_eq!(page["rows"], 6);
    assert!(page["next"].is_null());
    assert_eq!(page["keys"].as_array().unwrap().len(), 35);
    let page = calendar::month_at("2019-06-01", anchor);
    assert_eq!(page["firstAvailable"], "2025-02-25");
    assert!(page["previous"].is_null());
    assert_eq!(calendar::day("2025-02-29"), None);
}

#[test]
fn reject_duplicate_out_of_order_cached_and_stale_provider() {
    let root = tempdir().unwrap();
    for (delta, n, observed, cached) in [
        (0, 100., 0, false),
        (1, 90., 1, false),
        (2, 100., 0, false),
        (3, 90., 3, false),
        (4, 180., -12, false),
        (5, 120., 5, true),
        (6, 90., 6, false),
    ] {
        let mut p = wallet("deepseek", "A", n, None);
        p["sampledAt"] = json!(ts(observed).to_rfc3339());
        p["cached"] = json!(cached);
        add(root.path(), delta, vec![p]);
    }
    assert_eq!(latest(root.path(), "deepseek")["dailyTotals"]["CNY"], 10.);
    let snap = batch(vec![wallet("deepseek", "A", 50., None)], 7);
    let config = json!({"providers":{"deepseek":{"activeAccount":"new","quotaRevision":"r1","selectionRevision":"s1"}}});
    assert_eq!(current_accounts(&snap, &config)["providers"], json!([]));
    record(root.path(), &snap, &config).unwrap();
    assert_eq!(spending(root.path(), &snap).unwrap()["deepseek"], 10.);
    assert_eq!(latest(root.path(), "deepseek")["balance"], 90.);
    let mut next = snap;
    next["providers"][0]["localAccountID"] = json!("new:r1");
    next["providers"][0]["selectionRevision"] = json!("s1");
    record_only(root.path(), &next, &config, &[]).unwrap();
    assert_eq!(latest(root.path(), "deepseek")["balance"], 90.);
    record(root.path(), &next, &config).unwrap();
    assert_eq!(latest(root.path(), "deepseek")["balance"], 50.);
    assert_eq!(spending(root.path(), &next).unwrap()["deepseek"], 0.);
}

#[test]
fn account_switch_and_topups_cannot_bill_another_wallet() {
    let root = tempdir().unwrap();
    for (i, (id, amount)) in [
        ("A", 100.),
        ("B", 1.),
        ("B", 0.5),
        ("A", 90.),
        ("B", 0.25),
        ("B", 1.),
    ]
    .iter()
    .enumerate()
    {
        add(
            root.path(),
            i as i64,
            vec![wallet("deepseek", id, *amount, None)],
        );
    }
    for (id, expected) in [("A", 10.), ("B", 0.75)] {
        let snap = batch(vec![wallet("deepseek", id, 0., None)], 10);
        assert_eq!(spending(root.path(), &snap).unwrap()["deepseek"], expected);
    }
    assert_eq!(latest(root.path(), "deepseek")["dailyTotals"]["CNY"], 10.75);
    for (i, (balance, counter)) in [(1000., 90.), (900., 190.), (400., 0.), (395., 5.)]
        .iter()
        .enumerate()
    {
        add(
            root.path(),
            i as i64,
            vec![
                wallet("workbuddy", "A", *balance, Some(*counter)),
                wallet("doubao", "A", *balance, None),
            ],
        );
    }
    assert_eq!(
        latest(root.path(), "workbuddy")["dailyTotals"]["积分"],
        105.
    );
    assert!(latest(root.path(), "doubao")["dailyTotals"].is_null());
}

#[test]
fn workbuddy_expiry_does_not_turn_lapsed_credit_into_a_debit_or_a_zero() {
    let root = tempdir().unwrap();
    let id = "workbuddy";
    let mut before = wallet(id, "A", 12.95, None);
    before["packageExpiresAt"] = json!(ts(2).timestamp_millis());
    add(root.path(), 0, vec![before.clone()]);
    add(root.path(), 1, vec![before]);
    assert_eq!(latest(root.path(), id)["dailyTotals"]["积分"], 0.);
    for t in [2, 3] {
        add(root.path(), t, vec![wallet(id, "A", 0., None)]);
        let row = latest(root.path(), id);
        assert!(row["dailyTotals"]["积分"].is_null(), "{row}");
        assert!(row["dailyDelta"].is_null());
        let days = history_days(&json!([row]), &json!({}), &json!({}));
        let entry = &days[today()]["entries"][0];
        assert_eq!(entry["displayConsumed"], "仅余额");
        assert_eq!(entry["observedZero"], false);
    }
    add(root.path(), 4, vec![wallet(id, "A", 50., None)]);
    add(root.path(), 5, vec![wallet(id, "A", 45., None)]);
    assert_eq!(latest(root.path(), id)["dailyTotals"]["积分"], 5.);
}

#[test]
fn workbuddy_expiry_is_scoped_to_the_wallet_and_never_masks_counters() {
    let root = tempdir().unwrap();
    let id = "workbuddy";
    let mut a = wallet(id, "A", 120., None);
    a["packageExpiresAt"] = json!(ts(0).timestamp_millis());
    add(root.path(), -3, vec![a]);
    add(root.path(), -2, vec![wallet(id, "B", 50., None)]);
    add(root.path(), 0, vec![wallet(id, "B", 48., None)]);
    add(root.path(), 1, vec![wallet(id, "A", 20., None)]);
    let row = latest(root.path(), id);
    assert_eq!(row["dailyTotals"]["积分"], 2.);
    assert_eq!(row["overnightTotals"]["积分"], 2.);
    let mut c = wallet(id, "C", 200., Some(30.));
    c["packageExpiresAt"] = json!(ts(3).timestamp_millis());
    add(root.path(), 2, vec![c]);
    add(root.path(), 3, vec![wallet(id, "C", 100., Some(34.))]);
    assert_eq!(latest(root.path(), id)["dailyTotals"]["积分"], 6.);
    // Same remote account but a new local source starts its own baseline.
    let mut new_source = wallet(id, "A", 1., None);
    new_source["localAccountID"] = json!("new:r1");
    let config = json!({"providers":{"workbuddy":{"activeAccount":"new","quotaRevision":"r1"}}});
    history::record_at(
        root.path(),
        &batch(vec![new_source], 4),
        &config,
        None,
        ts(4).date_naive(),
    )
    .unwrap();
    let row = latest(root.path(), id);
    assert_eq!(row["dailyTotals"]["积分"], 6.);
    assert_eq!(row["balance"], 1.);
}

#[test]
fn replay_deadline_shifts_reset_and_rebounds() {
    type Reading = (i64, f64, i64);
    let cases: [(&[Reading], f64); 4] = [
        (
            &[
                (0, 48., 300000),
                (5, 12., 390000),
                (6, 48., 300000),
                (10, 21., 390001),
            ],
            9.,
        ),
        (&[(0, 48., 300000), (5, 47., 300001), (10, 48., 300000)], 0.),
        (
            &[(0, 90., 10), (5, 95., 10), (11, 2., 1000), (12, 3., 1000)],
            8.,
        ),
        (
            &[
                (0, 18., 1000),
                (1, 19., 1000),
                (1, 19., 1000),
                (2, 19., 1000),
            ],
            1.,
        ),
    ];
    for (events, expected) in cases {
        let root = tempdir().unwrap();
        for &(t, used, end) in events {
            add(root.path(), t, vec![quota("codex", used, Some(end))]);
        }
        assert_eq!(
            latest(root.path(), "codex")["dailyTotals"]["周期：本周"],
            expected
        );
    }
    let root = tempdir().unwrap();
    for t in 0..102 {
        add(
            root.path(),
            t,
            vec![quota("codex", 18. + (t % 2) as f64, Some(1000))],
        );
    }
    assert_eq!(
        latest(root.path(), "codex")["dailyTotals"]["周期：本周"],
        1.
    );
}

#[test]
fn midnight_partial_and_expired_snapshots() {
    for id in ["codex", "opencode", "claude"] {
        let root = tempdir().unwrap();
        for (t, n) in [(-90, 80.), (-60, 78.), (0, 80.), (1, 79.), (2, 80.)] {
            add(root.path(), t, vec![quota(id, n, Some(10))]);
        }
        assert_eq!(latest(root.path(), id)["dailyTotals"]["周期：本周"], 0.);
        add(root.path(), 12, vec![quota(id, 1., Some(5000))]);
        add(root.path(), 14, vec![quota(id, 98., Some(10))]);
        assert_eq!(latest(root.path(), id)["remainingPercent"], 99.);
        add(
            root.path(),
            15,
            vec![provider(
                id,
                vec![meter("本周", 98., Some(10)), meter("本月", 12., None)],
            )],
        );
        assert_eq!(latest(root.path(), id)["remainingPercent"], 88.);
        add(root.path(), 16, vec![quota(id, 2., Some(5000))]);
        let entry = latest(root.path(), id);
        assert_eq!(entry["dailyTotals"]["周期：本周"], 2.);
        assert_eq!(entry["windowResets"]["本周"], 1);
        let days = history_days(&json!([entry]), &json!({}), &json!({}));
        let row = &days[today()]["entries"][0];
        assert!(row["accountScope"].is_null());
        assert_eq!(row["displayConsumed"], "2% 周额度");
    }
}

#[test]
fn regression_wallet_gaps_do_not_become_today_spending() {
    let root = tempdir().unwrap();
    for (t, who, n) in [
        (-130000, "a", 100.),
        (-129000, "b", 50.),
        (-43000, "b", 50.),
        (10, "a", 40.),
    ] {
        add(root.path(), t, vec![wallet("deepseek", who, n, None)]);
    }
    let row = latest(root.path(), "deepseek");
    assert!(row["dailyTotals"].is_null());
    assert_eq!(
        history_days(&json!([row]), &json!({}), &json!({}))[today()]["level"],
        0
    );
    add(root.path(), 20, vec![wallet("deepseek", "a", 35., None)]);
    assert_eq!(latest(root.path(), "deepseek")["dailyTotals"]["CNY"], 5.);
}

#[test]
fn regression_wallet_midnight_uses_only_witnessed_samples() {
    let root = tempdir().unwrap();
    for (t, who, n) in [
        (-20, "a", 100.),
        (-10, "b", 50.),
        (1, "b", 48.),
        (2, "a", 80.),
    ] {
        add(root.path(), t, vec![wallet("deepseek", who, n, None)]);
    }
    let row = latest(root.path(), "deepseek");
    assert_eq!(row["dailyTotals"]["CNY"], 22.);
    assert_eq!(row["openingBalances"]["|a|CNY"], 100.);
    assert_eq!(row["openingBalances"]["|b|CNY"], 50.);
    // Swift copied all previous wallets, including dormant ones. Only a
    // matching opening or the active identity proves observation yesterday.
    let old = (time().date_naive() - Days::new(1)).to_string();
    let legacy = json!([{"date":old, "provider":"deepseek", "identity":"|b|CNY",
        "walletSamples":{"|a|CNY":{"balance":100.},"|b|CNY":{"balance":50.},"|c|CNY":{"balance":30.}},
        "openingBalances":{"|b|CNY":50.,"|c|CNY":30.},"balanceUnit":"CNY","balance":50.}]);
    fs::write(root.path().join("history.json"), legacy.to_string()).unwrap();
    for (t, who, n) in [(10, "a", 40.), (11, "b", 49.), (12, "c", 28.)] {
        add(root.path(), t, vec![wallet("deepseek", who, n, None)]);
    }
    assert_eq!(latest(root.path(), "deepseek")["dailyTotals"]["CNY"], 3.);
}

#[test]
fn regression_mixed_currency_does_not_invent_a_heatmap_percentage() {
    let root = tempdir().unwrap();
    for (i, (who, unit, n)) in [
        ("a", "CNY", 100.),
        ("a", "CNY", 90.),
        ("b", "USD", 10.),
        ("b", "USD", 8.),
        ("a", "CNY", 75.),
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = wallet("deepseek", who, n, None);
        p["metrics"][0]["currency"] = json!(unit);
        add(root.path(), i as i64, vec![p]);
    }
    let row = latest(root.path(), "deepseek");
    assert_eq!(row["openingBalances"], json!({"|a|CNY":100.,"|b|USD":10.}));
    let days = history_days(&json!([row]), &json!({}), &json!({}));
    let displayed = &days[today()]["entries"][0];
    assert_eq!(displayed["consumptionLines"], json!(["¥25.00", "US$2.00"]));
    assert!(displayed["consumptionPercent"].is_null());
    assert_eq!(days[today()]["level"], 5);
}

#[test]
fn regression_weekly_floor_requires_a_matching_local_source() {
    let reset = ts(604800).timestamp();
    let local =
        json!({(today()):{"firstWeekly":{"time":ts(1).timestamp(),"used":1.,"reset":reset}}});
    let default_cli = json!({"providers":{"codex":{"useLocalLogin":true}}});
    for settings in [
        json!({"useLocalLogin":false,"activeAccount":"B","accounts":[{"id":"A"},{"id":"B"}]}),
        json!({"useLocalLogin":true,"activeAccount":"B","accounts":[{"id":"A"},{"id":"B"}]}),
        json!({"useLocalLogin":true,"activeAccount":"B","accounts":[{"id":"A"}]}),
        json!({"useLocalLogin":true,"accounts":[null]}),
        json!({"useLocalLogin":true,"accounts":"invalid"}),
        json!({"useLocalLogin":true,"enabled":"false"}),
        json!({"useLocalLogin":true,"authPath":false}),
        json!({"useLocalLogin":true,"token":"<manual>"}),
        json!({"useLocalLogin":true,"authPath":"alternate/auth.json"}),
        json!({"useLocalLogin":true,"codexHome":"other"}),
        json!({"useLocalLogin":false}),
        json!({}),
    ] {
        let root = tempdir().unwrap();
        let mut reading = quota("codex", 80., Some(604800));
        reading["account"] = json!("B");
        reading["localAccountID"] = json!(local_account_id(&settings));
        let cfg = json!({"providers":{"codex":settings}});
        record(root.path(), &batch(vec![reading], 100), &cfg).unwrap();
        let doc = load_history(root.path()).unwrap();
        for view in [&cfg, &default_cli] {
            let days = history_days(&doc, &local, view);
            let row = &days[today()]["entries"][0];
            assert_eq!(row["lowerBound"], false);
            assert_eq!(row["remainingNumber"], "20%");
        }
    }
    let root = tempdir().unwrap();
    let cfg = json!({"providers":{"codex":{"useLocalLogin":true,"activeAccount":"A",
        "authPath":"~/.codex/auth.json","accounts":[{"id":"A","useLocalLogin":true,"authPath":"~/.codex/auth.json"}]}}});
    let mut sample = quota("codex", 80., Some(604800));
    sample["localAccountID"] = json!("A");
    record(root.path(), &batch(vec![sample], 100), &cfg).unwrap();
    let days = history_days(&load_history(root.path()).unwrap(), &local, &cfg);
    assert_eq!(days[today()]["entries"][0]["consumedNumber"], "≥79%");
}

#[test]
fn regression_token_replay_normalizes_optional_fields_even_on_append() {
    for append in [false, true] {
        let (home, dir, path) = source();
        let line = log_line(1, 10, 10);
        let mut replay: Value = serde_json::from_str(&line).unwrap();
        replay["payload"]["info"]["last_token_usage"]["reasoning_output_tokens"] = json!(0);
        let read = || {
            refresh_local(
                &dir,
                home.path(),
                &json!({"providers":{"opencode":{"enabled":false}}}),
            )
            .unwrap()[today()]["tokens"]
                .clone()
        };
        fs::write(&path, &line).unwrap();
        if append {
            assert_eq!(read(), 10);
        }
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{replay}").unwrap();
        assert_eq!(read(), 10);
        write!(file, "{}", log_line(2, 10, 20)).unwrap();
        assert_eq!(read(), 20);
    }
}

#[test]
fn cross_day_wallet_baseline_and_local_only_floor() {
    let root = tempdir().unwrap();
    for (t, b) in [(-100, 100.), (-60, 50.), (1, 50.), (5, 40.)] {
        add(root.path(), t, vec![wallet("deepseek", "A", b, None)]);
    }
    let cfg =
        json!({"providers":{"codex":{"useLocalLogin":true}},"providerOrder":["deepseek","codex"]});
    record(
        root.path(),
        &batch(vec![quota("codex", 21., Some(604800))], 10),
        &cfg,
    )
    .unwrap();
    let doc = load_history(root.path()).unwrap();
    let local = json!({(today()):{"firstWeekly":{"time":ts(1).timestamp(),"used":12.,"reset":ts(604800).timestamp()}}});
    let days = history_days(&doc, &local, &cfg);
    let rows = &days[today()]["entries"];
    assert_eq!(rows[0]["consumptionPercent"], 20.);
    assert_eq!(rows[0]["displayConsumed"], "¥10.00");
    assert_eq!(rows[1]["lowerBound"], true);
    assert_eq!(rows[1]["consumedNumber"], "≥9%");
    assert_eq!(rows[1]["consumedUnit"], "周额度");
    assert_eq!(rows[1]["remainingNumber"], "79%");
    assert_eq!(days[today()]["level"], 3);
    assert_eq!(history_stats(&days, &today())["streak"], 2);
    assert_eq!(load_history(root.path()).unwrap(), doc);
    let mut row = latest(root.path(), "codex");
    row["dailyTotals"] = json!({"周期：5 小时":1.});
    assert!(weekly_lower_bound(&row, &local[today()]["firstWeekly"]).is_none());
    row["dailyTotals"] = json!({"周期：本周":10.});
    assert!(weekly_lower_bound(&row, &local[today()]["firstWeekly"]).is_none());
    row["dailyTotals"] = Value::Null;
    row["windowEnds"]["本周"] = json!(ts(604861).timestamp_millis());
    assert!(weekly_lower_bound(&row, &local[today()]["firstWeekly"]).is_none());
}
#[test]
fn local_tokens_and_remaining_only_are_independent_of_quota_levels() {
    let key = today();
    let view = |entries: Value, tokens: Value| {
        let local = json!({(&key): {"tokens":tokens}});
        let days = history_days(&entries, &local, &json!({}));
        (days[&key].clone(), history_stats(&days, &key))
    };
    let none = json!([]);
    let balance = json!([{"provider":"doubao","date":key,"balanceUnit":"额度","balance":0.}]);
    let baseline = json!([{"provider":"codex","date":key,"remainingPercent":92.}]);
    let zero = json!([{"provider":"codex","date":key,"dailyTotals":{"周期：本周":0.}}]);
    let spent = json!([{"provider":"codex","date":key,"dailyTotals":{"周期：本周":21.}}]);
    for (entries, remaining, level) in [
        (none, false, 0),
        (balance, true, 0),
        (baseline, true, 0),
        (zero, false, 1),
        (spent, false, 3),
    ] {
        let (day, stats) = view(entries.clone(), Value::Null);
        assert_eq!(day["remainingOnly"], remaining);
        assert_eq!(day["level"], level);
        assert_eq!(day["active"], level > 1);
        for n in [json!(-1), json!(0), json!("1"), json!(1)] {
            let (with_local, counts) = view(entries.clone(), n);
            for field in ["remainingOnly", "level", "active", "average"] {
                assert_eq!(with_local[field], day[field]);
            }
            assert_eq!(counts, stats);
        }
    }
}

#[test]
fn daily_labels_dont_mix_periods_or_round_tiny_values_to_zero() {
    let rows = json!([{"date":today(),"provider":"codex","dailyTotals":{"周期：5 小时":0,"周期：本周":5}},
        {"date":today(),"provider":"deepseek","dailyTotals":{"CNY":0.001},"balanceUnit":"CNY","balance":0.006},
        {"date":today(),"provider":"workbuddy","dailyTotals":{"积分":0},"balance":400.,"balanceUnit":"积分"},
        {"date":today(),"provider":"doubao","balanceUnit":"额度","balance":123.}]);
    let days = history_days(
        &rows,
        &json!({}),
        &json!({"providerOrder":["codex","deepseek","workbuddy","doubao"]}),
    );
    let r = &days[today()]["entries"];
    assert_eq!(r[0]["consumptionLines"], json!(["本周 5%"]));
    assert_eq!(r[1]["displayConsumed"], "<¥0.01");
    assert_eq!(r[1]["displayRemaining"], "<¥0.01");
    assert_eq!(r[2]["displayConsumed"], "未见消耗");
    assert_eq!(r[3]["displayConsumed"], "仅余额");
    assert_eq!(
        reset_text(&meter("本周", 10., Some(90000)), ts(0).timestamp_millis())["short"],
        "1d 1h"
    );
    assert!(reset_text(&meter("本周", 0., Some(90000)), ts(0).timestamp_millis()).is_null());
    assert_eq!(
        primary_metric(&provider(
            "codex",
            vec![meter("5 小时", 20., None), meter("本周", 100., None)]
        ))
        .unwrap()["label"],
        "本周"
    );
}

fn source() -> (TempDir, PathBuf, PathBuf) {
    let root = tempdir().unwrap();
    let dir = root.path().join("statistics");
    let path = root
        .path()
        .join(".codex/sessions/fixture-00000000-0000-4000-8000-000000000001.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    (root, dir, path)
}
fn log_line(seconds: i64, n: i64, cumulative: i64) -> String {
    let row = json!({"timestamp":ts(seconds).to_rfc3339(),"payload":{"type":"token_count","info":{
        "last_token_usage":{"input_tokens":n-1,"cached_input_tokens":1,"output_tokens":1,"total_tokens":n},
        "total_token_usage":{"total_tokens":cumulative}},
        "rate_limits":{"limit_id":"codex","primary":{"window_minutes":10080,"used_percent":12.5,"resets_at":ts(604800).timestamp()}}}});
    format!("{row}\n")
}

#[test]
fn append_replay_rewrite_truncate_and_restore() {
    let (home, dir, path) = source();
    let read = || refresh_local(&dir, home.path(), &json!({})).unwrap();
    let model = format!(
        "{}\n",
        json!({"timestamp":ts(0).to_rfc3339(),"payload":{"type":"thread_settings_applied","thread_settings":{"model":"fixture-model"}}})
    );
    let line = log_line(1, 15, 55);
    fs::write(&path, format!("{model}{line}")).unwrap();
    let summary = read();
    assert_eq!(summary[today()]["tokens"], 15);
    assert_eq!(summary[today()]["firstWeekly"]["used"], 12.5);
    assert_eq!(summary[today()]["models"], json!(["fixture-model"]));
    assert_eq!(read(), summary);
    let archive = fs::read_to_string(dir.join("local-usage.json")).unwrap();
    assert!(![
        "fixture-model",
        "payload",
        "fixture-",
        ".jsonl",
        "timestamp"
    ]
    .iter()
    .any(|s| archive.contains(s)));
    let preview = load_local(&dir, &json!({})).unwrap();
    assert_eq!(preview[today()]["models"], json!([]));
    assert_eq!(preview[today()]["retainedSources"], json!(["codex"]));
    let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
    write!(f, "{line}{}", log_line(2, 20, 75)).unwrap();
    assert_eq!(read()[today()]["tokens"], 35);
    assert_eq!(read()[today()]["models"], json!(["fixture-model"]));
    fs::write(
        &path,
        format!(
            "{model}{}{}{}",
            log_line(1, 25, 55),
            log_line(2, 20, 75),
            log_line(3, 30, 106)
        ),
    )
    .unwrap();
    assert_eq!(read()[today()]["tokens"], 75);
    fs::write(&path, log_line(2, 40, 75)).unwrap();
    assert_eq!(read()[today()]["tokens"], 40);
    let old = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, log_line(2, 39, 75)).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(read()[today()]["tokens"], 39);
    fs::rename(&path, path.with_extension("old")).unwrap();
    assert_eq!(read()[today()]["retainedSources"], json!(["codex"]));
    fs::write(&path, log_line(2, 41, 75)).unwrap();
    assert_eq!(read()[today()]["tokens"], 41);
    assert_eq!(read()[today()]["retainedSources"], json!([]));
    fs::write(
        path.with_file_name("copy-00000000-0000-4000-8000-000000000001.jsonl"),
        log_line(2, 40, 75),
    )
    .unwrap();
    assert_eq!(read()[today()]["tokens"], 41);
    assert_eq!(
        load_local(&dir, &json!({"providers":{"codex":{"enabled":false}}})).unwrap(),
        json!({})
    );
}

#[test]
fn split_markers_huge_rows_and_incomplete_tail() {
    let (home, dir, path) = source();
    let mut file = fs::File::create(&path).unwrap();
    writeln!(file, "{{\"omit\":\"{}\"}}", "x".repeat(1024 * 1024)).unwrap();
    let mut pos = fs::metadata(&path).unwrap().len() as usize;
    let mut n = 0;
    for split in 1..b"\"token_count\"".len() {
        let row = log_line(split as i64, 3, split as i64);
        let mark = row.find("\"token_count\"").unwrap();
        // Reader overlaps successive 256 KiB blocks by the longest marker minus one.
        let step = 256 * 1024 - (b"\"thread_settings_applied\"".len() - 1);
        let next = 256 * 1024 + ((pos + mark + split) / step + 1) * step;
        let padding = next - pos - mark - split;
        write!(file, "{}{row}", " ".repeat(padding)).unwrap();
        pos += row.len() + padding;
        n += 3;
    }
    let row = log_line(35, 7, 123);
    write!(
        file,
        "{}{}",
        " ".repeat(1024 * 1024),
        &row[..row.len() - 10]
    )
    .unwrap();
    let read = || refresh_local(&dir, home.path(), &json!({})).unwrap();
    assert_eq!(read()[today()]["tokens"], n);
    write!(file, "{}", &row[row.len() - 10..]).unwrap();
    assert_eq!(read()[today()]["tokens"], n + 7);
    assert_eq!(read()[today()]["tokens"], n + 7);
}
#[test]
fn midnight_log_and_retention() {
    let (home, dir, path) = source();
    let yesterday = (time().date_naive() - Days::new(1)).to_string();
    let expired = (time().date_naive() - Days::new(36)).to_string();
    fs::write(
        &path,
        format!(
            "{}{}{}",
            log_line(-36 * 86400, 15, 15),
            log_line(-1, 30, 45),
            log_line(0, 20, 65)
        ),
    )
    .unwrap();
    let data = refresh_local(&dir, home.path(), &json!({})).unwrap();
    assert_eq!(data[&yesterday]["tokens"], 30);
    assert_eq!(data[today()]["tokens"], 20);
    assert!(data[&expired].is_null());
    fs::remove_file(&path).unwrap();
    fs::remove_file(dir.join("local-usage.json")).unwrap();
    assert_eq!(
        refresh_local(&dir, home.path(), &json!({})).unwrap(),
        json!({})
    );
    fs::write(dir.join("local-usage.json"), "{invalid").unwrap();
    assert_eq!(
        refresh_local(&dir, home.path(), &json!({})).unwrap(),
        json!({})
    );
}

#[test]
fn sqlite_messages_and_retained_sources() {
    let (home, dir, path) = source();
    let db = database_path(home.path());
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let sql = Connection::open(&db).unwrap();
    sql.execute_batch(
        "CREATE TABLE session_message(type TEXT,time_created INTEGER,data TEXT,session_id TEXT)",
    )
    .unwrap();
    let now = Local::now().timestamp_millis();
    let message = json!({"cost":2.,"modelID":"db-fixture","tokens":{"input":101,"output":13,"cacheRead":20,"reasoning":5}});
    for (role, when, value) in [
        ("assistant", now, message.to_string()),
        ("user", now, message.to_string()),
        ("assistant", now + 60_000, message.to_string()),
        ("assistant", now, "bad".into()),
    ] {
        sql.execute(
            "INSERT INTO session_message VALUES(?1,?2,?3,'one')",
            params![role, when, value],
        )
        .unwrap();
    }
    drop(sql);
    fs::write(&path, log_line(1, 10, 10)).unwrap();
    let read = || refresh_local(&dir, home.path(), &json!({})).unwrap();
    let rows = read();
    assert_eq!(rows[today()]["tokens"], 124);
    assert_eq!(rows[today()]["cachedTokens"], 21);
    assert_eq!(rows[today()]["costUSD"], 2.);
    assert_eq!(rows[today()]["openCodeTokens"], 114);
    assert_eq!(rows[today()]["codexTokens"], 10);
    assert_eq!(rows[today()]["models"], json!(["db-fixture"]));
    assert!(!fs::read_to_string(dir.join("local-usage.json"))
        .unwrap()
        .contains("db-fixture"));
    fs::rename(&db, db.with_extension("old")).unwrap();
    assert_eq!(read()[today()]["retainedSources"], json!(["opencode"]));
    fs::rename(db.with_extension("old"), &db).unwrap();
    assert_eq!(read(), rows);
    let disabled = json!({"providers":{"opencode":{"costEnabled":false}}});
    assert_eq!(
        refresh_local(&dir, home.path(), &disabled).unwrap()[today()]["tokens"],
        10
    );
}
#[test]
fn sqlite_fallback_schema_and_snapshot_costs() {
    let (home, _, _) = source();
    let db = database_path(home.path());
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let sql = Connection::open(&db).unwrap();
    sql.execute_batch("CREATE TABLE session_v2(time_created INTEGER,cost REAL,tokens_input INTEGER,tokens_output INTEGER,model TEXT)").unwrap();
    sql.execute(
        "INSERT INTO session_v2 VALUES(?1,2.5,8,9,'fixture')",
        [Local::now().timestamp()],
    )
    .unwrap();
    let daily = database_daily(&db, 7).unwrap();
    assert_eq!(daily.len(), 7);
    assert_eq!(daily[6]["tokens"]["input"], 8);
    assert_eq!(daily[6]["sessions"], 1);
    let p = json!({"id":"opencode","cost":{"today":3.,"last7Days":5.,"tokens":{"today":{"input":"12","output":-2,"cacheRead":7.5}}}});
    assert_eq!(
        cost_summary(home.path(), &p, &json!({}), 1)["tokens"]["cacheRead"],
        7
    );
    assert_eq!(
        cost_summary(home.path(), &p, &json!({}), 1)["tokens"]["output"],
        0
    );
    assert_eq!(cost_summary(home.path(), &p, &json!({}), 7)["cost"], 5.);
    assert_eq!(
        cost_summary(home.path(), &Value::Null, &json!({}), 7)["cost"],
        2.5
    );
    sql.execute(
        "INSERT INTO session_v2 VALUES(?1,1.0,9,8,'fixture')",
        [Local::now().timestamp()],
    )
    .unwrap();
    assert_eq!(database_daily(&db, 7).unwrap()[6]["cost"], 3.5);
}
#[test]
fn legacy_array_corrupt_backup_and_no_symlinks() {
    let root = tempdir().unwrap();
    let path = root.path().join("history.json");
    let legacy = json!([{"date":today(),"provider":"legacy","dailyDelta":3,"deltaUnit":"积分"}]);
    fs::write(&path, legacy.to_string()).unwrap();
    add(root.path(), 1, vec![quota("codex", 20., None)]);
    assert_eq!(latest(root.path(), "legacy")["dailyDelta"], 3);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::read_dir(root.path().join("backups")).unwrap().count(),
        1
    );
    fs::write(&path, "[malformed").unwrap();
    assert!(load_history(root.path()).is_err());
    add(root.path(), 2, vec![quota("codex", 22., None)]);
    let damaged = fs::read_dir(root.path())
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().contains("corrupt-"))
        .unwrap();
    assert_eq!(fs::read_to_string(damaged.path()).unwrap(), "[malformed");
    let original = root.path().join("untouched");
    fs::rename(&path, &original).unwrap();
    symlink(&original, &path).unwrap();
    let saved = fs::read(&original).unwrap();
    assert!(record(
        root.path(),
        &batch(vec![quota("codex", 33., None)], 3),
        &json!({})
    )
    .is_err());
    assert_eq!(fs::read(&original).unwrap(), saved);
}
#[test]
fn multiprocess_writer() {
    if let (Some(root), Some(id)) = (
        std::env::var_os("AQB_CHILD_DATA_DIR"),
        std::env::var_os("AQB_CHILD_METER"),
    ) {
        let root = PathBuf::from(root);
        let id = id.to_string_lossy();
        for n in 0..4 {
            add(&root, n, vec![quota(&id, 20. + n as f64, None)]);
        }
        return;
    }
    let root = tempdir().unwrap();
    let mut jobs = vec![];
    for id in ["codex", "claude", "opencode"] {
        jobs.push(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::multiprocess_writer"])
                .env("AQB_CHILD_DATA_DIR", root.path())
                .env("AQB_CHILD_METER", id)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
    }
    for job in &mut jobs {
        assert!(job.wait().unwrap().success())
    }
    for id in ["codex", "claude", "opencode"] {
        assert_eq!(latest(root.path(), id)["dailyTotals"]["周期：本周"], 3.)
    }
}

#[test]
fn aggregate_validation_unknown_schemas_and_recovery() {
    let root = tempdir().unwrap();
    let p = root.path().join("history.json");
    let newer = json!({"schema":2,"entries":[]}).to_string();
    fs::write(&p, &newer).unwrap();
    assert!(record(
        root.path(),
        &batch(vec![quota("codex", 5., None)], 2),
        &json!({})
    )
    .is_err());
    assert_eq!(fs::read_to_string(&p).unwrap(), newer);
    fs::remove_file(&p).unwrap();
    let raw =
        json!({"day":today(),"deepseek":{"lastBalance":10.,"spent":1.,"identity":"|sample|CNY"}});
    fs::write(root.path().join("usage.json"), raw.to_string()).unwrap();
    let mut provider = wallet("deepseek", "sample", 8., None);
    provider["cost"] =
        json!({"currency":"USD","today":1.5,"tokens":{"today":{"input":41,"output":5}}});
    let s = batch(vec![provider], 1);
    record(root.path(), &s, &json!({})).unwrap();
    assert_eq!(spending(root.path(), &s).unwrap()["deepseek"], 3.);
    let history = load_history(root.path()).unwrap();
    assert_eq!(history_cost(&history, "deepseek", 7)["tokens"]["input"], 41);
    assert_eq!(history_values(&history, "deepseek", 7, true), vec![None; 7]);
}
#[test]
fn legacy_swift_archive_loads_without_model_or_source_access() {
    let root = tempdir().unwrap();
    let zone = std::env::var("TZ").unwrap_or_else(|_| iana_time_zone::get_timezone().unwrap());
    let legacy_row = json!({"tokens":40,"openCodeTokens":0,"inputTokens":35,"outputTokens":5,
        "cachedTokens":0,"costUSD":0,"hasCost":false,"modelLines":[[5,55]],"fileBytes":100,"fileVersion":"legacy"});
    let expired = (time().date_naive() - Days::new(41)).to_string();
    let data = json!({"timeZone":zone, "codex":{(today()):{"opaque":legacy_row},(expired.clone()):{"opaque":legacy_row}}, "opencode":{}});
    let file = root.path().join("local-usage.json");
    fs::write(&file, data.to_string()).unwrap();
    assert_eq!(
        load_local(root.path(), &json!({})).unwrap()[today()]["tokens"],
        40
    );
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    let actual = refresh_local(root.path(), root.path(), &json!({})).unwrap();
    assert_eq!(actual[today()]["retainedSources"], json!(["codex"]));
    assert!(!fs::read_to_string(file).unwrap().contains(&expired));
}
#[test]
fn alert_bounds_never_format_a_zero_or_an_inconsistent_comparison() {
    let active = json!({"provider":"codex","date":today(),"identity":"||","localWeeklySource":true,"windows":{"本周":1.},
        "windowEnds":{"本周":ts(6000).timestamp_millis()},"usedPercent":1.005,"updatedAt":ts(50).to_rfc3339()});
    let local = json!({(today()):{"firstWeekly":{"time":ts(1).timestamp(),"reset":ts(6000).timestamp(),"used":1.}}});
    let view = history_days(&json!([active]), &local, &json!({}));
    let row = &view[today()]["entries"][0];
    assert_eq!(row["consumedNumber"], ">0%");
    assert!(row["comparison"].is_null());
    assert!(!row["displayConsumed"].as_str().unwrap().contains("≥<"));
    let old = (time().date_naive() - Days::new(1)).to_string();
    let first = json!({"date":old,"provider":"trae","identity":"|A|","dailyTotals":{"积分":2},"balanceUnit":"积分"});
    let mut next = first.clone();
    next["date"] = json!(today());
    next["dailyTotals"]["积分"] = json!(5);
    let view = history_days(&json!([first, next]), &json!({}), &json!({}));
    assert_eq!(
        view[today()]["entries"][0]["comparison"]["caption"],
        "高于前一天"
    );
    next["identity"] = json!("|B|");
    let view = history_days(&json!([first, next]), &json!({}), &json!({}));
    assert!(view[today()]["entries"][0]["comparison"].is_null());
}

#[test]
fn parity_zero_period_tooltip_and_missing_are_distinct() {
    let day = today();
    let doc = json!([{"date":day,"provider":"codex","dailyTotals":{"周期：本周":0}},
                   {"date":day,"provider":"opencode","remainingPercent":90}]);
    let all = history_days(
        &doc,
        &json!({}),
        &json!({"providerOrder":["codex","opencode"]}),
    );
    let rows = &all[&day]["entries"];
    assert_eq!(rows[0]["consumptionLines"], json!(["0%"]));
    assert_eq!(rows[0]["displayConsumed"], "未见消耗");
    assert_eq!(rows[1]["consumptionLines"], json!([]));
    assert_eq!(rows[1]["displayConsumed"], "未记录");
}

#[test]
fn parity_returning_to_prior_currency_uses_its_own_wallet() {
    let root = tempdir().unwrap();
    for (i, (account, unit, n)) in [
        ("a", "CNY", 100.),
        ("a", "CNY", 95.),
        ("b", "USD", 20.),
        ("b", "USD", 18.),
        ("a", "CNY", 93.),
        ("a", "USD", 30.),
        ("a", "CNY", 92.),
        ("b", "USD", 15.),
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = wallet("deepseek", account, n, None);
        p["metrics"][0]["currency"] = json!(unit);
        add(root.path(), i as i64, vec![p]);
    }
    let row = latest(root.path(), "deepseek");
    assert_eq!(row["dailyTotals"]["CNY"], 8.);
    assert_eq!(row["dailyTotals"]["USD"], 5.);
    assert_eq!(row["activeIntervals"], 5);
}

#[test]
fn split_event_keeps_reusable_proof_and_validates_old_bytes() {
    let (home, dir, path) = source();
    let prefix = format!("{}\n", " ".repeat(256 * 1024 - 96));
    let line = log_line(1, 11, 11);
    fs::write(&path, format!("{prefix}{line}")).unwrap();
    let refresh =
        || refresh_local(&dir, home.path(), &json!({})).unwrap()[today()]["tokens"].clone();
    let proof = || {
        let archive: Value =
            serde_json::from_slice(&fs::read(dir.join("local-usage.json")).unwrap()).unwrap();
        archive["codex"][today()]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()["eventDigest"]
            .is_string()
    };
    assert_eq!(refresh(), 11);
    assert!(proof());
    let tail = log_line(2, 14, 25);
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(format!("{line}{tail}").as_bytes())
        .unwrap();
    assert_eq!(refresh(), 25);
    assert!(proof());
    let changed = log_line(1, 16, 11);
    assert_eq!(changed.len(), line.len());
    fs::write(
        &path,
        format!("{prefix}{changed}{changed}{tail}{}", log_line(3, 15, 40)),
    )
    .unwrap();
    assert_eq!(refresh(), 45);
    assert!(proof());
}

#[test]
fn parity_zh_currency_in_history() {
    let doc = json!([{"date":today(),"provider":"deepseek","balanceUnit":"USD","balance":3.2,"dailyTotals":{"USD":1.75}}]);
    let days = history_days(&doc, &json!({}), &json!({}));
    let row = &days[today()]["entries"][0];
    assert_eq!(row["displayConsumed"], "US$1.75");
    assert_eq!(row["displayRemaining"], "US$3.20");
}

#[test]
fn marker_scan_matches_line_by_line_counts_and_proof() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use sha2::{Digest, Sha256};
    let (home, dir, path) = source();
    let mut out = fs::File::create(&path).unwrap();
    let mut offset = 0_u64;
    let mut digest = Sha256::new();
    let mut total = 0;
    for i in 1..=300 {
        let padding = if i == 101 {
            512 * 1024
        } else {
            ((i * 7919) % 13051) as usize
        };
        let s = "x".repeat(padding);
        let mut event: Value = serde_json::from_str(&log_line(i, 5, i * 5)).unwrap();
        event["extra"] = json!(["thread_settings_applied", "token_count", s]);
        let record=match i%5 {
            0=>json!({"unused":s}).to_string(),
            1=>format!(r#"{{"type":"token_count","a":"{s}""#),
            2=>json!({"timestamp":ts(i).to_rfc3339(),"payload":{"type":"thread_settings_applied","thread_settings":{"model":"fixture"}},"extra":s}).to_string(),
            _=>{total+=5;event.to_string()}
        };
        if record.contains(r#""token_count""#) || record.contains(r#""thread_settings_applied""#) {
            digest.update(offset.to_le_bytes());
            digest.update((record.len() as u64).to_le_bytes());
            digest.update(record.as_bytes());
        }
        offset += record.len() as u64 + 1;
        writeln!(out, "{record}").unwrap();
    }
    let summary = refresh_local(&dir, home.path(), &json!({})).unwrap();
    assert_eq!(summary[today()]["tokens"], total);
    assert_eq!(summary[today()]["models"], json!(["fixture"]));
    let archive: Value =
        serde_json::from_slice(&fs::read(dir.join("local-usage.json")).unwrap()).unwrap();
    let row = archive["codex"][today()]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(row["eventDigest"], STANDARD.encode(digest.finalize()));
}

#[test]
fn large_valid_archive_does_not_disappear_when_loaded_offline() {
    let root = tempdir().unwrap();
    let zone = std::env::var("TZ").unwrap_or_else(|_| iana_time_zone::get_timezone().unwrap());
    let row = json!({"tokens":40,"openCodeTokens":0,"inputTokens":35,"outputTokens":5,"cachedTokens":0,"costUSD":0,"hasCost":false});
    let entries: serde_json::Map<_, _> = (0..5000).map(|i| (i.to_string(), row.clone())).collect();
    let data = json!({"timeZone":zone, "codex":{(today()):entries}, "opencode":{}});
    let file = root.path().join("local-usage.json");
    fs::write(&file, data.to_string()).unwrap();
    assert!(fs::metadata(&file).unwrap().len() > 512 * 1024);
    assert_eq!(
        load_local(root.path(), &json!({})).unwrap()[today()]["tokens"],
        200000
    );
}

#[test]
#[ignore = "synthetic throughput: 100k token events and a verified append"]
fn dense_performance() {
    use std::time::Instant;
    let (home, dir, path) = source();
    let mut file = std::io::BufWriter::new(fs::File::create(&path).unwrap());
    let base = log_line(5, 10, 12345678);
    const COUNT: i64 = 100_000;
    for i in 1..=COUNT {
        let event = base.replace("12345678", &(10 * i).to_string());
        file.write_all(event.as_bytes()).unwrap();
    }
    file.flush().unwrap();
    let size = fs::metadata(&path).unwrap().len();
    let read = |expect: i64| {
        let start = Instant::now();
        let d = refresh_local(&dir, home.path(), &json!({})).unwrap();
        let elapsed = start.elapsed();
        let row = &d[today()];
        for (k, m) in [
            ("tokens", 10),
            ("inputTokens", 9),
            ("outputTokens", 1),
            ("cachedTokens", 1),
        ] {
            assert_eq!(row[k], expect * m);
        }
        assert_eq!(row["firstWeekly"]["used"], 12.5);
        elapsed
    };
    let cold = read(COUNT);
    let warm = read(COUNT);
    let extra = format!(
        "{}{}",
        log_line(6, 10, 10 * COUNT),
        log_line(7, 10, 10 * (COUNT + 1))
    );
    file.write_all(extra.as_bytes()).unwrap();
    file.flush().unwrap();
    let append = read(COUNT + 1);
    eprintln!(
        "Dense {COUNT} events {size} bytes scan={cold:?} unchanged={warm:?} append={append:?}"
    );
}

#[test]
fn model_only_replacement_does_not_make_old_counts_look_live() {
    let (home, dir, path) = source();
    fs::write(&path, log_line(1, 15, 15)).unwrap();
    let read = || refresh_local(&dir, home.path(), &json!({})).unwrap();
    assert_eq!(read()[today()]["retainedSources"], json!([]));
    let model = json!({"timestamp":ts(2).to_rfc3339(),"payload":{"type":"thread_settings_applied","thread_settings":{"model":"later"}}});
    fs::write(&path, format!("{model}\n")).unwrap();
    let day = &read()[today()];
    assert_eq!(day["tokens"], 15);
    assert_eq!(day["models"], json!(["later"]));
    assert_eq!(day["retainedSources"], json!(["codex"]));
}

#[test]
fn opencode_without_recorded_cost_has_no_price_tag() {
    let (home, dir, _) = source();
    let db = database_path(home.path());
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let sql = Connection::open(&db).unwrap();
    sql.execute_batch(
        "CREATE TABLE session_v2(time_created INTEGER,tokens_input INTEGER,tokens_output INTEGER)",
    )
    .unwrap();
    sql.execute(
        "INSERT INTO session_v2 VALUES(?1,22,7)",
        [Local::now().timestamp()],
    )
    .unwrap();
    let result = refresh_local(&dir, home.path(), &json!({})).unwrap();
    assert_eq!(result[today()]["tokens"], 29);
    assert_eq!(result[today()]["hasCost"], false);
}

#[test]
#[ignore = "synthetic throughput: 20k archived numeric records"]
fn large_archive_performance() {
    let (home, dir, _) = source();
    fs::create_dir_all(&dir).unwrap();
    let zone = std::env::var("TZ").unwrap_or_else(|_| iana_time_zone::get_timezone().unwrap());
    let row = r#"{"tokens":40,"openCodeTokens":0,"inputTokens":35,"outputTokens":5,"cachedTokens":0,"costUSD":0,"hasCost":false}"#;
    let file = dir.join("local-usage.json");
    let mut writer = std::io::BufWriter::new(fs::File::create(&file).unwrap());
    write!(
        writer,
        "{{\"timeZone\":\"{zone}\",\"opencode\":{{}},\"codex\":{{\"{}\":{{",
        today()
    )
    .unwrap();
    for i in 0..20000 {
        if i > 0 {
            writer.write_all(b",").unwrap()
        }
        write!(writer, "\"{i}\":{row}").unwrap();
    }
    writer.write_all(b"}}}").unwrap();
    writer.flush().unwrap();
    let size = fs::metadata(&file).unwrap().len();
    let start = std::time::Instant::now();
    let result = refresh_local(&dir, home.path(), &json!({})).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(result[today()]["tokens"], 800000);
    assert_eq!(fs::metadata(&file).unwrap().len(), size);
    eprintln!("Archive {size} bytes warm scan={elapsed:?}");
}

#[test]
#[ignore = "synthetic 64 MiB archive"]
fn large_archive_is_read_only_even_beyond_the_write_size_limit() {
    let root = tempdir().unwrap();
    let zone = std::env::var("TZ").unwrap_or_else(|_| iana_time_zone::get_timezone().unwrap());
    let file = root.path().join("local-usage.json");
    let mut out = std::io::BufWriter::new(fs::File::create(&file).unwrap());
    let row = json!({"tokens":40,"openCodeTokens":0,"inputTokens":35,"outputTokens":5,"cachedTokens":0,"costUSD":0,"hasCost":false});
    let doc = json!({"timeZone":zone,"codex":{(today()):{"file":row}},"opencode":{}});
    write!(out, "{doc}").unwrap();
    let block = [b' '; 65536];
    for _ in 0..1024 {
        out.write_all(&block).unwrap()
    }
    out.flush().unwrap();
    let old = fs::metadata(&file).unwrap();
    assert_eq!(
        load_local(root.path(), &json!({})).unwrap()[today()]["tokens"],
        40
    );
    assert_eq!(
        old.modified().unwrap(),
        fs::metadata(&file).unwrap().modified().unwrap()
    );
}

#[test]
fn duplicate_rollout_in_preview_cannot_count_twice() {
    let dir = tempdir().unwrap();
    let zone = std::env::var("TZ").unwrap_or_else(|_| iana_time_zone::get_timezone().unwrap());
    let row = json!({"tokens":10,"openCodeTokens":0,"inputTokens":9,"outputTokens":1,"cachedTokens":0,"costUSD":0,"hasCost":false});
    let bytes = format!(
        r#"{{"timeZone":"{zone}","codex":{{"{}":{{"same":{row},"same":{row}}}}},"opencode":{{}}}}"#,
        today()
    );
    let file = dir.path().join("local-usage.json");
    fs::write(&file, &bytes).unwrap();
    assert!(load_local(dir.path(), &json!({})).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), bytes);
}

#[test]
fn return_to_quota_account_reuses_only_its_own_weekly_and_monthly_readings() {
    let dir = tempdir().unwrap();
    let sample = |account: &str, weekly: f64, monthly: f64| {
        let mut p = provider(
            "codex",
            vec![
                meter("本周", weekly, Some(604800)),
                meter("本月", monthly, Some(2500000)),
            ],
        );
        p["account"] = json!(account);
        p
    };
    add(dir.path(), -3, vec![sample("A", 10., 30.)]);
    add(dir.path(), -2, vec![sample("B", 80., 2.)]);
    add(dir.path(), 1, vec![sample("A", 12., 31.)]);
    let first = latest(dir.path(), "codex");
    assert_eq!(first["dailyTotals"]["周期：本周"], 2.);
    assert_eq!(first["dailyTotals"]["周期：本月"], 1.);
    add(dir.path(), 2, vec![sample("B", 81., 5.)]);
    add(dir.path(), 3, vec![sample("A", 15., 32.)]);
    let last = latest(dir.path(), "codex");
    assert_eq!(last["dailyTotals"]["周期：本周"], 6.);
    assert_eq!(last["dailyTotals"]["周期：本月"], 5.);
    assert_eq!(last["windows"]["本周"], 15.);
    assert_eq!(last["windows"]["本月"], 32.);
}

#[test]
fn multiple_quota_accounts_do_not_share_an_unattributed_weekly_floor() {
    let dir = tempdir().unwrap();
    for (n, (account, used)) in [("a", 4.), ("b", 79.), ("a", 12.), ("b", 80.)]
        .iter()
        .enumerate()
    {
        let mut p = quota("codex", *used, Some(604800));
        p["account"] = json!(account);
        record(
            dir.path(),
            &batch(vec![p], n as i64 + 1),
            &json!({"providers":{"codex":{"useLocalLogin":true}}}),
        )
        .unwrap();
    }
    let row = latest(dir.path(), "codex");
    assert_eq!(row["localWeeklySource"], true);
    let first = json!({"used":1.,"time":ts(1).timestamp(),"reset":ts(604800).timestamp()});
    assert_eq!(weekly_lower_bound(&row, &first), None);
    assert_eq!(row["dailyTotals"]["周期：本周"], 9.);
}

#[test]
fn fractional_balance_replay_preserves_ledger_bytes() {
    let dir = tempdir().unwrap();
    let amount = 632. / 7.;
    let p = wallet("deepseek", "A", amount, None);
    add(dir.path(), 2, vec![p.clone()]);
    let first = fs::read(dir.path().join("history.json")).unwrap();
    add(dir.path(), 2, vec![p]);
    assert!(fs::read(dir.path().join("history.json")).unwrap() == first);
    assert_eq!(
        latest(dir.path(), "deepseek")["balance"].as_f64(),
        Some(amount)
    );
}

#[test]
fn oversized_event_checkpoint_restores_without_rescanning_the_rollout() {
    let mut file = tempfile::tempfile().unwrap();
    let settings=json!({"timestamp":ts(0).to_rfc3339(),"payload":{"type":"thread_settings_applied","thread_settings":{"model":"fixture"}},"padding":"x".repeat(300*1024)}).to_string();
    let mut usage: Value = serde_json::from_str(&log_line(1, 12, 12)).unwrap();
    usage["padding"] = json!("q".repeat(320 * 1024));
    let count = usage.to_string();
    writeln!(file, "{settings}").unwrap();
    writeln!(file, "{count}").unwrap();
    let mut totals = scanner::Summary::default();
    scanner::restore(&file, [0, settings.len()], &mut totals).unwrap();
    let range = [settings.len() + 1, settings.len() + 1 + count.len()];
    totals.resume(&file, range).unwrap();
    assert_eq!(totals.last, Some(range));
    assert_eq!(totals.days[&time().date_naive()].models.len(), 1);
    assert!(totals.resume(&file, [range[0], range[1] + 4]).is_err());
    assert!(scanner::restore(&file, [10, 9], &mut totals).is_err());
}

#[test]
fn trae_counter_without_balance_remains_account_scoped_and_counted_once() {
    let dir = tempdir().unwrap();
    let reading = |account: &str, count: u32| {
        let mut p = provider("trae", vec![meter("基础用量", 5., None)]);
        p["account"] = json!(account);
        p["consumed"] = json!(count);
        p
    };
    // Some Trae responses carry consumed_amount with no total_amount.
    add(dir.path(), 1, vec![wallet("trae", "A", 80., Some(20.))]);
    add(dir.path(), 2, vec![reading("A", 21)]);
    add(dir.path(), 3, vec![reading("A", 22)]);
    assert_eq!(latest(dir.path(), "trae")["dailyTotals"]["积分"], 2.);
    add(dir.path(), 4, vec![reading("B", 120)]);
    add(dir.path(), 5, vec![reading("A", 26)]);
    add(dir.path(), 6, vec![reading("B", 123)]);
    assert_eq!(latest(dir.path(), "trae")["dailyTotals"]["积分"], 9.);
    for (account, expected) in [("A", 6.), ("B", 3.)] {
        let snap = batch(vec![reading(account, 0)], 7);
        assert_eq!(spending(dir.path(), &snap).unwrap()["trae"], expected);
    }
}

#[test]
fn malformed_revision_is_never_the_anonymous_account() {
    let dir = tempdir().unwrap();
    let snapshot = batch(vec![wallet("deepseek", "", 3., None)], 1);
    for key in ["activeAccount", "quotaRevision", "selectionRevision"] {
        let cfg = json!({"providers":{"deepseek":{(key):false}}});
        record(dir.path(), &snapshot, &cfg).unwrap();
        assert_eq!(current_accounts(&snapshot, &cfg)["providers"], json!([]));
    }
    for key in ["localAccountID", "selectionRevision"] {
        let mut invalid = snapshot.clone();
        invalid["providers"][0][key] = json!(42);
        record(dir.path(), &invalid, &json!({})).unwrap();
        assert_eq!(
            current_accounts(&invalid, &json!({}))["providers"],
            json!([])
        );
    }
    assert!(!dir.path().join("history.json").exists());
    assert!(!dir.path().join("usage.json").exists());
}

#[test]
fn imported_swift_rollouts_without_uuid_are_replaced_not_summed() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use sha2::{Digest, Sha256};
    let (home, dir, path) = source();
    let relative = "2026/01/fixture.jsonl";
    let file = path.parent().unwrap().join(relative);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::create_dir_all(&dir).unwrap();
    fs::write(&file, log_line(3, 24, 24)).unwrap();
    let id = |name: &str| STANDARD.encode(Sha256::digest(name.as_bytes()));
    // Swift dropFirst(root.path.count) keeps the separator.
    let swift = id(&format!("/{relative}"));
    let early_rust = id(relative);
    let other = id("/different/fixture.jsonl");
    let archive = dir.join("local-usage.json");
    let zone = std::env::var("TZ").unwrap_or_else(|_| iana_time_zone::get_timezone().unwrap());
    let row = |n: u32| {
        json!({"tokens":n,"openCodeTokens":0,"inputTokens":n-1,"outputTokens":1,
        "cachedTokens":0,"costUSD":0,"hasCost":false})
    };
    let run = || refresh_local(&dir, home.path(), &json!({})).unwrap();
    for keys in [vec![&swift], vec![&early_rust], vec![&swift, &early_rust]] {
        let mut day = json!({(&other):row(7)});
        for key in keys {
            day[key] = row(20);
        }
        let data = json!({"timeZone":zone, "codex":{(today()):day}, "opencode":{}});
        fs::write(&archive, data.to_string()).unwrap();
        assert_eq!(run()[today()]["tokens"], 31);
        let saved = fs::read_to_string(&archive).unwrap();
        assert!(!saved.contains("fixture"));
        let after: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(after["codex"][today()][&swift]["tokens"], 24);
        assert_eq!(after["codex"][today()][&other]["tokens"], 7);
        assert!(after["codex"][today()][&early_rust].is_null());
        assert_eq!(run()[today()]["tokens"], 31);
        assert_eq!(fs::read_to_string(&archive).unwrap(), saved);
    }
}

#[test]
fn secondary_weekly_is_observed_only_with_an_unambiguous_meter() {
    let (home, dir, path) = source();
    let reset = ts(604800).timestamp();
    let week = json!({"window_minutes":10080,"used_percent":11.,"resets_at":reset});
    let short = json!({"window_minutes":300,"used_percent":70.,"resets_at":ts(600).timestamp()});
    let write = |limits: &Value| {
        let mut event: Value = serde_json::from_str(&log_line(1, 15, 55)).unwrap();
        event["payload"]["rate_limits"] = limits.clone();
        fs::write(&path, format!("{event}\n")).unwrap();
        let day = &refresh_local(&dir, home.path(), &json!({})).unwrap()[today()];
        assert_eq!(day["tokens"], 15);
        day["firstWeekly"].clone()
    };
    let sample = write(&json!({"limit_id":"codex","primary":short,"secondary":week}));
    assert_eq!(sample["used"], 11.);
    let mut history = json!({"provider":"codex","date":today(),"windows":{"本周":17.},
        "windowEnds":{"本周":reset*1000},"usedPercent":17.,"updatedAt":ts(60).to_rfc3339()});
    assert_eq!(weekly_lower_bound(&history, &sample), None);
    history["localWeeklySource"] = json!(true);
    assert_eq!(weekly_lower_bound(&history, &sample), Some(6.));
    history["windows"]["5 小时"] = json!(85.);
    assert_eq!(weekly_lower_bound(&history, &sample), None);
    for invalid in [
        json!({"limit_id":"codex","primary":week,"secondary":{"window_minutes":10080,"used_percent":12.,"resets_at":reset}}),
        json!({"limit_id":"other","primary":short,"secondary":week}),
        json!({"limit_id":"codex","primary":short,"secondary":{"window_minutes":10080,"used_percent":100.1,"resets_at":reset}}),
        json!({"limit_id":"codex","primary":short,"secondary":{"window_minutes":10080,"used_percent":7.,"resets_at":ts(0).timestamp()}}),
        json!({"limit_id":"codex","primary":short,"secondary":{"used_percent":7.,"resets_at":reset}}),
    ] {
        assert!(write(&invalid).is_null());
    }
}

fn zone_archive(zone: &str, count: u32) -> Vec<u8> {
    let row = json!({"tokens":count,"openCodeTokens":0,"inputTokens":count-1,
        "outputTokens":1,"cachedTokens":0,"costUSD":0,"hasCost":false});
    serde_json::to_vec(&json!({"timeZone":zone,"codex":{(today()):{"old":row}},"opencode":{}}))
        .unwrap()
}

#[test]
fn switching_zone_keeps_one_private_original_without_merging_dates() {
    let (home, dir, path) = source();
    fs::create_dir_all(&dir).unwrap();
    let main = dir.join("local-usage.json");
    let prior = dir.join("local-usage.json.previous-zone");
    let old = zone_archive("Synthetic/Other", 45);
    fs::write(&main, &old).unwrap();
    let read = || refresh_local(&dir, home.path(), &json!({})).unwrap();
    assert_eq!(read(), json!({}));
    assert_eq!(fs::read(&main).unwrap(), old);
    assert!(!prior.exists());
    fs::write(&path, log_line(1, 25, 25)).unwrap();
    assert_eq!(read()[today()]["tokens"], 25);
    assert_eq!(fs::read(&prior).unwrap(), old);
    assert_eq!(
        fs::metadata(&prior).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let stamp = fs::metadata(&prior).unwrap().modified().unwrap();
    assert_eq!(read()[today()]["tokens"], 25);
    assert_eq!(fs::metadata(&prior).unwrap().modified().unwrap(), stamp);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
}

#[test]
fn previous_zone_archive_recovers_retained_days_when_returning() {
    let (home, dir, path) = source();
    fs::create_dir_all(&dir).unwrap();
    let zone = std::env::var("TZ").unwrap_or_else(|_| iana_time_zone::get_timezone().unwrap());
    let main = dir.join("local-usage.json");
    let prior = dir.join("local-usage.json.previous-zone");
    let old = zone_archive("Synthetic/Other", 45);
    fs::write(&main, &old).unwrap();
    store::atomic(&prior, &zone_archive(&zone, 18)).unwrap();
    fs::write(&path, log_line(1, 25, 25)).unwrap();
    let result = refresh_local(&dir, home.path(), &json!({})).unwrap();
    assert_eq!(result[today()]["tokens"], 43);
    assert_eq!(result[today()]["retainedSources"], json!(["codex"]));
    assert_eq!(fs::read(&prior).unwrap(), old);
    assert_eq!(load_local(&dir, &json!({})).unwrap()[today()]["tokens"], 43);
}

#[test]
fn failed_zone_backup_preserves_original_and_never_follows_a_link() {
    for kind in ["link", "oversized", "unknown"] {
        let (home, dir, path) = source();
        fs::create_dir_all(&dir).unwrap();
        let main = dir.join("local-usage.json");
        let prior = dir.join("local-usage.json.previous-zone");
        let old = zone_archive("Synthetic/Other", 45);
        fs::write(&main, &old).unwrap();
        fs::write(&path, log_line(1, 25, 25)).unwrap();
        match kind {
            "link" => symlink(&main, &prior).unwrap(),
            "oversized" => fs::File::create(&prior)
                .unwrap()
                .set_len(64 * 1024 * 1024 + 1)
                .unwrap(),
            _ => fs::write(&prior, "unrelated").unwrap(),
        }
        assert!(refresh_local(&dir, home.path(), &json!({})).is_err());
        assert_eq!(fs::read(&main).unwrap(), old);
    }
}

#[test]
fn audit_cross_midnight_estimate_agrees_with_usage_and_stays_with_wallet() {
    for id in ["deepseek", "workbuddy", "trae"] {
        let dir = tempdir().unwrap();
        let sample = |account: &str, amount: f64| {
            wallet(
                id,
                account,
                amount,
                (id != "deepseek").then_some(120. - amount),
            )
        };
        let key = if id == "deepseek" { "CNY" } else { "积分" };
        let mut snapshot = Value::Null;
        for (t, a, amount) in [
            (-60, "A", 100.),
            (1, "A", 80.),
            (2, "B", 10.),
            (3, "A", 75.),
        ] {
            let p = sample(a, amount);
            add(dir.path(), t, vec![p.clone()]);
            snapshot = batch(vec![p], t);
        }
        let first = latest(dir.path(), id);
        assert_eq!(first["dailyTotals"][key], 25.);
        let usage = spending(dir.path(), &snapshot).unwrap();
        assert_eq!(usage[id], 25.);
        assert_eq!(usage["overnight"][id], 20.);
        assert_eq!(first["overnightTotals"][key], 20.);
        let day = history_days(&json!([first]), &json!({}), &json!({}));
        let row = &day[today()]["entries"][0];
        assert!(row["displayConsumed"].as_str().unwrap().starts_with('≈'));
        assert!(row["consumptionLines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str().unwrap().contains("跨日")));
        let other = spending(dir.path(), &batch(vec![sample("B", 10.)], 4)).unwrap();
        assert_eq!(other[id], 0.);
        assert!(other["overnight"].is_null());
        record(dir.path(), &batch(vec![sample("A", 95.)], -1), &json!({})).unwrap();
        let later = latest(dir.path(), id);
        assert_eq!(later["dailyTotals"][key], 25.);
    }
}

#[test]
fn audit_open_code_mixed_tables_use_the_same_day_in_all_ranges() {
    let (home, dir, _) = source();
    let db = database_path(home.path());
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let sql = Connection::open(&db).unwrap();
    sql.execute_batch("CREATE TABLE session_message(type TEXT,time_created INTEGER,data TEXT,session_id TEXT);CREATE TABLE message(time_created INTEGER,data TEXT,session_id TEXT)").unwrap();
    let old = json!({"role":"assistant","cost":1.,"tokens":{"input":20,"output":5}});
    let new = json!({"role":"assistant","cost":2.,"tokens":{"input":100,"output":10}});
    let prior = ts(-864000).timestamp_millis();
    sql.execute(
        "INSERT INTO session_message VALUES('assistant',?1,?2,'archived')",
        params![prior, old.to_string()],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO message VALUES(?1,?2,'archived')",
        params![prior, old.to_string()],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO message VALUES(?1,?2,'current')",
        params![Local::now().timestamp_millis(), new.to_string()],
    )
    .unwrap();
    drop(sql);
    let short = database_daily(&db, 7).unwrap();
    let long = database_daily(&db, 35).unwrap();
    assert_eq!(short[6]["tokens"]["input"], 100);
    assert_eq!(long[34], short[6]);
    assert_eq!(long[24]["tokens"]["input"], 20);
    assert_eq!(long[24]["cost"], 1.);
    let local = refresh_local(&dir, home.path(), &json!({})).unwrap();
    assert_eq!(local[today()]["tokens"], 110);
}

#[test]
fn audit_timestamp_correction_does_not_duplicate_or_purge_unknown_history() {
    for same in [true, false] {
        let (home, dir, path) = source();
        let read = || refresh_local(&dir, home.path(), &json!({})).unwrap();
        fs::write(&path, log_line(-1, 12, 12)).unwrap();
        let old = ts(-1).date_naive().to_string();
        assert_eq!(read()[&old]["tokens"], 12);
        fs::write(&path, log_line(1, 12, if same { 12 } else { 24 })).unwrap();
        let result = read();
        assert_eq!(result[today()]["tokens"], 12);
        assert_eq!(
            result[&old]["tokens"].as_i64().unwrap_or_default(),
            if same { 0 } else { 12 }
        );
        fs::remove_file(&path).unwrap();
        let retained = read();
        assert_eq!(retained[today()]["tokens"], 12);
        assert_eq!(retained[&old]["tokens"], result[&old]["tokens"]);
    }
}

#[test]
fn audit_wallet_crossing_requires_timestamps_within_one_day() {
    let root = tempdir().unwrap();
    add(
        root.path(),
        -80_000,
        vec![wallet("deepseek", "A", 100., None)],
    );
    add(root.path(), -5, vec![wallet("deepseek", "B", 50., None)]);
    let daily = wallet("deepseek", "A", 60., None);
    add(root.path(), 20_000, vec![daily.clone()]);
    let snapshot = batch(vec![daily], 20_000);
    let usage = spending(root.path(), &snapshot).unwrap();
    let day = latest(root.path(), "deepseek");
    assert!(day["dailyTotals"].is_null());
    assert!(day["overnightTotals"].is_null());
    assert!(usage["overnight"].is_null());
    assert_eq!(usage["deepseek"], 0.);
}

#[test]
fn audit_unknown_log_changes_retain_the_original_day() {
    for case in ["legacy", "replacement", "partial", "outside"] {
        let (home, dir, path) = source();
        let read = || refresh_local(&dir, home.path(), &json!({})).unwrap();
        let old = ts(-1).date_naive().to_string();
        let content = |t| format!("{}{}", log_line(t, 12, 12), log_line(2, 4, 16));
        fs::write(&path, content(-1)).unwrap();
        assert_eq!(read()[&old]["tokens"], 12);
        let mut edited = content(1);
        match case {
            "legacy" => {
                let file = dir.join("local-usage.json");
                let mut raw: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                for m in raw["codex"].as_object_mut().unwrap().values_mut() {
                    for r in m.as_object_mut().unwrap().values_mut() {
                        r.as_object_mut().unwrap().remove("usageFingerprint");
                    }
                }
                fs::write(file, raw.to_string()).unwrap();
            }
            "replacement" => fs::rename(&path, path.with_extension("old")).unwrap(),
            "partial" => {
                edited.pop();
            }
            "outside" => edited = content(-86400 * 50),
            _ => unreachable!(),
        }
        fs::write(&path, edited).unwrap();
        assert_eq!(read()[&old]["tokens"], 12, "{case}");
    }
}

#[test]
fn ledger_consumes_owned_rows_without_changing_order_or_comparing_past_a_gap() {
    let d = chrono::Local::now().date_naive();
    let key = d.to_string();
    let earlier = (d - chrono::Days::new(2)).to_string();
    let rows = json!([
        {"provider":"trae","date":key,"balance":42,"balanceUnit":"积分","dailyTotals":{"积分":1}},
        {"provider":"trae","date":earlier,"balance":43,"balanceUnit":"积分","dailyTotals":{"积分":3}},
        {"provider":"trae","date":key,"balance":500},
        {"provider":"codex","date":key,"remainingPercent":93},
        {"provider":"outside","date":(d-chrono::Days::new(35)).to_string()},
        {"provider":[],"date":key}, null, false, "not a row"
    ]);
    let local = json!({(&key):{"tokens":4,"codexTokens":4}});
    let config = json!({"providerOrder":["codex","trae"]});
    let days = into_history_days(json!({"entries":rows}), &local, &config);
    assert_eq!(days, history_days(&rows, &local, &config));
    assert_eq!(days.as_object().unwrap().len(), RETENTION_DAYS);
    let day = &days[&key];
    assert_eq!(day["entries"].as_array().unwrap().len(), 2);
    assert_eq!(day["entries"][0]["provider"], "codex");
    assert_eq!(day["entries"][1]["balance"], 42);
    assert_eq!(day["local"]["tokens"], 4);
    let baseline = history_days(&json!([rows[0]]), &local, &config);
    assert_eq!(day["entries"][1], baseline[&key]["entries"][0]);
    assert_eq!(days[&earlier]["entries"][0]["balance"], 43);
    for malformed in [
        json!(null),
        json!(true),
        json!({"entries":"bad"}),
        json!({}),
    ] {
        assert_eq!(
            into_history_days(malformed, &local, &config),
            history_days(&json!([]), &local, &config)
        );
    }
}

#[test]
fn multiple_accounts_show_a_compact_cumulative_percent_without_a_shared_denominator() {
    let mut row = json!({"date":today(),"provider":"codex","identity":"walletB",
        "windows":{"本周":25.},"remainingPercent":75.,"dailyTotals":{"周期：本周":78.},
        "windowSamples":{"other":{"windows":{"本周":85.}}}});
    let d = history_days(&json!([row]), &json!({}), &json!({}));
    let e = &d[today()]["entries"][0];
    assert_eq!(e["displayConsumed"], "78%");
    assert_eq!(e["consumedNumber"], "78%");
    assert_eq!(e["consumedUnit"], "");
    assert_eq!(e["consumptionLines"], json!(["本周累计 78%"]));
    assert_eq!(e["accountScope"], "多账户 · 本周");
    assert_eq!(e["displayRemaining"], "75%");
    assert!(e["consumptionPercent"].is_null());
    assert_eq!(d[today()]["level"], 5);
    assert_eq!(d[today()]["intensity"], 1);
    assert!(d[today()]["average"].is_null());
    row["windowSamples"] = json!({});
    let d = history_days(&json!([row]), &json!({}), &json!({}));
    let e = &d[today()]["entries"][0];
    assert!(e["accountScope"].is_null());
    assert_eq!(e["consumptionPercent"], 78.);
    assert_eq!(e["displayConsumed"], "78% 周额度");
}

#[test]
fn multiple_accounts_keep_short_window_totals_above_100_percent_after_reset() {
    let dir = tempdir().unwrap();
    for (t, account, short, end, week) in [
        (1, "A", 10., 10, 20.),
        (2, "B", 5., 900, 30.),
        (3, "A", 70., 10, 25.),
        (4, "B", 23., 900, 32.),
        (11, "A", 30.25, 18010, 26.),
    ] {
        let mut p = provider(
            "codex",
            vec![
                meter("5 小时", short, Some(end)),
                meter("本周", week, Some(604800)),
            ],
        );
        p["account"] = json!(account);
        add(dir.path(), t, vec![p]);
    }
    let history = load_history(dir.path()).unwrap();
    let days = history_days(&history, &json!({}), &json!({}));
    let row = &days[today()]["entries"][0];
    assert_eq!(row["windowResets"]["5 小时"], 1);
    assert_eq!(row["dailyTotals"]["周期：本周"], 8.);
    assert_eq!(row["dailyTotals"]["周期：5 小时"], 108.25);
    assert_eq!(row["displayConsumed"], "108.25%");
    assert_eq!(row["accountScope"], "多账户 · 5 小时");
    assert_eq!(row["consumptionLines"], json!(["5 小时累计 108.25%"]));
    assert_eq!(row["displayRemaining"], "最低 69.7%");
    assert!(row["consumptionPercent"].is_null());
    assert_eq!(load_history(dir.path()).unwrap(), history);
}

#[test]
fn calendar_intensity_compares_like_units_and_keeps_real_values() {
    let day = |i| (Local::now().date_naive() - Days::new(i)).to_string();
    let mut entries = vec![];
    let mut local = json!({});
    for i in 1..=5 {
        entries.push(
            json!({"date":day(i),"provider":"workbuddy","balanceUnit":"积分",
            "dailyTotals":{"积分":i},"openingBalances":{"account":100}}),
        );
        local[day(i + 5)] = json!({"tokens":i * 1000});
    }
    entries.push(json!({"date":day(11),"provider":"codex","dailyTotals":{"周期：本周":2}}));
    local[day(11)] = json!({"tokens":4000});
    entries.push(json!({"date":day(12),"provider":"doubao","balance":8000,"balanceUnit":"额度"}));
    entries.push(json!({"date":day(13),"provider":"deepseek","dailyTotals":{"CNY":0.3}}));
    entries.push(json!({"date":day(14),"provider":"codex","dailyTotals":{"周期：本周":0}}));
    for (i, v) in [json!(-4), json!("1000"), json!(0), Value::Null, json!(1.25)]
        .into_iter()
        .enumerate()
    {
        local[day(i as u64 + 15)] = json!({"tokens":v});
    }
    let days = history_days(&json!(entries), &local, &json!({}));
    for i in 1..=5 {
        assert_eq!(days[day(i)]["intensity"], i);
        assert_eq!(days[day(i + 5)]["intensity"], i);
    }
    assert_eq!(days[day(11)]["intensity"], 4);
    assert_eq!(days[day(11)]["local"]["tokens"], 4000);
    assert_eq!(days[day(12)]["entries"][0]["balance"], 8000);
    assert_eq!(days[day(12)]["intensity"], 0);
    assert_eq!(days[day(13)]["intensity"], 1);
    for i in 14..=20 {
        assert_eq!(days[day(i)]["intensity"], 0);
    }
}
