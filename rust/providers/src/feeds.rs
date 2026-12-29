//! User-provided feeds are bounded data files. They never select code or network destinations.
use crate::{
    metrics::{iso, money},
    Error, Result, BUILTINS,
};
use chrono::{DateTime, SecondsFormat};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

const BAD: Error = Error::Invalid("额度文件格式有误，请检查 agents 目录");
pub use aqb_services::valid_feed_id;
pub fn feed_ids(config_dir: &Path) -> Vec<String> {
    let dir = config_dir.join("agents");
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return vec![];
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut list = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name();
            let id = name.to_str()?.strip_suffix(".json")?;
            valid_feed_id(id).then(|| id.to_owned())
        })
        .collect::<Vec<_>>();
    list.sort_unstable();
    list
}
pub(crate) fn read_json(path: &Path, limit: u64) -> Option<Value> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut buf = Vec::new();
    file.take(limit + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > limit {
        return None;
    }
    serde_json::from_slice(buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf)).ok()
}
fn label(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| {
            !s.trim().is_empty()
                && s.encode_utf16().count() <= 32
                && !s.chars().any(char::is_control)
        })
        .map(str::trim)
        .ok_or(BAD)
}
fn safe_text(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_alphanumeric() || " -_·（）()％%".contains(c))
}
fn reserved_name(name: &str) -> bool {
    BUILTINS
        .iter()
        .any(|(id, title)| id.eq_ignore_ascii_case(name) || title.eq_ignore_ascii_case(name))
}
/// Never allow a cached or legacy file to impersonate an integrated service
/// or to inject invisible controls into an action label.
pub fn feed_name<'a>(snapshot: &'a Value, id: &str) -> Option<&'a str> {
    if !valid_feed_id(id) {
        return None;
    }
    let row = snapshot["providers"]
        .as_array()?
        .iter()
        .find(|r| r["id"] == id)?;
    let s = label(&row["name"]).ok()?;
    (safe_text(s) && !reserved_name(s)).then_some(s)
}
fn date(v: &Value) -> Result<i64> {
    v.as_str()
        .filter(|s| s.as_bytes().get(10) == Some(&b'T'))
        .and_then(|_| iso(v))
        .ok_or(BAD)
}
pub(crate) fn read(dir: &Path, id: &str, now: i64) -> Result<Value> {
    if !valid_feed_id(id) {
        return Err(BAD);
    }
    let path = dir.join("agents").join(format!("{id}.json"));
    let data = read_json(&path, 65536).ok_or(BAD)?;
    parse(id, &data, now)
}
/// UI import accepts a strict subset of the legacy, inert JSON data format.
/// Persist only the parsed result, never a copy of the source path or raw input.
pub fn validate_feed(id: &str, bytes: &[u8]) -> Result<Value, String> {
    parse_import(id, bytes).map(|(document, _)| document)
}
/// Return the inert source document and the exact reading validated from it.
/// No network client, account adapter, feed-directory scan or second file read.
pub fn parse_import(id: &str, bytes: &[u8]) -> Result<(Value, Value), String> {
    if !valid_feed_id(id) {
        return Err(
            "文件名请用小写字母开头，只含小写字母、数字和短横线，避开内建服务，最多 40 位".into(),
        );
    }
    if bytes.len() > 65536 {
        return Err("额度文件不能超过 64 KiB".into());
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let data: Value = serde_json::from_slice(bytes).map_err(|_| "请选择 UTF-8 编码的 JSON 文件")?;
    let row = parse(id, &data, chrono::Utc::now().timestamp_millis())
        .map_err(|_| "请检查版本、采样时间和额度指标")?;
    let name = data["name"].as_str().unwrap_or_default().trim();
    if reserved_name(name) {
        return Err("服务名称与内建服务重复".into());
    }
    let only = |v: &Value, keys: &[&str]| {
        v.as_object()
            .is_some_and(|o| o.keys().all(|k| keys.contains(&k.as_str())))
    };
    let metric_ok = |m: &Value| {
        let extra = match m["type"].as_str() {
            Some("percent") => "resetAt",
            Some("balance") => "currency",
            _ => "remaining",
        };
        only(m, &["type", "label", "remaining", extra])
            && m["label"].as_str().is_some_and(safe_text)
    };
    if !only(&data, &["schema", "name", "updatedAt", "metrics"])
        || !safe_text(name)
        || !data["metrics"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(metric_ok))
    {
        return Err("只可导入额度数据，请去掉额外字段、链接和特殊符号".into());
    }
    Ok((data, row))
}
fn parse(id: &str, data: &Value, now: i64) -> Result<Value> {
    let name = label(&data["name"])?;
    let stamp = date(&data["updatedAt"])?;
    let raw = data["metrics"]
        .as_array()
        .filter(|m| (1..=4).contains(&m.len()))
        .ok_or(BAD)?;
    if data["schema"] != 1 || stamp > now + 60000 {
        return Err(BAD);
    }
    let mut seen = HashSet::new();
    let mut metrics = Vec::with_capacity(raw.len());
    let mut balance = None;
    for m in raw {
        let label = label(&m["label"])?;
        if !seen.insert(label) {
            return Err(BAD);
        }
        let n = m["remaining"]
            .as_f64()
            .filter(|&n| (0.0..=9_007_199_254_740_991.).contains(&n))
            .ok_or(BAD)?;
        let metric = match m["type"].as_str() {
            Some("percent") if n <= 100. => {
                let reset = if m["resetAt"].is_null() {
                    None
                } else {
                    Some(date(&m["resetAt"])?)
                };
                json!({"kind":"percent","label":label,"remainingPercent":n,"usedPercent":100.-n,"resetAt":reset})
            }
            Some("balance") if raw.len() == 1 => {
                let currency = m["currency"]
                    .as_str()
                    .filter(|s| matches!(*s, "CNY" | "USD" | "EUR" | "GBP"))
                    .ok_or(BAD)?;
                balance = Some(n);
                json!({"kind":"credit","label":label,"currency":currency,"value":n,"headlineValue":money(n,currency)})
            }
            Some("points") if raw.len() == 1 && n.fract() == 0. => {
                balance = Some(n);
                json!({"kind":"credit","label":label,"currency":"","value":n,"headlineValue":n.to_string()})
            }
            _ => return Err(BAD),
        };
        metrics.push(metric);
    }
    let sampled = DateTime::from_timestamp_millis(stamp)
        .ok_or(BAD)?
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut row = json!({"id":id,"name":name,"status":"ok","metrics":metrics,"sampledAt":sampled,"cached":now-stamp>900000});
    if let Some(n) = balance {
        row["balance"] = json!(n)
    }
    Ok(row)
}
