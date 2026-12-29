use super::*;
use std::{borrow::Cow, collections::HashSet, path::Path};
use uuid::Uuid;

pub fn credential_keys(id: &str) -> &'static [&'static str] {
    match id {
        "codex" => &[
            "authPath",
            "codexHome",
            "token",
            "accountId",
            "useLocalLogin",
        ],
        "claude" => &["token"],
        "deepseek" => &["apiKey"],
        "opencode" => &["apiKey", "cookie", "workspaceId"],
        "trae" => &["edition", "token", "deviceId", "userId"],
        "workbuddy" => &["token", "uid", "cookie"],
        "doubao" => &["cookie"],
        _ => &[],
    }
}
fn mode(fields: &Value, fallback: &str) -> &'static str {
    match (
        text(fields, "apiKey").is_empty(),
        text(fields, "cookie").is_empty(),
    ) {
        (true, false) => "zen",
        (false, true) => "go",
        _ if fields["mode"].as_str().unwrap_or(fallback) == "zen" => "zen",
        _ => "go",
    }
}
fn normalize(id: &str, fields: &Value, fallback: &str) -> ServiceResult {
    let mut out = json!({});
    for (k, v) in fields.as_object().ok_or("账户字段格式无效")? {
        if k.is_empty() || k.contains('.') || k.chars().any(char::is_control) {
            return Err("账户字段无效".into());
        }
        if k == "useLocalLogin" && v.is_boolean() {
            out[k] = v.clone();
            continue;
        }
        if !config::validate_credential(k, v) {
            return Err("账户字段格式无效".into());
        }
        if !string(v).trim().is_empty() {
            out[k] = json!(string(v).trim());
        }
    }
    let has = |key: &str| !text(&out, key).is_empty();
    match id {
        "opencode" if !has("apiKey") && !has("cookie") => {
            return Err("请填写 Go API Key 或 Zen Cookie".into())
        }
        "opencode" => out["mode"] = json!(mode(&out, fallback)),
        "deepseek" if !has("apiKey") => return Err("请填写 API Key".into()),
        "claude" if !has("token") => return Err("请填写 Claude OAuth Access Token".into()),
        "trae" if !has("edition") => return Err("请选择有效的 Trae 版本".into()),
        "workbuddy" if !has("token") && !has("cookie") => {
            return Err("请填写账户 Token 或 Cookie".into())
        }
        "codex"
            if !has("authPath")
                && !has("codexHome")
                && !has("token")
                && out["useLocalLogin"] != true =>
        {
            return Err("请提供 Codex 登录配置".into())
        }
        _ => {}
    }
    Ok(out)
}
fn slug(label: &str, account: &str) -> String {
    let s = format!("{label}-{account}").to_lowercase();
    let slug = s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        "account".into()
    } else {
        slug.chars().take(48).collect()
    }
}
fn parse(id: &str, entry: &Value, legacy: bool) -> Value {
    let mut fields = if !legacy && entry["credentials"].is_object() {
        entry["credentials"].clone()
    } else {
        json!({})
    };
    for &k in credential_keys(id) {
        if fields.get(k).is_none() {
            let raw = &entry[k];
            if raw.as_str().is_some_and(|s| !s.trim().is_empty()) {
                fields[k] = json!(string(raw).trim())
            } else if raw.is_number() {
                fields[k] = json!(raw.to_string())
            } else if k == "useLocalLogin" && *raw == true {
                fields[k] = json!(true)
            }
        }
    }
    let account = text(entry, "account").trim();
    // A Trae edition is present in the factory defaults, even before login.
    if legacy
        && account.is_empty()
        && (fields == json!({}) || (id == "trae" && text(&fields, "token").is_empty()))
    {
        return Value::Null;
    }
    if id == "opencode" {
        fields["mode"] = json!(mode(&fields, text(entry, "mode")));
    }
    let mut row = if legacy {
        json!({"id":"default","label":"默认账号"})
    } else {
        entry.clone()
    };
    let label = text(&row, "label").trim().to_owned();
    if text(&row, "id").trim().is_empty() {
        row["id"] = json!(slug(&label, account))
    }
    row["label"] = if label.is_empty() {
        row["id"].clone()
    } else {
        json!(label)
    };
    row["account"] = json!(account);
    row["credentials"] = fields;
    row["isLegacy"] = json!(legacy);
    if let Some(obj) = row.as_object_mut() {
        for &k in credential_keys(id) {
            obj.remove(k);
        }
    }
    row
}
pub fn accounts(cfg: &Value, id: &str) -> Value {
    if !PROVIDERS.contains(&id) || id == "doubao" {
        return json!([]);
    }
    let p = &cfg["providers"][id];
    if let Some(a) = p.get("accounts") {
        if !a.is_array() || !list(a).is_empty() {
            return Value::Array(
                list(a)
                    .iter()
                    .filter(|e| e.is_object())
                    .map(|e| parse(id, e, false))
                    .collect(),
            );
        }
    }
    let legacy = parse(id, p, true);
    if legacy.is_null() {
        json!([])
    } else {
        json!([legacy])
    }
}
pub fn active_account(cfg: &Value, id: &str) -> Value {
    let p = &cfg["providers"][id];
    if !PROVIDERS.contains(&id) || id == "doubao" {
        return Value::Null;
    }
    let rows = list(&p["accounts"]);
    if rows.is_empty() {
        return if account_mirror_matches(id, p) {
            parse(id, p, true)
        } else {
            Value::Null
        };
    }
    // Preserve a unique selection when only its credential mirror is stale,
    // so the UI can offer to repair the selected account.
    selected_row(p, rows).map_or(Value::Null, |row| parse(id, row, false))
}
fn selected_row<'a>(provider: &Value, rows: &'a [Value]) -> Option<&'a Value> {
    let key = match provider.get("activeAccount") {
        Some(value) => value.as_str()?.trim(),
        None => "",
    };
    let first = rows.first()?;
    let key = if key.is_empty() {
        text(first, "id")
    } else {
        key
    };
    let mut found = rows.iter().filter(|a| text(a, "id") == key);
    let selected = found.next()?;
    if !selected.is_object()
        || found.next().is_some()
        || selected.get("id").is_some_and(|v| !v.is_string())
    {
        return None;
    }
    Some(selected)
}
/// The provider adapter uses the flat fields and attributes the result to
/// activeAccount. Do not trust that pairing after an external config edit.
pub fn account_mirror_matches(id: &str, provider: &Value) -> bool {
    if id == "doubao" || !PROVIDERS.contains(&id) {
        return true;
    }
    let Some(raw) = provider.get("accounts") else {
        return true;
    };
    let Some(rows) = raw.as_array() else {
        return false;
    };
    if rows.is_empty() {
        return provider.get("activeAccount").is_none_or(|v| v == "");
    }
    let Some(selected) = selected_row(provider, rows) else {
        return false;
    };
    if selected.get("credentials").is_some_and(|v| !v.is_object()) {
        return false;
    }
    // This is a hot path for widget and menu updates. Compare by reference
    // rather than cloning each account, cookie and token into a new JSON row.
    let field = |k: &str| selected["credentials"].get(k).unwrap_or(&selected[k]);
    if id == "opencode" {
        let actual = text(provider, "mode");
        let expected = mode(provider, "go");
        let declared = string(field("mode"));
        if (!actual.is_empty() && actual != expected)
            || (!declared.is_empty() && declared != expected)
        {
            return false;
        }
    }
    credential_keys(id).iter().all(|&k| {
        if k == "useLocalLogin" {
            let selected = field(k);
            let inferred =
                !text(provider, "authPath").is_empty() || !text(provider, "codexHome").is_empty();
            return provider.get(k).is_none_or(Value::is_boolean)
                && (selected.is_boolean() || selected.is_null())
                && local_login(provider) == selected.as_bool().unwrap_or(inferred);
        }
        mirror_text(&provider[k]).is_some_and(|flat| Some(flat) == mirror_text(field(k)))
    })
}
fn mirror_text(v: &Value) -> Option<Cow<'_, str>> {
    match v {
        Value::Null => Some(Cow::Borrowed("")),
        Value::Number(n) => Some(Cow::Owned(n.to_string())),
        Value::String(s) if !s.chars().any(char::is_control) => Some(Cow::Borrowed(s.trim())),
        _ => None,
    }
}
fn local_login(fields: &Value) -> bool {
    fields["useLocalLogin"].as_bool().unwrap_or_else(|| {
        !text(fields, "authPath").is_empty() || !text(fields, "codexHome").is_empty()
    })
}
// Match the collector's source precedence without reading a file or resolving
// symlinks. Path equality ignores "." and repeated separators but keeps case
// and "..", which can identify different files on macOS.
fn check_codex_source(rows: &[Value], fields: &Value, editing: Option<&str>) -> Result<(), String> {
    let home = std::env::home_dir().unwrap_or_default();
    let resolve = |raw: &str| {
        if raw == "~" {
            home.clone()
        } else {
            home.join(raw.strip_prefix("~/").unwrap_or(raw))
        }
    };
    let file = |fields: &Value| {
        if !text(fields, "token").trim().is_empty() || !local_login(fields) {
            return None;
        }
        let path = text(fields, "authPath").trim();
        let dir = text(fields, "codexHome").trim();
        Some(if !path.is_empty() {
            resolve(path)
        } else if !dir.is_empty() {
            resolve(dir).join("auth.json")
        } else {
            home.join(".codex/auth.json")
        })
    };
    if let Some(path) = file(fields) {
        if rows.iter().any(|a| {
            Some(text(a, "id")) != editing && file(&a["credentials"]).as_ref() == Some(&path)
        }) {
            return Err("此登录文件已关联账户，请选择其他文件".into());
        }
    }
    Ok(())
}
pub fn stale_accounts(cfg: &Value, days: i64, now: i64) -> Value {
    let cutoff = now.saturating_sub(days.max(1).saturating_mul(86400));
    let mut result = Vec::new();
    for id in PROVIDERS {
        for a in list(&accounts(cfg, id)) {
            if a["isLegacy"] == false
                && unix(&a["updatedAt"])
                    .or_else(|| unix(&a["createdAt"]))
                    .is_some_and(|t| t < cutoff)
            {
                result.push(json!({"id":a["id"],"label":a["label"],"provider":id}));
            }
        }
    }
    Value::Array(result)
}
fn mirror(id: &str, p: &mut Value, account: &Value) {
    let selected = text(account, "id");
    let promoting_original = text(p, "activeAccount").is_empty()
        && ((selected == "default" && account["fromSingleAccount"] == true)
            || account["fromImplicitAccount"] == true);
    // A legacy flat wallet has no selection key before OR after removal.
    // Invalidate outstanding responses and old snapshots even in that case.
    if account.is_null() || selected != text(p, "activeAccount") && !promoting_original {
        p["selectionRevision"] = json!(Uuid::new_v4().to_string())
    }
    p["activeAccount"] = json!(selected);
    // Re-entering the same wallet resumes its own history. A changed
    // credential gets a new baseline without resetting any other wallet.
    p["quotaRevision"] = json!(text(account, "quotaRevision"));
    p["account"] = json!(text(account, "account"));
    let fields = &account["credentials"];
    for &k in credential_keys(id) {
        p[k] = fields.get(k).cloned().unwrap_or_else(|| {
            if k == "useLocalLogin" {
                json!(local_login(fields))
            } else {
                json!("")
            }
        });
    }
    if id == "opencode" {
        p["mode"] = json!(mode(fields, text(p, "mode")))
    }
}
/// Calculates a candidate without writing anything. Verification must not activate the account.
pub fn account_candidate(cfg: &Value, action: &Value) -> ServiceResult {
    let id = text(action, "provider");
    if !PROVIDERS.contains(&id) || id == "doubao" {
        return Err("该服务不支持多账户".into());
    }
    if !cfg.is_object() || (!cfg["providers"].is_null() && !cfg["providers"].is_object()) {
        return Err("服务配置格式无效".into());
    }
    let mut result = cfg.clone();
    let p = &mut result["providers"][id];
    if p.is_null() {
        *p = json!({})
    }
    if !p.is_object()
        || p.get("accounts")
            .is_some_and(|a| !a.is_array() || list(a).iter().any(|e| !e.is_object()))
    {
        return Err("账户配置格式无效".into());
    }
    let op = text(action, "op");
    let key = text(action, "id").trim();
    if action.get("makeActive").is_some_and(|x| !x.is_boolean())
        || ["label", "id", "account"].iter().any(|k| {
            action
                .get(*k)
                .is_some_and(|x| !x.is_string() || string(x).chars().any(char::is_control))
        })
    {
        return Err("账户信息无效".into());
    }
    let stamp = iso(Utc::now().timestamp());
    let mut rows = match accounts(cfg, id) {
        Value::Array(a) => a,
        _ => Vec::new(),
    };
    let mut keys = HashSet::new();
    for a in &mut rows {
        if !keys.insert(text(a, "id").to_owned()) {
            return Err("账户编号重复，无法安全编辑".into());
        }
        if a.get("quotaRevision").is_some_and(|v| !v.is_string()) {
            return Err("账户版本无效".into());
        }
        if a.get("quotaRevision").is_none() {
            // Before per-wallet revisions all rows shared the provider stamp.
            a["quotaRevision"] = json!(text(p, "quotaRevision"));
        }
        if a["isLegacy"] == true {
            if op == "activate" && key == "default" {
                return Ok(result);
            }
            // Keep the pre-list identity for history, notifications and
            // check-in receipts. A literal existing "default" is unrelated.
            if text(p, "activeAccount").is_empty() {
                a["fromSingleAccount"] = json!(true);
            }
            a["updatedAt"] = json!(stamp);
            a["createdAt"] = json!(stamp);
        }
        a.as_object_mut().unwrap().remove("isLegacy");
    }
    let active = active_account(cfg, id);
    // Older lists can omit activeAccount. Only the first, uniquely selected
    // account with a matching credential mirror ever owned the empty key.
    if text(p, "activeAccount").is_empty()
        && !list(&p["accounts"]).is_empty()
        && account_mirror_matches(id, p)
        && !rows
            .iter()
            .any(|a| a["fromSingleAccount"] == true || a["fromImplicitAccount"] == true)
    {
        if let Some(first) = rows.first_mut().filter(|a| {
            a["id"] == active["id"] && text(a, "quotaRevision") == text(p, "quotaRevision")
        }) {
            first["fromImplicitAccount"] = json!(true);
        }
    }
    let was_active = text(&active, "id") == key;
    let idx = rows.iter().position(|a| text(a, "id") == key);
    let fallback = text(p, "mode");
    match op {
        "add" => {
            let base = if key.is_empty() {
                Uuid::new_v4().to_string()
            } else {
                key.to_owned()
            };
            let mut unique = base.clone();
            let mut i = 2;
            while keys.contains(&unique) {
                unique = format!("{base}-{i}");
                i += 1
            }
            let label = text(action, "label").trim();
            let normalized = normalize(id, &action["credentials"], fallback)?;
            if id == "codex" {
                check_codex_source(&rows, &normalized, None)?;
            }
            let new = json!({"id":unique,"quotaRevision":Uuid::new_v4().to_string(),"label":if label.is_empty(){"未命名账户"}else{label},"account":text(action,"account").trim(),"createdAt":stamp,"updatedAt":stamp,"credentials":normalized});
            if action["makeActive"] != false || rows.is_empty() {
                mirror(id, p, &new)
            } else if text(p, "activeAccount").is_empty() {
                mirror(id, p, &rows[0]);
            }
            rows.push(new);
        }
        "activate" | "update" => {
            let index = idx.ok_or("找不到账号")?;
            let old = &rows[index]["credentials"];
            let fields = normalize(
                id,
                if op == "update" {
                    action.get("credentials").unwrap_or(old)
                } else {
                    old
                },
                fallback,
            )?;
            if id == "codex" && op == "update" && fields != *old {
                check_codex_source(&rows, &fields, Some(key))?;
            }
            let changed = fields != *old || (was_active && !account_mirror_matches(id, p));
            let entry = &mut rows[index];
            if changed {
                entry["quotaRevision"] = json!(Uuid::new_v4().to_string())
            }
            if op == "update" {
                for k in ["label", "account"] {
                    if let Some(s) = action.get(k) {
                        entry[k] = json!(string(s).trim())
                    }
                }
                entry["updatedAt"] = json!(stamp);
            } else {
                entry["lastUsedAt"] = json!(stamp)
            }
            entry["credentials"] = fields;
            if op == "activate" || was_active {
                mirror(id, p, entry)
            }
        }
        "remove" => {
            // A removal is not permission to collect from, or sign in as,
            // the next saved wallet. Require a verified switch first.
            if was_active && rows.len() > 1 {
                return Err("请先切换到其他账户，再移除此账户".into());
            }
            rows.remove(idx.ok_or("找不到账号")?);
            if rows.is_empty() {
                mirror(id, p, &Value::Null)
            }
        }
        _ => return Err("账户操作无效".into()),
    }
    if rows.is_empty() && matches!(id, "trae" | "workbuddy") {
        // Removing the final manual account also revokes a previous choice
        // of client login. Reconnection requires a new explicit selection.
        p["clientMode"] = json!("manual");
        let fields = p.as_object_mut().ok_or("账户配置格式无效")?;
        fields.remove("accounts");
        fields.remove("activeAccount");
    } else {
        p["accounts"] = Value::Array(rows);
    }
    Ok(result)
}
// Only an append that left the selection, credentials and original rows
// untouched can safely merge with an in-flight addition. This includes the
// selection revision so switching A -> B -> A also invalidates stale work.
fn only_appended_accounts(before: &Value, after: &Value) -> bool {
    let (Some(old), Some(new)) = (before["accounts"].as_array(), after["accounts"].as_array())
    else {
        return false;
    };
    let (Some(a), Some(b)) = (before.as_object(), after.as_object()) else {
        return false;
    };
    new.len() > old.len()
        && new.starts_with(old)
        && a.len() == b.len()
        && a.iter()
            .all(|(k, v)| k == "accounts" || b.get(k) == Some(v))
}
pub fn update_account(path: &Path, base: &Value, action: &Value) -> ServiceResult {
    config::transact(path, |disk| {
        let id = text(action, "provider");
        let before = &base["providers"][id];
        let after = &disk["providers"][id];
        if before != after && !(action["op"] == "add" && only_appended_accounts(before, after)) {
            return Err("账户列表已更新，请重新打开账户管理后重试".into());
        }
        account_candidate(disk, action)
    })
}

