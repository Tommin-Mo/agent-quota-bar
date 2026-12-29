use super::*;
use std::{collections::HashSet, path::Path};
use uuid::Uuid;

pub fn default_config() -> Value {
    json!({
        "refreshSeconds":300,"menuBarMode":"auto","menuBarIconScale":1.43,
        "providerOrder":["claude","codex","deepseek","opencode","trae","workbuddy"],
        "hiddenProviders":[],"appearance":"system",
        "style":{"warningPercent":45,"dangerPercent":20,"healthyColor":"","warningColor":"","dangerColor":"",
            "thresholds":{"trae":200,"workbuddy":500,"deepseek":5}},
        "notifications":{"enabled":false,"percent":20,"subscriptionDays":3,"staleHours":12,"credentialDays":60},
        "checkin":{"auto":true,"hour":9,"lastDate":"","lastSummary":"","lastAttempt":"","workbuddyStreak":0},
        "proxy":"auto","proxyHosts":["chatgpt.com","auth.openai.com"],
        "providers":{
            "claude":{"enabled":true,"token":""},"codex":{"enabled":true},"deepseek":{"enabled":true,"apiKey":""},
            "opencode":{"enabled":true,"apiKey":"","cookie":"","workspaceId":"","costEnabled":true},
            "trae":{"enabled":true,"edition":"cn"},"workbuddy":{"enabled":true,"token":"","uid":""},
            "doubao":{"enabled":true,"cookie":""}
        }
    })
}
/// Apply defaults for presentation without replacing a malformed opt-in with an enabled switch.
pub fn effective_config(cfg: &Value) -> Value {
    fn fill(cfg: &mut Value, defaults: Value) {
        if let (Some(out), Value::Object(map)) = (cfg.as_object_mut(), defaults) {
            for (k, v) in map {
                if let Some(existing) = out.get_mut(&k) {
                    fill(existing, v)
                } else {
                    out.insert(k, v);
                }
            }
        }
    }
    let mut merged = cfg.clone();
    fill(&mut merged, default_config());
    merged
}
fn decode(data: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(data)
        .ok()
        .filter(Value::is_object)
}
pub fn read_config(path: &Path) -> ServiceResult {
    let data = files::bytes(path)?.ok_or("配置文件不存在")?;
    decode(&data).ok_or_else(|| "配置文件格式损坏，未覆盖原配置".into())
}
fn encode(cfg: &Value) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(cfg).map_err(|_| "配置无法序列化")?;
    bytes.push(b'\n');
    Ok(bytes)
}
/// All read-modify-write operations use the same on-disk baseline under the Swift/Node lock.
/// Only startup is allowed to initialize/repair a missing or corrupt config.
pub(crate) fn transact(path: &Path, change: impl FnOnce(&Value) -> ServiceResult) -> ServiceResult {
    let _guard = files::lock(path, ".flock", true)?;
    let data = files::bytes(path)?.ok_or("配置文件不存在，已停止写入")?;
    let current = decode(&data).ok_or("配置文件损坏，已停止写入")?;
    let mut after = change(&current)?;
    if !after.is_object() {
        return Err("配置对象无效".into());
    }
    if after != current {
        checkin::preserve_receipts(&current, &mut after)?;
        files::backup(path, &data)?;
        files::write(path, &encode(&after)?, true)?;
    }
    Ok(after)
}
pub fn load_config(path: &Path) -> ServiceResult {
    let _guard = files::lock(path, ".flock", true)?;
    let raw = files::bytes(path)?;
    let mut cfg = match raw.as_deref().and_then(decode) {
        Some(cfg) => cfg,
        None => {
            if let Some(data) = raw.as_deref() {
                files::corrupt_backup(path, data)?;
            }
            let mut cfg = default_config();
            cfg["menuBarIconScaleBaseline"] = json!(1.43);
            cfg["menuBarIconScaleFactor"] = json!(1.0);
            files::write(path, &encode(&cfg)?, true)?;
            return Ok(cfg);
        }
    };
    // The retired panel picker and browser discovery settings have no
    // consumers. Keep explicit cookies, client selections, and account data.
    let mut changed = false;
    if let Some(map) = cfg.as_object_mut() {
        changed |= map.remove("panelWindow").is_some();
        changed |= map.remove("chromeCookies").is_some();
    }
    for id in ["opencode", "workbuddy"] {
        if let Some(provider) = cfg
            .get_mut("providers")
            .and_then(|v| v.get_mut(id))
            .and_then(Value::as_object_mut)
        {
            changed |= provider.remove("autoCookie").is_some();
        }
    }
    if !number(&cfg["menuBarIconScaleBaseline"]).is_some_and(|x| x > 0.0) {
        cfg["menuBarIconScaleBaseline"] = json!(number(&cfg["menuBarIconScale"])
            .filter(|x| *x > 0.0)
            .unwrap_or(1.43));
        cfg["menuBarIconScaleFactor"] = json!(1.0);
        changed = true;
    }
    // Retire only pre-independent results. Never clear checkin.doubao.date/state.
    if !string(&cfg["checkin"]["results"]["doubao"]).is_empty() {
        checkin::keep_doubao_reservation(&mut cfg, Utc::now().timestamp());
        cfg["checkin"]["results"]["doubao"] = json!("");
        changed = true;
    }
    for key in ["lastDetail", "lastSummary"] {
        let old = text(&cfg["checkin"], key);
        if old.contains("豆包") {
            cfg["checkin"][key] = json!(old
                .split(" · ")
                .filter(|s| !s.contains("豆包"))
                .collect::<Vec<_>>()
                .join(" · "));
            changed = true;
        }
    }
    if changed {
        files::backup(path, raw.as_deref().unwrap_or_default())?;
        files::write(path, &encode(&cfg)?, true)?;
    }
    Ok(cfg)
}
pub fn effective_menu_scale(cfg: &Value) -> f64 {
    let base = number(&cfg["menuBarIconScaleBaseline"])
        .or_else(|| number(&cfg["menuBarIconScale"]))
        .filter(|x| *x > 0.0)
        .unwrap_or(1.43);
    (base
        * number(&cfg["menuBarIconScaleFactor"])
            .unwrap_or(1.0)
            .clamp(0.5, 1.5))
    .clamp(0.3, 10.0)
}
pub fn valid_proxy(raw: &str) -> bool {
    matches!(raw, "" | "auto" | "off" | "none")
        || (!raw.contains(['\\', '#', '?'])
            && !raw.chars().any(|c| c.is_whitespace() || c.is_control())
            && raw.contains("://")
            && url::Url::parse(raw).is_ok_and(|url| {
                matches!(
                    url.scheme(),
                    "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
                ) && url.host_str().is_some_and(|h| !h.is_empty())
                    && url.port() != Some(0)
            }))
}
fn valid_keys(v: &Value) -> bool {
    let mut seen = HashSet::new();
    v.as_array().is_some_and(|arr| {
        arr.iter()
            .all(|x| valid_id(string(x)) && seen.insert(string(x)))
    })
}
fn valid_color(s: &str) -> bool {
    s.is_empty()
        || (s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit()))
}
pub(crate) fn validate_credential(key: &str, v: &Value) -> bool {
    if key == "useLocalLogin" {
        return v.is_boolean();
    }
    let Some(s) = v.as_str() else { return false };
    if s.chars().any(char::is_control) {
        return false;
    }
    match key {
        "edition" => matches!(s, "cn" | "sg" | "solo" | "solo-sg"),
        "mode" => matches!(s, "go" | "zen"),
        _ => true,
    }
}
fn validate_field(path: &str, v: &Value) -> bool {
    let within = |a: f64, b: f64| v.as_f64().is_some_and(|n| n >= a && n <= b);
    match path {
        "refreshSeconds" => v.as_i64().is_some_and(|n| n >= 30),
        "menuBarMode" => matches!(string(v), "auto" | "fixed" | "merged"),
        "menuBarProvider" | "lastActiveProvider" => valid_id(string(v)),
        "lastActiveAt" => parse_time(v).is_some(),
        "menuBarIconScaleFactor" => within(0.5, 1.5),
        "menuBarIconScale" | "menuBarIconScaleBaseline" => within(0.3, 10.0),
        "providerOrder" | "hiddenProviders" => valid_keys(v),
        "appearance" => matches!(string(v), "system" | "light" | "dark"),
        "designTheme" => matches!(string(v), "original" | "ink" | "glass" | "claude"),
        "style.warningPercent" => within(2.0, 99.0),
        "style.dangerPercent" => within(1.0, 98.0),
        "style.healthyColor" | "style.warningColor" | "style.dangerColor" => {
            v.as_str().is_some_and(valid_color)
        }
        "style.customColors.healthyColor"
        | "style.customColors.warningColor"
        | "style.customColors.dangerColor"
        | "notifications.enabled"
        | "checkin.auto"
        | "checkin.doubao.enabled" => v.is_boolean(),
        "style.thresholds.trae" | "style.thresholds.workbuddy" | "style.thresholds.deepseek" => {
            within(0.0, 100000.0)
        }
        "notifications.percent" => within(0.0, 100.0),
        "notifications.staleHours"
        | "notifications.subscriptionDays"
        | "notifications.credentialDays" => v.as_i64().is_some_and(|n| n >= 1),
        "checkin.hour" => matches!(v.as_i64(), Some(0..=23)),
        "proxy" => v.as_str().is_some_and(valid_proxy),
        "proxyHosts" => v.as_array().is_some_and(|arr| {
            arr.iter().all(|v| {
                !string(v).is_empty()
                    && string(v)
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            })
        }),
        _ => match path.split('.').collect::<Vec<_>>().as_slice() {
            ["providers", id, key] if valid_id(id) => match *key {
                "enabled" | "costEnabled" => v.is_boolean(),
                "clientMode" if matches!(*id, "trae" | "workbuddy") => {
                    matches!(string(v), "installed" | "manual")
                }
                "mode" if *id == "opencode" => validate_credential(key, v),
                "account" => validate_credential(key, v),
                k if credential_keys(id).contains(&k) => validate_credential(k, v),
                _ => false,
            },
            _ => false,
        },
    }
}
pub fn validate_settings(cfg: &Value, changes: &Value) -> ServiceResult {
    if !cfg.is_object() {
        return Err("配置对象无效".into());
    }
    let mut result = cfg.clone();
    let patch = changes.as_object().ok_or("请使用点分路径修改配置")?;
    let mut changed = HashSet::new();
    for (path, val) in patch {
        if !validate_field(path, val) {
            return Err("配置项或内容无效，已保留原值".into());
        }
        let mut parts = path.split('.');
        if let (Some("providers"), Some(id), Some(key)) = (parts.next(), parts.next(), parts.next())
        {
            if !matches!(key, "enabled" | "costEnabled") && read(cfg, path) != val {
                if !list(&cfg["providers"][id]["accounts"]).is_empty() {
                    return Err("请通过账户管理更新当前账号".into());
                }
                changed.insert(id);
            }
        }
        set(&mut result, path, val.clone())?;
    }
    for id in ["trae", "workbuddy"] {
        if patch
            .get(&format!("providers.{id}.clientMode"))
            .is_some_and(|mode| mode == "installed")
        {
            let p = &mut result["providers"][id];
            if !may_connect_client(id, p) {
                return Err("请先移除手动账户，再选择本机客户端".into());
            }
            if let Some(fields) = p.as_object_mut() {
                if fields.remove("accounts").is_some() {
                    changed.insert(id);
                }
                if fields.remove("activeAccount").is_some() {
                    changed.insert(id);
                }
            }
        }
    }
    for id in changed {
        result["providers"][id]["quotaRevision"] = json!(Uuid::new_v4().to_string());
        if id == "doubao" && read(cfg, "checkin.doubao.enabled") == true {
            set(&mut result, "checkin.doubao.enabled", json!(false))?;
        }
    }
    if patch.contains_key("checkin.doubao.enabled") && patch["checkin.doubao.enabled"] == true {
        let db = &result["providers"]["doubao"];
        if db["enabled"] == false || !checkin::valid_cookie(&db["cookie"]) {
            return Err("请先配置豆包登录态".into());
        }
        let revision = json!(text(db, "quotaRevision"));
        set(&mut result, "checkin.doubao.enabled", json!(true))?;
        set(
            &mut result,
            "checkin.doubao.start",
            json!(beijing_day(Utc::now().timestamp() + 86400)),
        )?;
        set(&mut result, "checkin.doubao.revision", revision)?;
    }
    if patch.contains_key("style.warningPercent") || patch.contains_key("style.dangerPercent") {
        let (w, d) = thresholds(&result);
        if patch
            .get("style.dangerPercent")
            .and_then(Value::as_f64)
            .is_some_and(|v| v > w - 1.0)
        {
            return Err("危险值必须比警戒值低至少 1%".into());
        }
        set(&mut result, "style.warningPercent", json!(w))?;
        set(&mut result, "style.dangerPercent", json!(d))?;
    }
    if patch.contains_key("menuBarIconScaleFactor") {
        result["menuBarIconScale"] = json!(effective_menu_scale(&result));
    }
    Ok(result)
}
pub fn save_config(path: &Path, base: &Value, changes: &Value) -> ServiceResult {
    transact(path, |disk| {
        for key in changes.as_object().ok_or("配置变更无效")?.keys() {
            let provider = if key == "checkin.doubao.enabled" {
                Some("doubao")
            } else {
                key.strip_prefix("providers.")
                    .and_then(|k| k.split('.').next())
            };
            if let Some(id) = provider {
                if base["providers"][id] != disk["providers"][id] {
                    return Err("账户配置已更新，请重试".into());
                }
            }
        }
        validate_settings(disk, changes)
    })
}

