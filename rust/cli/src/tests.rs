use super::*;
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
};
use tempfile::{tempdir, TempDir};

struct Env {
    dir: TempDir,
}
impl Env {
    fn new(cfg: Value) -> Self {
        let dir = tempdir().unwrap();
        let env = Self { dir };
        env.write("config.json", cfg);
        env
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn write(&self, key: &str, v: Value) {
        fs::write(self.root().join(key), v.to_string()).unwrap()
    }
    fn ctx(&self) -> Context<'_> {
        Context {
            path: self.root(),
            home: self.root(),
            dir: self.root(),
        }
    }
    fn command(&self, args: &str) -> Result<String> {
        let args = args
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        execute(&args, &self.root().join("config.json"), self.root())
    }
    fn json(&self, args: &str) -> Value {
        serde_json::from_str(&self.command(args).unwrap()).unwrap()
    }
}

#[test]
fn arguments_are_strict_with_machine_readable_failures() {
    let e = Env::new(json!({}));
    for s in [
        "cost --only=",
        "help --limit=0",
        "cost --only=unknown",
        "cost --only=deepseek,",
        "history --limit=1.2",
        "server --port=0",
        "cost --record",
        "history --live",
        "--allow-stale",
        "help extra",
        "--unsupported",
    ] {
        let err = e.command(s).unwrap_err();
        assert_eq!(err.status, 2);
        assert_eq!(err.code, "bad_option");
    }
    assert_eq!(e.command("usage").unwrap_err().code, "usage_missing");
    assert!(e.command("--help").unwrap().contains("swiftbar"));
    assert_eq!(e.json("cost --only=codex")["providers"], json!([]));
}
#[test]
fn feed_snapshot_never_invokes_other_services() {
    let e = Env::new(json!({"providers":{"deepseek":{"apiKey":"fixture-secret"}}}));
    fs::create_dir(e.root().join("agents")).unwrap();
    e.write("agents/custom.json",json!({"name":"Demo","updatedAt":now(),"schema":1,"metrics":[{"type":"points","label":"积分","remaining":2}]}));
    let r = e.json("snapshot --only=custom --pretty");
    assert_eq!(r["providers"][0]["id"], "custom");
    assert_eq!(r["providers"][0]["presentation"]["primary"], "积分 2");
    assert_eq!(list(&r["providers"]).len(), 1);
    assert_eq!(fs::read_dir(e.root()).unwrap().count(), 2);
}
#[test]
fn accounts_and_reports_limit_fields() {
    let e = Env::new(json!({"providers":{
        "deepseek":{"apiKey":"fixture-secret"},
        "codex":{"activeAccount":"second","authPath":"fixture-secret","accounts":[
            {"id":"first","credentials":{"token":"fixture-secret"}},
            {"id":"second","account":"fixture-private-row","credentials":{"authPath":"fixture-secret","injected":"fixture-secret"}}]},
        "doubao":{"cookie":"fixture-secret"}}}));
    let r = e.json("accounts");
    assert!(!r.to_string().contains("fixture-secret"));
    assert!(!r.to_string().contains("fixture-private-row"));
    assert!(!r.to_string().contains("injected"));
    assert_eq!(r["providers"][0]["activeAccount"], "second");
    assert_eq!(
        r["providers"][0]["accounts"][1]["credentialFields"],
        json!(["authPath"])
    );
    assert_eq!(r["providers"][1]["mode"], "legacy");
    assert_eq!(
        r["providers"][2]["accounts"][0]["credentialFields"],
        json!(["cookie"])
    );
    e.write("usage.json",json!({"day":aqb_data::today(),"workbuddy":{"identity":"fixture-private-row","baseline":200,"spent":3.5},
        "spentByIdentity":{"fixture-private-row":5},"deepseek":{"spent":1.7}}));
    let u = e.json("usage --only=workbuddy");
    assert_eq!(u["usage"]["workbuddy"]["spent"], 3.5);
    assert!(u["usage"].get("deepseek").is_none());
    assert!(!u.to_string().contains("fixture-private-row"));
}
#[test]
fn cost_uses_correct_account_currency_and_source() {
    let e = Env::new(json!({}));
    e.write("last-snapshot.json",json!({"schema":1,"updatedAt":now(),"providers":[
        {"id":"deepseek","name":"DeepSeek","status":"ok","account":"other","balance":2.15,"metrics":[{"kind":"credit","label":"余额","currency":"USD"}]},
        {"id":"opencode","name":"OpenCode","status":"ok","metrics":[],"cost":{"today":1.23945,"last7Days":4.51,
            "tokens":{"today":{"input":3,"injected":"fixture-secret"}}}}
    ]}));
    let op = e.json("cost --only=opencode");
    assert_eq!(op["providers"][0]["todaySpent"], 1.2395);
    assert!(op["day"].is_null());
    assert_eq!(op["providers"][0]["tokens"]["today"]["input"], 3);
    assert!(!op.to_string().contains("fixture-secret"));
    e.write(
        "usage.json",
        json!({"day":aqb_data::today(),"deepseek":{"spent":10,"identity":"old"}}),
    );
    let r = e.json("cost --only=deepseek");
    assert_eq!(r["providers"][0]["unit"], "USD");
    assert!(r["providers"][0]["todaySpent"].is_null());
    assert_eq!(r["snapshotSource"], "cache");
    e.write(
        "usage.json",
        json!({"day":aqb_data::today(),"deepseek":{"spent":10,"identity":"old"},
        "spentByIdentity":{"deepseek:|other|USD":1.25}}),
    );
    assert_eq!(
        e.json("cost --only=deepseek")["providers"][0]["todaySpent"],
        1.25
    );
}
#[test]
fn record_is_atomic_private_and_separate_from_app_history() {
    let e = Env::new(json!({}));
    let hist = json!({"schema":1,"entries":[{"date":"2026-12-01","provider":"trae","identity":"fixture-private-row",
        "account":"fixture-private-row","dailyTotals":{"credits":1},"walletSamples":{"fixture-private-row":true}},
        {"date":"2026-12-02","provider":"workbuddy"}]});
    e.write("history.json", hist.clone());
    e.write("usage.json", json!({"day":"2000-01-01","trae":{"spent":2}}));
    assert_eq!(
        e.command("history --record").unwrap_err().code,
        "stale_usage"
    );
    assert!(!e.root().join("history").exists());
    let r = e.json("history --record --only=trae --allow-stale");
    let path = Path::new(string(&r["recorded"]));
    assert!(path.starts_with(e.root().join("history")));
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(r["record"]["stale"], true);
    assert_eq!(r["record"]["providers"][0]["todaySpent"], 2.);
    let read = e.json("history --only=trae --limit=1");
    assert_eq!(list(&read["cli"]["days"]).len(), 1);
    assert_eq!(list(&read["app"]["entries"]).len(), 1);
    assert_eq!(read["app"]["retentionDays"], aqb_data::RETENTION_DAYS);
    assert!(!read.to_string().contains("fixture-private-row"));
    assert_eq!(
        fs::read_to_string(e.root().join("history.json")).unwrap(),
        hist.to_string()
    );
}
#[test]
fn never_redirect_history_write_through_symlink() {
    let e = Env::new(json!({}));
    let dest = tempdir().unwrap();
    symlink(dest.path(), e.root().join("history")).unwrap();
    e.write(
        "usage.json",
        json!({"day":aqb_data::today(),"trae":{"spent":2}}),
    );
    assert_eq!(
        e.command("history --record --only=trae").unwrap_err().code,
        "history_write_failed"
    );
    assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
}
#[test]
fn extension_projection_hides_accounts_disabled_and_unselected_rows() {
    let e = Env::new(
        json!({"hiddenProviders":["deepseek"],"providers":{"opencode":{"activeAccount":"new"}}}),
    );
    e.write("last-snapshot.json",json!({"schema":1,"updatedAt":now(),"providers":[
        {"id":"codex","name":"Codex","status":"ok","account":"fixture-private-row","error":"fixture-private-row","metrics":[
            {"label":"本周","kind":"percent","remainingPercent":10,"detail":"fixture-private-row"}]},
        {"id":"opencode","name":"OpenCode","status":"ok","localAccountID":"fixture-private-row","metrics":[]},
        {"id":"deepseek","name":"DeepSeek","status":"ok","metrics":[]},
        {"id":"trae","name":"Trae","status":"disabled","metrics":[]}
    ]}));
    let path = e.root().join("config.json");
    let ctx = Context {
        path: &path,
        ..e.ctx()
    };
    let args = ["server".to_owned()];
    let public = ctx
        .public_snapshot(&Args::parse(&args, e.root()).unwrap())
        .unwrap();
    assert_eq!(list(&public["providers"]).len(), 1);
    assert!(!public.to_string().contains("fixture-private-row"));
    assert_eq!(
        public["providers"][0]["presentation"]["primary"],
        "本周剩 10%"
    );
    let menu = e.command("swiftbar").unwrap();
    assert!(menu.starts_with("Codex 本周剩 10%"));
    assert!(!menu.contains("fixture-private-row"));
}
#[test]
fn swiftbar_untrusted_labels_cannot_add_menu_attributes() {
    let r = json!({"name":"---evil | bash=untrusted\n--menu","presentation":{"tier":1,"score":0.2,"risk":"test\r\n|test","primary":"50% |bash=bad"}});
    let s = swiftbar::render(Some(json!({"providers":[r]})));
    assert_eq!(s.matches('|').count(), 2);
    assert_eq!(s.lines().count(), 6);
    assert!(!s.starts_with("---"));
    let tied = swiftbar::render(Some(json!({"providers":[r,r]})));
    assert!(tied.starts_with("2 家并列紧张"));
}

