//! Local services shared by the macOS app and its scheduled helper.
mod accounts;
mod checkin;
mod config;
mod files;
mod menu;
mod notifications;
mod presentation;
mod refresh;
mod snapshot;

pub use accounts::*;
pub use checkin::*;
pub use config::*;
pub use menu::*;
pub use notifications::*;
pub use presentation::*;
pub use refresh::*;
pub use snapshot::*;

use chrono::{DateTime, Local, NaiveDate, SecondsFormat, TimeZone, Utc};
use serde_json::{json, Value};

pub type ServiceResult = Result<Value, String>;
pub const PROVIDERS: [&str; 7] = [
    "codex",
    "claude",
    "opencode",
    "deepseek",
    "workbuddy",
    "trae",
    "doubao",
];

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    string(&v[key])
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|f| f.is_finite())
}
fn integer(v: &Value, default: i64) -> i64 {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or(default)
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
fn used(row: &Value) -> bool {
    matches!(text(row, "status"), "ok" | "warn")
}
fn cached(row: &Value) -> bool {
    row["cached"] == true
}
fn utc(t: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(t, 0).unwrap_or(DateTime::UNIX_EPOCH)
}
fn iso(t: i64) -> String {
    utc(t).to_rfc3339_opts(SecondsFormat::Secs, true)
}
fn local(t: i64) -> DateTime<Local> {
    utc(t).with_timezone(&Local)
}
fn day(t: i64) -> String {
    local(t).format("%Y-%m-%d").to_string()
}
fn valid_day(v: &str) -> bool {
    v.len() == 10 && NaiveDate::parse_from_str(v, "%Y-%m-%d").is_ok_and(|d| d.to_string() == v)
}
fn parse_time(v: &Value) -> Option<DateTime<Utc>> {
    let s = string(v).trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.to_utc());
    }
    if let Ok(date) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Local
            .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
            .earliest()
            .map(|d| d.to_utc());
    }
    let n = v.as_i64().or_else(|| s.parse::<i64>().ok())?;
    if n > 1_000_000_000_000 {
        DateTime::from_timestamp_millis(n)
    } else if n > 0 {
        DateTime::from_timestamp(n, 0)
    } else {
        None
    }
}
fn unix(v: &Value) -> Option<i64> {
    parse_time(v).map(|d| d.timestamp())
}
fn read<'a>(v: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(v, |obj, k| &obj[k])
}
fn set(v: &mut Value, path: &str, val: Value) -> Result<(), String> {
    let mut p = v;
    for key in path.split('.') {
        if key.is_empty() || key.chars().any(char::is_control) || (!p.is_null() && !p.is_object()) {
            return Err("配置项路径无效".into());
        }
        p = &mut p[key];
    }
    *p = val;
    Ok(())
}