/// Both the editor and the durable switch require a live quota observation.
/// A successful login can still return only a placeholder or reset voucher.
pub fn verified_account_reading(row: &Value, id: &str) -> bool {
    row["id"] == id
        && used(row)
        && row.get("cached").is_none_or(|v| v == false)
        && (row["error"].is_null() || row["error"] == "")
        && parse_time(&row["sampledAt"]).is_some_and(|at| {
            (chrono::Duration::zero()..=chrono::Duration::seconds(120)).contains(&(Utc::now() - at))
        })
        && list(&row["metrics"]).iter().any(|metric| {
            if text(metric, "label").trim().is_empty() {
                return false;
            }
            match text(metric, "kind") {
                "percent" => metric["remainingPercent"]
                    .as_f64()
                    .is_some_and(|v| (0.0..=100.0).contains(&v)),
                "credit" => metric["value"]
                    .as_f64()
                    .is_some_and(|v| v >= 0. || matches!(id, "deepseek" | "opencode" | "doubao")),
                "text" if id == "codex" && metric["label"] == "积分余额" => {
                    metric["value"] == "无限" || text(metric, "value").parse::<u64>().is_ok()
                }
                _ => false,
            }
        })
}

/// Private, one-use selection. Keep this in memory until a live read succeeds.
/// In particular, do not derive Debug or persist a pending change to disk.
pub struct AccountSwitch {
    provider: String,
    original: Value,
    selected: Value,
}

