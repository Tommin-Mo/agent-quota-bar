//! Synchronous worker boundary. All I/O belongs off the AppKit thread.
//! Return values containing config stay in-process and must never be logged.
use aqb_services::{self as services, observation_millis as sampled};
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    time::{Duration, Instant},
};

mod account;
pub use account::publish_switch;
mod import;
pub use import::publish_import;
mod jobs;
mod ocr;
mod refresh;
pub use jobs::{checkin, checkin_background, usage_sample};
pub use refresh::{latest_snapshot, refresh, refresh_doubao, refresh_fast, verify_provider};
pub type RuntimeResult = Result<Value, String>;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn stamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn dir(path: &Path) -> Result<&Path, String> {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "配置目录无效".into())
}

/// Reuse the same config inode as aqb-services only for final validation and
/// publication. Never hold it during network, OCR, notification or check-in I/O.
fn lock(path: &Path, ext: &str) -> Result<File, String> {
    lock_for(path, ext, Duration::from_secs(2))
}
fn lock_for(path: &Path, ext: &str, timeout: Duration) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path.with_added_extension(ext))
        .map_err(|_| "无法打开运行锁")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("运行锁不可用".into());
    }
    let until = Instant::now() + timeout;
    let mut delay = Duration::from_millis(5);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_millis(100));
            }
            _ => return Err("另一项任务正在保存，稍后再试".into()),
        }
    }
}
fn warn(out: &mut Value, message: &str) {
    if let Some(warnings) = out["warnings"].as_array_mut() {
        warnings.push(json!(message))
    }
}
// A clock correction must not lock a service to a future cache entry.
// Match the feed reader's one-minute tolerance and retain other services.
fn load_cache(directory: &Path, cfg: &Value) -> RuntimeResult {
    let mut snap = services::load_cache(directory, cfg)?;
    let limit = Utc::now().timestamp_millis() + 60_000;
    if let Some(rows) = snap.get_mut("providers").and_then(Value::as_array_mut) {
        rows.retain(|row| sampled(&Value::Null, row).is_none_or(|t| t <= limit));
        if rows.is_empty() {
            return Ok(Value::Null);
        }
    }
    Ok(snap)
}

fn read_start(config_path: &Path, config: Value) -> RuntimeResult {
    let dir = dir(config_path)?;
    let mut result = json!({"warnings":[]});
    let snap = load_cache(dir, &config).unwrap_or_else(|_| {
        warn(&mut result, "上次快照不可读，请刷新");
        Value::Null
    });
    result["snapshot"] = snap;
    result["config"] = config;
    Ok(result)
}
/// Read config and the latest compatible cache only. No migration or writes.
pub fn fast_startup(_home: &Path, config_path: &Path) -> RuntimeResult {
    let cfg = match config_path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut cfg = services::default_config();
            cfg["menuBarIconScaleBaseline"] = cfg["menuBarIconScale"].clone();
            cfg["menuBarIconScaleFactor"] = json!(1.0);
            cfg
        }
        _ => services::read_config(config_path)?,
    };
    read_start(config_path, cfg)
}

fn publish(home: &Path, path: &Path, out: &mut Value) {
    if aqb_system::owns_background_tasks(home, path) {
        publish_widget(home, out)
    }
}
fn publish_widget(home: &Path, out: &mut Value) {
    // An empty compatible set must replace the previous wallet's widget.
    if services::save_widget(
        &home.join("Library/Application Support/AgentQuotaBar"),
        &out["config"],
        &out["snapshot"],
    )
    .is_err()
    {
        warn(out, "未能更新小组件快照");
    }
}
fn add_spending(dir: &Path, out: &mut Value) {
    out["spending"] = aqb_data::spending(dir, &out["snapshot"]).unwrap_or_else(|_| {
        warn(out, "今日消费记录不可读");
        json!({})
    });
}
/// Rebuild the widget from compatible samples under the same lock as
/// account changes, even offline and even when the list becomes empty.
pub fn update_widget(home: &Path, config_path: &Path) -> RuntimeResult {
    let _guard = lock(config_path, "flock")?;
    let mut initial = read_start(config_path, services::read_config(config_path)?)?;
    publish(home, config_path, &mut initial);
    Ok(initial)
}
/// Initialize missing preferences, then read only existing aggregate history.
pub fn startup(home: &Path, config_path: &Path) -> RuntimeResult {
    services::load_config(config_path)?;
    let mut out = update_widget(home, config_path)?;
    let directory = dir(config_path)?;
    add_spending(directory, &mut out);
    out["history"] = aqb_data::load_history(directory).unwrap_or_else(|_| {
        warn(&mut out, "额度历史不可读，原文件已保留");
        Value::Null
    });
    let (local, key) = cached_local(directory, &out["config"], &Value::Null).unwrap_or_else(|_| {
        warn(&mut out, "本机用量存档不可读");
        (json!({}), None)
    });
    out["local"] = local;
    out["localKey"] = json!(key);
    Ok(out)
}

fn cached_local(
    directory: &Path,
    cfg: &Value,
    previous: &Value,
) -> std::io::Result<(Value, Option<String>)> {
    let key = aqb_data::local_key(directory, cfg);
    if key.is_some()
        && key.as_deref() == previous["localKey"].as_str()
        && previous["local"].is_object()
    {
        return Ok((previous["local"].clone(), key));
    }
    let local = aqb_data::load_local(directory, cfg)?;
    // An atomic replacement during this read may yield either valid generation.
    // Do not attach the old or new identity unless they agree.
    let verified = key.filter(|k| aqb_data::local_key(directory, cfg).as_ref() == Some(k));
    Ok((local, verified))
}

/// Reload quota history without discarding the model names and source status
/// of a live scan. Pass the previous in-memory {local, localKey} or JSON null.
/// Never reads source logs or SQLite. Do not serialize this returned view.
pub fn history_with_local(_home: &Path, config_path: &Path, previous: &Value) -> RuntimeResult {
    let cfg = services::read_config(config_path)?;
    let directory = dir(config_path)?;
    let (local, key) =
        cached_local(directory, &cfg, previous).map_err(|_| "读取本机用量存档失败")?;
    history_view(directory, local, key)
}

fn history_view(directory: &Path, local: Value, key: Option<String>) -> RuntimeResult {
    let mut out = json!({"localKey":key});
    out["history"] = aqb_data::load_history(directory).map_err(|_| "读取额度历史失败")?;
    out["local"] = local;
    Ok(out)
}

pub fn history(home: &Path, config_path: &Path, live: bool) -> RuntimeResult {
    if !live {
        return history_with_local(home, config_path, &Value::Null);
    }
    let cfg = services::read_config(config_path)?;
    let directory = dir(config_path)?;
    let (local, key) =
        aqb_data::refresh_local_keyed(directory, home, &cfg).map_err(|_| "读取本机用量失败")?;
    // Settings may change while a large rollout is being scanned.
    let latest = services::read_config(config_path)?;
    if ["codex", "opencode"]
        .iter()
        .any(|id| cfg["providers"][id]["enabled"] != latest["providers"][id]["enabled"])
        || cfg["providers"]["opencode"]["costEnabled"]
            != latest["providers"]["opencode"]["costEnabled"]
    {
        return history_with_local(home, config_path, &Value::Null);
    }
    history_view(directory, local, key)
}

#[cfg(test)]
mod tests;