#[test]
fn old_snapshot_cannot_supply_todays_database_cost_or_wrong_legacy_spend() {
    let e = Env::new(json!({"providers":{"deepseek":{"activeAccount":"selected"}}}));
    e.write("last-snapshot.json",json!({"schema":1,"updatedAt":now(),"providers":[
        {"id":"deepseek","name":"DeepSeek","status":"ok","localAccountID":"selected","balance":5,"metrics":[]},
        {"id":"opencode","name":"OpenCode","status":"ok","sampledAt":"2000-01-01T00:00:00Z","metrics":[],"cost":{"today":8,"last7Days":9}}
    ]}));
    e.write(
        "usage.json",
        json!({"day":aqb_data::today(),"deepseek":{"spent":2}}),
    );
    let op = e.json("cost --only=opencode");
    assert!(op["providers"][0]["todaySpent"].is_null());
    assert!(op["providers"][0]["last7Days"].is_null());
    let deepseek = e.json("cost --only=deepseek");
    assert!(deepseek["providers"][0]["todaySpent"].is_null());
    assert!(deepseek["providers"][0]["unit"].is_null());
    assert!(deepseek["providers"][0]["balance"].is_null());
}

#[test]
fn command_line_config_cannot_supply_an_ocr_reading() {
    let env = Env::new(json!({"providers":{"doubao":{"clientBalance":123456}}}));
    let v = env.json("snapshot --only=doubao");
    assert!(v["providers"][0]["balance"].is_null());
    assert_eq!(v["providers"][0]["status"], "unconfigured");
}