impl AccountSwitch {
    pub fn prepare(base: &Value, provider: &str, key: &str) -> Result<Self, String> {
        let action = json!({"op":"activate","provider":provider,"id":key});
        let proposed = account_candidate(base, &action)?;
        let selected = &proposed["providers"][provider];
        if key.is_empty()
            || selected["activeAccount"] != key
            || !account_mirror_matches(provider, selected)
        {
            return Err("目标账户不可用".into());
        }
        Ok(Self {
            provider: provider.into(),
            original: base["providers"][provider].clone(),
            selected: selected.clone(),
        })
    }
    pub fn provider(&self) -> &str {
        &self.provider
    }
    pub fn key(&self) -> &str {
        text(&self.selected, "activeAccount")
    }
    pub fn query(&self, cfg: &Value) -> Value {
        let mut fields = self.selected.clone();
        // The private probe contains only the chosen credential. Preserve the
        // effective owner before removing the migration marker with the list.
        fields["activeAccount"] = json!(aqb_data::wallet_owner(&self.selected));
        if let Some(obj) = fields.as_object_mut() {
            obj.remove("accounts");
        }
        fields["enabled"] = json!(true);
        fields["costEnabled"] = json!(false);
        json!({"providers":{(&self.provider):fields},"proxy":cfg["proxy"],"proxyHosts":cfg["proxyHosts"],"serviceStatusEnabled":false})
    }

    /// The caller must still have the original window's request ticket.
    /// A late retry cannot write after a switch, even A → B → A.
    pub fn commit(self, path: &Path, row: &Value) -> ServiceResult {
        let id = &self.provider;
        let snap = json!({"updatedAt":row["sampledAt"],"providers":[row]});
        let cfg = json!({"providers":{(id):self.selected}});
        if !verified_account_reading(row, id)
            || !valid_snapshot(&snap)
            || list(&current_accounts(&cfg, &snap)["providers"]).is_empty()
        {
            return Err("目标账户验证失败".into());
        }
        config::transact(path, |disk| {
            if disk["providers"][id] != self.original {
                return Err("账户已变更，请重新选择".into());
            }
            let mut value = disk.clone();
            value["providers"][id] = self.selected;
            Ok(value)
        })
    }
}
