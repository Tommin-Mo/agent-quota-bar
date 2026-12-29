//! Reuse the verified balance. Never query a second time just to promote
//! the preflight sample. The publication lock checks the selection again.
use super::*;

pub fn publish_switch(
    home: &Path,
    path: &Path,
    previous: &Value,
    selection: services::AccountSwitch,
    row: Value,
) -> RuntimeResult {
    let id = selection.provider().to_owned();
    let cfg = selection.commit(path, &row)?;
    if cfg["providers"][&id]["enabled"] == false {
        return Ok(update_widget(home, path)
            .unwrap_or_else(|_| json!({"config":cfg,"warnings":["小组件未能更新"]})));
    }
    let stamp = &row["sampledAt"];
    let incoming = json!({"schema":1,"updatedAt":stamp,"sampledAt":stamp,"providers":[row]});
    match refresh::commit(home, path, previous, &cfg, &[id], &incoming, false) {
        Ok(result) => Ok(result),
        // The durable account change already succeeded. Report a failed
        // history write separately and re-read on the normal worker queue.
        Err(_) => Ok(json!({"config":cfg,"warnings":["账户已切换，额度需重新读取"]})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use services::AccountSwitch;
    use tempfile::{tempdir, TempDir};

    fn setup() -> (TempDir, std::path::PathBuf, Value) {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let cfg = json!({"providers":{"claude":{"enabled":true,"activeAccount":"one","token":"placeholder-one","accounts":[
            {"id":"one","credentials":{"token":"placeholder-one"}},
            {"id":"two","credentials":{"token":"placeholder-two"}}
        ]}}});
        fs::write(&path, serde_json::to_vec(&cfg).unwrap()).unwrap();
        (tmp, path, cfg)
    }
    #[test]
    fn adding_a_spare_card_retains_the_first_wallet_and_all_of_its_usage() {
        use aqb_data::{load_history, local_account_id, record, spending};
        let sample = |cfg: &Value, tick: u32| {
            let p = &cfg["providers"]["deepseek"];
            let now = chrono::Local::now()
                .date_naive()
                .and_hms_opt(12, 0, tick)
                .unwrap()
                .and_local_timezone(chrono::Local)
                .earliest()
                .unwrap();
            let balance = 100 - tick * 5;
            json!({"schema":1,"updatedAt":now.to_rfc3339(),"providers":[{
                "id":"deepseek","name":"DeepSeek","status":"ok",
                "localAccountID":local_account_id(p),"selectionRevision":p["selectionRevision"],
                "account":"A","balance":balance,
                "metrics":[{"kind":"credit","currency":"CNY","label":"余额","value":balance}]
            }]})
        };
        for revision in ["", "old-revision"] {
            let dir = tempdir().unwrap();
            let base =
                json!({"providers":{"deepseek":{"apiKey":"fixture-a","quotaRevision":revision}}});
            let before = sample(&base, 1);
            record(dir.path(), &sample(&base, 0), &base).unwrap();
            record(dir.path(), &before, &base).unwrap();
            let both = services::account_candidate(
                &base,
                &json!({"op":"add","provider":"deepseek",
                "id":"B","label":"B","makeActive":false,"credentials":{"apiKey":"fixture-b"}}),
            )
            .unwrap();
            let next = sample(&both, 2);
            record(dir.path(), &next, &both).unwrap();
            assert_eq!(spending(dir.path(), &next).unwrap()["deepseek"], 10.);
            assert_eq!(
                load_history(dir.path()).unwrap()["entries"][0]["dailyTotals"]["CNY"],
                10.
            );
            assert_eq!(
                services::current_accounts(&both, &before)["providers"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            let change = services::account_candidate(
                &both,
                &json!({"op":"activate","provider":"deepseek","id":"B"}),
            )
            .unwrap();
            let back = AccountSwitch::prepare(&change, "deepseek", "default").unwrap();
            let probe = back.query(&change);
            assert_eq!(back.key(), "default");
            assert_eq!(local_account_id(&probe["providers"]["deepseek"]), revision);
            assert!(probe["providers"]["deepseek"]["accounts"].is_null());
            let replaced = services::account_candidate(
                &both,
                &json!({"op":"update","provider":"deepseek",
                "id":"default","credentials":{"apiKey":"fixture-different"}}),
            )
            .unwrap();
            assert_ne!(
                local_account_id(&replaced["providers"]["deepseek"]),
                revision
            );
        }
        // User-specified "default" keys are independent of implicit wallets.
        assert_eq!(
            local_account_id(&json!({"activeAccount":"default","accounts":[{"id":"default"}]})),
            "default"
        );
    }

    fn make_switch(cfg: &Value) -> (AccountSwitch, Value) {
        let s = AccountSwitch::prepare(cfg, "claude", "two").unwrap();
        let probe = s.query(cfg);
        assert!(probe["providers"]["claude"]["accounts"].is_null());
        assert!(!probe.to_string().contains("placeholder-one"));
        let row = json!({"id":"claude","name":"Claude","status":"ok","localAccountID":"two",
            "selectionRevision":probe["providers"]["claude"]["selectionRevision"],
            "sampledAt":stamp(),"metrics":[{"kind":"percent","label":"本周","remainingPercent":60.0,"usedPercent":40.0}]});
        (s, row)
    }
    #[test]
    fn switch_commits_one_verified_sample_and_preserves_unrelated_settings() {
        let (d, path, cfg) = setup();
        let (selection, row) = make_switch(&cfg);
        let (late, r) = make_switch(&cfg);
        services::save_config(&path, &cfg, &json!({"appearance":"dark"})).unwrap();
        let result = publish_switch(d.path(), &path, &Value::Null, selection, row).unwrap();
        assert_eq!(result["config"]["appearance"], "dark");
        assert_eq!(result["snapshot"]["providers"][0]["localAccountID"], "two");
        assert_eq!(
            result["config"]["providers"]["claude"]["activeAccount"],
            "two"
        );
        assert!(d.path().join("history.json").is_file());
        assert!(d.path().join("last-snapshot.json").is_file());
        assert!(late.commit(&path, &r).is_err());
        let disk = services::read_config(&path).unwrap();
        assert_eq!(disk["providers"]["claude"]["activeAccount"], "two");
    }
    #[test]
    fn switch_rejects_invalid_foreign_failed_or_stale_samples_before_touching_disk() {
        let (d, path, cfg) = setup();
        for (property, invalid) in [
            ("status", json!("error")),
            ("id", json!("wrong")),
            ("cached", json!(true)),
            ("metrics", json!([])),
            ("selectionRevision", json!("wrong")),
            ("localAccountID", json!("one")),
            ("sampledAt", json!("2020-01-01T00:00:00Z")),
            (
                "metrics",
                json!([{"kind":"percent","label":"本周","remainingPercent":109}]),
            ),
        ] {
            let (selection, mut sample) = make_switch(&cfg);
            sample[property] = invalid;
            assert!(
                publish_switch(d.path(), &path, &Value::Null, selection, sample).is_err(),
                "{property}"
            );
            assert_eq!(services::read_config(&path).unwrap(), cfg);
        }
        assert!(!d.path().join("history.json").exists());
        assert!(!d.path().join("last-snapshot.json").exists());
    }
}