#[test]
fn invalid_active_account_does_not_silently_select_another_user() {
    let e = Env::new(json!({"providers":{
        "codex":{"activeAccount":"deleted","accounts":[{"id":"one"},{"id":"two"}]},
        "workbuddy":{"activeAccount":"same","accounts":[{"id":"same"},{"id":"same"}]},
        "trae":{"activeAccount":false,"accounts":[{"id":"one"}]},
        "claude":{"accounts":[{"id":"first"},{"id":"second"}]},
        "opencode":{"apiKey":"fixture-secret","activeAccount":"one","accounts":[{"id":"one","credentials":{"apiKey":"other"}}]},
        "deepseek":{"apiKey":"fixture-secret"}
    }}));
    let r = e.json("accounts");
    let active = |id: &str| {
        list(&r["providers"])
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["activeAccount"]
            .clone()
    };
    for id in ["codex", "workbuddy", "trae", "opencode"] {
        assert!(active(id).is_null(), "{id}");
    }
    assert_eq!(active("claude"), "first");
    assert_eq!(active("deepseek"), "default");
}

#[test]
fn public_snapshot_does_not_forward_freeform_service_payloads() {
    let e = Env::new(json!({}));
    e.write("last-snapshot.json",json!({"schema":1,"updatedAt":now(),"providers":[
        {"id":"deepseek","name":"DeepSeek","status":"ok","metrics":[
            {"label":"余额","kind":"credit","value":1.23,"currency":"CNY","headlineValue":"fixture-private-row"}]},
        {"id":"trae","name":"Trae","status":"fixture-private-row","metrics":[]},
        {"id":"codex","name":"Codex","status":"error","metrics":[
            {"label":"fixture-private-row","kind":"percent","remainingPercent":1}]}
    ]}));
    let path = e.root().join("config.json");
    let ctx = Context {
        path: &path,
        ..e.ctx()
    };
    let args = ["server".to_owned()];
    let public = ctx
        .public_snapshot(&Args::parse(&args, e.root()).unwrap())
        .unwrap();
    assert!(!public.to_string().contains("fixture-private-row"));
    assert_eq!(
        public["providers"][0]["presentation"]["primary"],
        "余额 ¥1.23"
    );
    assert!(!e
        .command("swiftbar")
        .unwrap()
        .contains("fixture-private-row"));
}
#[test]
fn database_only_record_has_a_real_observation_day_and_never_overwrites_with_missing_data() {
    let e = Env::new(json!({}));
    let stamp = now();
    let write = |s: &str| {
        e.write(
            "last-snapshot.json",
            json!({"schema":1,"updatedAt":stamp,
        "providers":[{"id":"opencode","name":"OpenCode","status":"ok","metrics":[],
          "sampledAt":s,"cost":{"today":0,"last7Days":7}}]}),
        )
    };
    write(&stamp);
    let r = e.json("history --record --only=opencode");
    assert_eq!(r["record"]["day"], aqb_data::today());
    assert_eq!(r["record"]["stale"], false);
    assert_eq!(r["record"]["providers"][0]["todaySpent"], 0.);
    write("2000-01-01T00:00:00Z");
    assert_eq!(
        e.command("history --record --only=opencode")
            .unwrap_err()
            .code,
        "no_cost"
    );
    let days = e.json("history --only=opencode");
    assert_eq!(days["cli"]["days"][0]["providers"][0]["todaySpent"], 0.);
}
#[test]
fn public_snapshot_exposes_only_installed_sources_and_recognized_builtin_labels() {
    let e =
        Env::new(json!({"hiddenProviders":["workbuddy"],"providers":{"trae":{"enabled":false}}}));
    e.write("last-snapshot.json",json!({"schema":1,"updatedAt":now(),"sampledAt":"fixture-private-row","providers":[
        {"id":"codex","name":"Codex","status":"ok","metrics":[{"label":"fixture-private-row · 本周","kind":"percent","remainingPercent":43}]},
        {"id":"removed","name":"fixture-private-row","status":"ok","metrics":[]},
        {"id":"workbuddy","name":"WorkBuddy","status":"ok","metrics":[]},
        {"id":"trae","name":"Trae","status":"ok","metrics":[]}
    ]}));
    let path = e.root().join("config.json");
    let ctx = Context {
        path: &path,
        ..e.ctx()
    };
    let args = ["server".to_owned()];
    let public = ctx
        .public_snapshot(&Args::parse(&args, e.root()).unwrap())
        .unwrap();
    assert_eq!(list(&public["providers"]).len(), 1);
    assert!(!public.to_string().contains("fixture-private-row"));
    assert!(public["sampledAt"].is_null());
    assert!(string(&public["providers"][0]["presentation"]["primary"]).contains("43%"));
}

#[test]
fn hidden_only_live_snapshot_cannot_trigger_the_wildcard_collector() {
    let e = Env::new(json!({"hiddenProviders":["custom"]}));
    fs::create_dir(e.root().join("agents")).unwrap();
    e.write("agents/custom.json",json!({"name":"Demo","updatedAt":now(),"schema":1,"metrics":[{"type":"points","label":"积分","remaining":2}]}));
    let path = e.root().join("config.json");
    let ctx = Context {
        path: &path,
        ..e.ctx()
    };
    let args = ["server", "--live", "--only=custom"].map(String::from);
    let r = ctx
        .public_snapshot(&Args::parse(&args, e.root()).unwrap())
        .unwrap();
    assert_eq!(r["providers"], json!([]));
    assert!(r["sampledAt"].is_null());
    // Direct local snapshot still supports an explicit request for a hidden feed.
    let v = e.json("snapshot --only=custom");
    assert_eq!(v["providers"][0]["presentation"]["visible"], false);
}
