//! Synchronous provider boundary. Run on the agent's worker, never on the UI thread.
//! Only the active, flattened account is used. This crate never edits the configuration.
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::path::Path;

mod balances;
mod checkins;
mod client;
pub use client::enable as enable_client_adapter;
mod cost;
mod feeds;
mod health;
mod http;
mod metrics;
mod subscriptions;
pub use feeds::{feed_ids, feed_name, parse_import, valid_feed_id, validate_feed};
pub use metrics::presentation;

const BUILTINS: [(&str, &str); 7] = [
    ("claude", "Claude"),
    ("codex", "Codex"),
    ("deepseek", "DeepSeek"),
    ("opencode", "OpenCode"),
    ("trae", "Trae"),
    ("workbuddy", "WorkBuddy"),
    ("doubao", "豆包"),
];

#[derive(Clone, Copy, Debug)]
enum Error {
    Missing(&'static str),
    Invalid(&'static str),
    Http(u16),
    Network,
    Timeout,
}
impl Error {
    fn message(self) -> String {
        match self {
            Self::Missing(s) | Self::Invalid(s) => s.into(),
            Self::Http(401 | 403) => "登录已过期，请在服务与账户重新连接".into(),
            Self::Http(429) => "请求过于频繁，请稍后刷新".into(),
            Self::Http(300..=399) => "服务要求跳转，请检查登录状态".into(),
            Self::Http(n) => format!("服务暂时不可用（HTTP {n}）"),
            Self::Network => "无法连接服务，请检查网络或代理".into(),
            Self::Timeout => "连接超时，请稍后刷新".into(),
        }
    }
    fn row(self, id: &str) -> Value {
        let status = if matches!(self, Self::Missing(_)) {
            "unconfigured"
        } else {
            "error"
        };
        let msg = self.message();
        let mut row = metrics::base(id, status, vec![], &msg);
        row["error"] = json!(msg);
        row
    }
}
type Result<T, E = Error> = std::result::Result<T, E>;
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn hidden(config: &Value, id: &str) -> bool {
    list(&config["hiddenProviders"]).iter().any(|v| v == id)
}
/// Hiding a service only changes presentation. The exception is the
/// opt-in client reader: do not capture a screen for a hidden service.
pub fn hidden_doubao_without_web(config: &Value) -> bool {
    hidden(config, "doubao") && balances::doubao_cookie(&config["providers"]["doubao"]).is_err()
}
fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn field<'a>(cfg: &'a Value, key: &str) -> Result<&'a str> {
    if cfg[key].is_null() {
        return Ok("");
    }
    cfg[key]
        .as_str()
        .filter(|s| !s.chars().any(char::is_control) && s.len() <= 16 * 1024)
        .map(str::trim)
        .ok_or(Error::Invalid("账户配置格式有误，请重新填写"))
}
fn token(cfg: &Value) -> Result<&str> {
    let t = field(cfg, "token")?;
    Ok(
        if t.get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("Bearer "))
        {
            t[7..].trim()
        } else {
            t
        },
    )
}

const MISMATCH: &str = "当前账户与登录配置不一致，请在账户管理重新保存";
fn collect_one(
    api: &dyn http::Api,
    home: &Path,
    dir: &Path,
    id: &str,
    cfg: &Value,
) -> Result<Value> {
    match id {
        "codex" => subscriptions::codex(api, cfg, home),
        "claude" => subscriptions::claude(api, cfg),
        "opencode" => subscriptions::opencode(api, cfg),
        "deepseek" => balances::deepseek(api, cfg),
        "trae" => balances::trae(api, cfg),
        "workbuddy" => balances::workbuddy(api, cfg),
        "doubao" => balances::doubao(api, cfg),
        _ => feeds::read(dir, id, Utc::now().timestamp_millis()),
    }
}

/// Home is the user home. An empty filter means all seven services and local feeds.
pub fn collect(config: &Value, home: &Path, only: &[String]) -> Result<Value, String> {
    collect_in(config, home, &home.join(".config/agent-quota"), only)
}
/// config_dir is the directory containing config.json and the agents/ subdirectory.
pub fn collect_in(
    config: &Value,
    home: &Path,
    config_dir: &Path,
    only: &[String],
) -> Result<Value, String> {
    collect_with(&http::Http::new(config), config, home, config_dir, only)
}
fn collect_with(
    api: &dyn http::Api,
    config: &Value,
    home: &Path,
    dir: &Path,
    only: &[String],
) -> Result<Value, String> {
    if !config.is_object() {
        return Err("配置格式有误".into());
    }
    let start = now();
    let clients = client::snapshot(config, only);
    let ids = BUILTINS
        .iter()
        .map(|(id, _)| id.to_string())
        .chain(feed_ids(dir));
    let mut rows = vec![];
    for id in ids.filter(|id| only.is_empty() || only.contains(id)) {
        let id = id.as_str();
        let cfg = &config["providers"][id];
        let disabled = cfg.get("enabled").is_some_and(|v| v != true)
            || (id == "doubao" && hidden_doubao_without_web(config));
        let mut row = if disabled {
            metrics::base(id, "disabled", vec![], "已停用")
        } else if !aqb_services::account_mirror_matches(id, cfg) {
            let mut row = Error::Missing(MISMATCH).row(id);
            row["sampledAt"] = json!(now());
            row["presentation"] = presentation(&row, config);
            row
        } else {
            let sampled = now();
            let result = if let Some(batch) = clients
                .as_ref()
                .filter(|_| aqb_services::installed_client(id, cfg))
            {
                client::row(batch, id)
            } else {
                collect_one(api, home, dir, id, cfg)
            };
            let mut row = result.unwrap_or_else(|e| e.row(id));
            if row["sampledAt"].is_null() {
                row["sampledAt"] = json!(sampled)
            }
            if id == "opencode" && cfg["costEnabled"] != false {
                if let Some(cost) = cost::summary(home) {
                    row["cost"] = cost
                }
            }
            if row["status"] != "unconfigured" && config["serviceStatusEnabled"] != false {
                health::attach(
                    api,
                    dir,
                    id,
                    &mut row,
                    config["cacheServiceStatus"] != false,
                );
            }
            row["presentation"] = presentation(&row, config);
            row
        };
        let identity = aqb_data::local_account_id(cfg);
        row["localAccountID"] = json!((!identity.is_empty()).then_some(identity));
        row["selectionRevision"] =
            json!(cfg["selectionRevision"].as_str().filter(|s| !s.is_empty()));
        rows.push(row);
    }
    Ok(json!({"schema":1,"sampledAt":start,"updatedAt":now(),"providers":rows}))
}

/// Manual check-in. No implicit Doubao claim; its scheduled path requires a live guard.
pub fn checkin(config: &Value, home: &Path, only: &[String]) -> Result<Value, String> {
    checkin_guarded(config, home, only, |id| id != "doubao")
}
/// The caller owns the cross-process reservation. may_claim runs immediately before each write.
pub fn checkin_guarded(
    config: &Value,
    _home: &Path,
    only: &[String],
    may_claim: impl Fn(&str) -> bool,
) -> Result<Value, String> {
    checkins::run(&http::Http::new(config), config, only, &may_claim)
}

#[cfg(test)]
mod tests;