/// One-time, explicitly requested adoption of a working pre-Rust local client.
/// This is not an account switch. Preserve all quota, selection, and daily IDs.
/// A missing or mismatched row, disabled switch, manual selection or prior
/// account deletion disqualifies the entire request before anything is written.
pub fn adopt_legacy_clients(path: &Path, providers: &str) -> ServiceResult {
    let mut ids = HashSet::new();
    for id in providers.split(',') {
        if !matches!(id, "codex" | "trae" | "workbuddy") || !ids.insert(id) {
            return Err("迁移仅接受明确且不重复的本机客户端".into());
        }
    }
    let dir = path.parent().ok_or("配置路径无效")?;
    transact(path, |disk| {
        let cache = load_cache(dir, disk)?;
        let mut next = disk.clone();
        for id in &ids {
            let p = &disk["providers"][*id];
            if p["enabled"] != true
                || p.get("activeAccount").is_some()
                || p.get("accounts").is_some()
                || !list(&cache["providers"]).iter().any(|r| {
                    r["id"] == *id
                        && matches!(text(r, "status"), "ok" | "warn")
                        && !list(&r["metrics"]).is_empty()
                })
            {
                return Err("仅可沿用已有有效快照且启用的本机账号".into());
            }
            if credential_keys(id)
                .iter()
                .filter(|k| !matches!(**k, "edition" | "useLocalLogin"))
                .any(|k| p.get(*k).is_some_and(|v| v != ""))
            {
                return Err("手动账户无需迁移".into());
            }
            if *id == "codex" {
                if p.get("useLocalLogin").is_some_and(|v| v != true) {
                    return Err("本机登录已关闭，未更改".into());
                }
                next["providers"][*id]["useLocalLogin"] = json!(true);
            } else {
                if p.get("clientMode").is_some_and(|v| v != "installed") {
                    return Err("已选择手动接入，未更改".into());
                }
                next["providers"][*id]["clientMode"] = json!("installed");
                if !installed_client(id, &next["providers"][*id]) {
                    return Err("本机客户端设置冲突".into());
                }
            }
        }
        Ok(next)
    })
}
#[cfg(test)]
mod migration_tests {
    use super::*;
    #[test]
    fn retire_only_obsolete_browser_selectors_without_touching_connections_or_claims() {
        let path = tempfile::tempdir().unwrap();
        let file = path.path().join("config.json");
        let mut wanted = default_config();
        wanted["providers"]["opencode"]["cookie"] = json!("fixture");
        wanted["providers"]["workbuddy"]["clientMode"] = json!("installed");
        wanted["checkin"]["doubao"] = json!({"enabled":true,"state":"pending","date":"2026-12-29"});
        wanted["menuBarIconScaleBaseline"] = json!(1.43);
        wanted["custom"] = json!({"autoCookie":true});
        let mut legacy = wanted.clone();
        legacy["chromeCookies"] = json!({"profile":"Default"});
        legacy["panelWindow"] = json!({"opencode":"weekly"});
        for id in ["opencode", "workbuddy"] {
            legacy["providers"][id]["autoCookie"] = json!(true);
        }
        std::fs::write(&file, legacy.to_string()).unwrap();
        let current = load_config(&file).unwrap();
        assert!(current.get("panelWindow").is_none());
        assert!(current.get("chromeCookies").is_none());
        assert_eq!(current, wanted);
        assert_eq!(read_config(&file).unwrap(), wanted);
        assert_eq!(load_config(&file).unwrap(), wanted);
        for key in [
            "chromeCookies.profile",
            "providers.opencode.autoCookie",
            "providers.workbuddy.autoCookie",
        ] {
            let v = if key == "chromeCookies.profile" {
                json!("Default")
            } else {
                json!(false)
            };
            assert!(validate_settings(&current, &json!({(key):v})).is_err());
        }
    }
    #[test]
    fn migration_is_explicit_atomic_and_keeps_old_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let ids = ["codex", "trae", "workbuddy"];
        let mut cfg = default_config();
        cfg["providers"]["trae"]["quotaRevision"] = json!("old");
        cfg["checkin"]["doubao"] = json!({"enabled":true,"start":"2026-12-30","state":"pending"});
        let write = |cfg: &Value| std::fs::write(&path, serde_json::to_vec(cfg).unwrap()).unwrap();
        write(&cfg);
        let req = "codex,trae,workbuddy";
        for bad in ["", "codex,codex", "codex,doubao", req] {
            assert!(adopt_legacy_clients(&path, bad).is_err())
        }
        let rows=ids.iter().map(|id|json!({"id":id,"name":id,"status":"ok","localAccountID":if *id=="trae" {"old"}else{""},"metrics":[{"kind":"credit","label":"积分","value":15}]})).collect::<Vec<Value>>();
        let snap = json!({"providers":rows,"updatedAt":"2026-12-29T09:00:00Z"});
        save_cache(dir.path(), &snap).unwrap();
        for (id, k, v) in [
            ("codex", "useLocalLogin", json!(false)),
            ("trae", "clientMode", json!("manual")),
            ("trae", "accounts", json!([])),
            ("workbuddy", "cookie", json!("existing")),
            ("trae", "quotaRevision", json!("changed")),
        ] {
            let mut edited = cfg.clone();
            edited["providers"][id][k] = v;
            write(&edited);
            assert!(adopt_legacy_clients(&path, req).is_err());
            assert_eq!(read_config(&path).unwrap(), edited);
        }
        write(&cfg);
        let after = adopt_legacy_clients(&path, req).unwrap();
        assert_eq!(after["providers"]["codex"]["useLocalLogin"], true);
        for id in ["trae", "workbuddy"] {
            assert!(installed_client(id, &after["providers"][id]));
        }
        assert_eq!(after["providers"]["trae"]["quotaRevision"], "old");
        assert_eq!(after["checkin"], cfg["checkin"]);
        assert_eq!(
            current_accounts(&after, &snap),
            current_accounts(&cfg, &snap)
        );
        assert_eq!(adopt_legacy_clients(&path, req).unwrap(), after);
    }
}
