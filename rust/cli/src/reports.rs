use super::*;
use chrono::{DateTime, Local, NaiveDate};
use std::{
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
};

const COST_IDS: [&str; 4] = ["deepseek", "trae", "workbuddy", "opencode"];
pub(super) fn name(id: &str) -> &str {
    match id {
        "codex" => "Codex",
        "claude" => "Claude",
        "deepseek" => "DeepSeek",
        "opencode" => "OpenCode",
        "trae" => "Trae",
        "workbuddy" => "WorkBuddy",
        "doubao" => "豆包",
        _ => id,
    }
}
fn read(path: &Path, max: u64) -> Option<Value> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let st = f.metadata().ok()?;
    if !st.is_file() || st.len() > max {
        return None;
    }
    let mut buf = vec![];
    f.take(max + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max {
        return None;
    }
    serde_json::from_slice(&buf).ok()
}
fn round(v: &Value) -> Option<f64> {
    v.as_f64()
        .map(|n| (n * 10000.).round() / 10000.)
        .filter(|n| n.is_finite())
}
fn day(s: &str) -> bool {
    s.len() == 10 && NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok_and(|d| d.to_string() == s)
}
fn sample(v: &Value) -> Option<DateTime<Local>> {
    DateTime::from_timestamp_millis(aqb_services::source_millis(v)?)
        .map(|time| time.with_timezone(&Local))
}
fn select(v: &Value, keys: &[&str]) -> Value {
    let mut out = json!({});
    for key in keys {
        if let Some(x) = v.get(*key).filter(|x| !x.is_array() && !x.is_object()) {
            out[*key] = x.clone()
        }
    }
    out
}
fn tokens(v: &Value) -> Value {
    let mut out = json!({});
    for key in ["input", "output", "reasoning", "cacheRead", "cacheWrite"] {
        if let Some(n) = v[key].as_u64() {
            out[key] = json!(n)
        }
    }
    out
}
fn cost_tokens(v: &Value) -> Value {
    json!({"today":tokens(&v["today"]),"last7Days":tokens(&v["last7Days"])})
}
fn cost_day(v: &Value, args: &Args) -> Value {
    let mut out = select(
        v,
        &[
            "schema",
            "ok",
            "day",
            "stale",
            "generatedAt",
            "recordedAt",
            "snapshotAt",
            "snapshotSource",
        ],
    );
    let rows = list(&v["providers"])
        .iter()
        .filter(|r| args.includes(string(&r["id"])))
        .map(|r| {
            let mut row = select(
                r,
                &[
                    "id",
                    "name",
                    "unit",
                    "todaySpent",
                    "overnight",
                    "last7Days",
                    "balance",
                    "consumed",
                    "sampledAt",
                    "source",
                ],
            );
            if r["tokens"].is_object() {
                row["tokens"] = cost_tokens(&r["tokens"])
            }
            row
        })
        .collect::<Vec<_>>();
    out["providers"] = Value::Array(rows);
    out
}
fn app_entry(r: &Value) -> Value {
    let mut row = select(
        r,
        &[
            "date",
            "provider",
            "usedPercent",
            "remainingPercent",
            "balance",
            "consumed",
            "cost",
            "status",
            "plan",
            "updatedAt",
            "dailyDelta",
            "deltaUnit",
            "costCurrency",
            "activeIntervals",
            "balanceUnit",
            "referenceWindow",
        ],
    );
    if r["tokens"].is_object() {
        row["tokens"] = tokens(&r["tokens"])
    }
    for k in [
        "windows",
        "windowEnds",
        "windowResets",
        "dailyTotals",
        "overnightTotals",
    ] {
        if let Some(m) = r[k].as_object() {
            let values = m
                .iter()
                .filter(|(_, v)| v.is_number())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            row[k] = Value::Object(values);
        }
    }
    row
}

impl Context<'_> {
    fn usage_state(&self) -> Result<Value> {
        read(&self.dir.join("usage.json"), 8 * 1024 * 1024)
            .filter(|v| v.is_object() && day(string(&v["day"])))
            .ok_or_else(|| failed("usage_missing", "没有可读的用量，请先在 App 中刷新"))
    }
    pub(super) fn usage(&self, args: &Args) -> Result<Value> {
        let raw = self.usage_state()?;
        let mut safe = json!({"day":raw["day"]});
        for id in &COST_IDS[..3] {
            if args.includes(id) && raw[*id].is_object() {
                safe[*id] = select(
                    &raw[*id],
                    &["baseline", "lastBalance", "spent", "updatedAt", "overnight"],
                );
            }
        }
        Ok(
            json!({"schema":1,"ok":true,"path":self.dir.join("usage.json"),"day":raw["day"],
            "stale":raw["day"]!=aqb_data::today(),"usage":safe}),
        )
    }
    pub(super) fn cost(&self, args: &Args) -> Result<Value> {
        let mut ids = COST_IDS
            .iter()
            .filter(|id| args.includes(id))
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        let usage = if ids.iter().any(|id| id != "opencode") {
            self.usage_state()?
        } else {
            Value::Null
        };
        let today = aqb_data::today();
        let stale = usage["day"].as_str().map(|s| s != today);
        if args.record && stale == Some(true) {
            if !args.allow_stale || string(&usage["day"]) > today.as_str() {
                return Err(failed("stale_usage", "用量日期与今天不符，请刷新后再记录"));
            }
            // OpenCode only supplies today's spend, never the archived day's.
            ids.retain(|id| id != "opencode");
        }
        let cfg = if self.path.try_exists().unwrap_or(true) || args.live {
            self.config()?
        } else {
            json!({})
        };
        let snap = if ids.is_empty() {
            Value::Null
        } else if args.live {
            self.collect(&cfg, &ids)?
        } else {
            self.cache(&cfg)?
        };
        let source = if snap.is_null() {
            "none"
        } else if args.live {
            "live"
        } else {
            "cache"
        };
        let mut rows = vec![];
        for id in &ids {
            let id = id.as_str();
            let provider = list(&snap["providers"])
                .iter()
                .find(|v| v["id"] == id)
                .unwrap_or(&Value::Null);
            let mut row = json!({"id":id,"name":name(id),"todaySpent":null});
            if id == "opencode" {
                let cost = &provider["cost"];
                row["unit"] = json!("USD");
                // A previous-day cache is still useful as a balance, but never as today's spend.
                let fresh =
                    DateTime::parse_from_rfc3339(string(&provider["sampledAt"])).is_ok_and(|t| {
                        let local = t.with_timezone(&Local);
                        let today = Local::now();
                        local.date_naive() == today.date_naive()
                            && local <= today + chrono::Duration::minutes(1)
                    });
                if fresh
                    && cfg["providers"][id]["costEnabled"] != false
                    && (cost["today"].is_number() || cost["last7Days"].is_number())
                {
                    row["sampledAt"] = provider["sampledAt"].clone();
                    row["todaySpent"] = json!(round(&cost["today"]));
                    row["last7Days"] = json!(round(&cost["last7Days"]));
                    if cost["tokens"].is_object() {
                        row["tokens"] = cost_tokens(&cost["tokens"])
                    }
                    row["source"] = json!("opencode-local-db")
                } else {
                    row["note"] = json!("暂无本机成本，请检查 OpenCode 数据库或使用 --live")
                }
            } else {
                let state = &usage[id];
                let who = aqb_data::identity(provider);
                let service = &cfg["providers"][id];
                let legacy = state.get("identity").is_none()
                    && string(&service["activeAccount"]).is_empty()
                    && string(&service["quotaRevision"]).is_empty()
                    && list(&service["accounts"]).is_empty();
                let same_account = legacy || (!provider.is_null() && state["identity"] == who);
                let mut spent = None;
                if !provider.is_null() {
                    spent = round(&usage["spentByIdentity"][format!("{id}:{who}")])
                }
                if spent.is_none() && same_account {
                    spent = round(&state["spent"])
                }
                row["todaySpent"] = json!(spent);
                if !provider.is_null() {
                    let estimate = round(&usage["overnightByIdentity"][format!("{id}:{who}")])
                        .or_else(|| same_account.then(|| round(&state["overnight"])).flatten());
                    if let Some(n) = estimate.filter(|n| *n > 0. && spent.is_some_and(|v| v >= *n))
                    {
                        row["overnight"] = json!(n);
                    }
                }
                if same_account && (state["updatedAt"].is_string() || state["updatedAt"].is_i64()) {
                    row["sampledAt"] = state["updatedAt"].clone()
                }
                // A live or cached wallet can identify the account and currency
                // without belonging to the day of the spending ledger.
                let include_wallet = !args.record
                    || sample(&provider["sampledAt"])
                        .is_some_and(|t| usage["day"] == t.date_naive().to_string());
                if id == "deepseek" {
                    let unit = list(&provider["metrics"])
                        .iter()
                        .find(|m| m["kind"] == "credit")
                        .and_then(|m| m["currency"].as_str())
                        .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase()));
                    row["unit"] = json!(unit);
                    if unit.is_none() {
                        row["todaySpent"] = Value::Null;
                        row.as_object_mut().unwrap().remove("overnight");
                        row["note"] = json!("暂无可核对币种的余额");
                    } else if include_wallet && provider["balance"].is_number() {
                        row["balance"] = provider["balance"].clone()
                    }
                } else {
                    row["unit"] = json!("credits");
                    if include_wallet && provider["consumed"].is_number() {
                        row["consumed"] = provider["consumed"].clone()
                    }
                }
            }
            rows.push(row);
        }
        let mut value = json!({"schema":1,"ok":true,"day":usage["day"],"generatedAt":now(),"stale":stale,"snapshotSource":source,
            "snapshotAt":snap["updatedAt"],"providers":rows});
        if ids.is_empty() {
            value["note"] = json!("仅支持 DeepSeek、Trae、WorkBuddy 和 OpenCode 成本")
        }
        Ok(value)
    }
    pub(super) fn record(&self, args: &Args) -> Result<Value> {
        let mut record = self.cost(args)?;
        if !list(&record["providers"])
            .iter()
            .any(|r| r["todaySpent"].is_number())
        {
            return Err(failed(
                "no_cost",
                "所选服务没有当日成本记录，未覆盖已有历史",
            ));
        }
        // OpenCode does not depend on usage.json. Its cost is accepted only for
        // a snapshot observed during the current local day. Keep plain 'cost'
        // compatible with the old CLI (no sampling day for OpenCode alone).
        if record["day"].is_null() {
            let observed =
                DateTime::parse_from_rfc3339(string(&record["providers"][0]["sampledAt"]))
                    .map_err(|_| failed("no_cost", "本机成本采样时间不可用"))?
                    .with_timezone(&Local)
                    .date_naive();
            record["day"] = json!(observed.to_string());
        }
        // Collection may have crossed local midnight. Validate the actual
        // observation dates again before constructing any filename.
        let date = string(&record["day"]).to_owned();
        let current = Local::now();
        let today = current.date_naive().to_string();
        if !day(&date)
            || date > today
            || (date != today && !args.allow_stale)
            || list(&record["providers"]).iter().any(|row| {
                let stamp = &row["sampledAt"];
                !stamp.is_null()
                    && sample(stamp).is_none_or(|t| {
                        t.date_naive().to_string() != date
                            || t > current + chrono::Duration::minutes(1)
                    })
            })
        {
            return Err(failed("stale_usage", "采样日期不一致，请刷新后再记录"));
        }
        record["stale"] = json!(date != today);
        record["recordedAt"] = json!(now());
        let dir = self.dir.join("history");
        let path = dir.join(format!("{date}.json"));
        let err = || failed("history_write_failed", "无法写入命令行历史");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|_| err())?;
        // Lock the stable directory, not the file replaced by rename. Two
        // concurrent writers must not both succeed against an older record.
        let lock = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&dir)
            .map_err(|_| err())?;
        lock.try_lock().map_err(|_| err())?;
        if path.try_exists().map_err(|_| err())? {
            let old = read(&path, 128 * 1024).ok_or_else(err)?;
            if old["day"] != date || !old["providers"].is_array() {
                return Err(err());
            }
            if date != today
                || list(&record["providers"]).iter().any(|row| {
                    list(&old["providers"]).iter().any(|prior| {
                        prior["id"] == row["id"]
                            && prior["todaySpent"].is_number()
                            && (!row["todaySpent"].is_number()
                                || sample(&row["sampledAt"]) < sample(&prior["sampledAt"]))
                    })
                })
            {
                return Err(failed(
                    "stale_usage",
                    "已有历史记录，未用过期或缺失的采样覆盖",
                ));
            }
        }
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| err())?;
        writeln!(file, "{record:#}").map_err(|_| err())?;
        file.as_file().sync_all().map_err(|_| err())?;
        file.persist(&path).map_err(|_| err())?;
        Ok(json!({"schema":1,"ok":true,"recorded":path,"record":record}))
    }
    pub(super) fn history(&self, args: &Args) -> Result<Value> {
        let app_path = self.dir.join("history.json");
        let available = app_path.try_exists().unwrap_or(false);
        let doc = aqb_data::load_history(self.dir)
            .map_err(|_| failed("history_invalid", "App 历史不可读，未改动原文件"))?;
        let entries = list(&doc["entries"])
            .iter()
            .filter(|r| args.includes(string(&r["provider"])))
            .map(app_entry)
            .collect::<Vec<_>>();
        let dir = self.dir.join("history");
        let mut files = vec![];
        if dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            for entry in fs::read_dir(&dir)
                .map_err(|_| failed("history_invalid", "命令行历史目录不可读"))?
                .flatten()
            {
                let name = entry.file_name();
                if name
                    .to_str()
                    .and_then(|s| s.strip_suffix(".json"))
                    .is_some_and(day)
                    && entry.file_type().is_ok_and(|t| t.is_file())
                {
                    files.push(entry.path());
                }
            }
        }
        files.sort_unstable();
        let days = files
            .iter()
            .rev()
            .take(args.limit)
            .filter_map(|p| read(p, 128 * 1024))
            .filter(|v| v["providers"].is_array())
            .map(|v| cost_day(&v, args))
            .collect::<Vec<_>>();
        Ok(
            json!({"schema":1,"ok":true,"app":{"path":app_path,"available":available,"retentionDays":aqb_data::RETENTION_DAYS,
            "entries":entries},"cli":{"dir":dir,"days":days}}),
        )
    }
    pub(super) fn accounts(&self, args: &Args) -> Result<Value> {
        let cfg = self.config()?;
        let mut rows = vec![];
        for id in aqb_services::PROVIDERS {
            let p = &cfg["providers"][id];
            if !args.includes(id) || (args.only.is_empty() && !p.is_object()) {
                continue;
            }
            let accounts = aqb_services::accounts(&cfg, id);
            let mut users = vec![];
            let fields = |v: &Value| {
                aqb_services::credential_keys(id)
                    .iter()
                    .copied()
                    .filter(|k| !string(&v[*k]).trim().is_empty() || v[*k] == true)
                    .collect::<Vec<_>>()
            };
            for a in list(&accounts) {
                let mut user = select(a, &["id", "label", "updatedAt", "lastUsedAt"]);
                user["legacy"] = json!(a["isLegacy"] == true);
                user["credentialFields"] = json!(fields(&a["credentials"]));
                users.push(user);
            }
            if id == "doubao" && !fields(p).is_empty() {
                users.push(json!({"id":"default","label":"默认账号","legacy":true,"credentialFields":fields(p)}))
            }
            // A deleted or ambiguous explicit selection cannot be replaced by
            // another user's account. Old flat configs may omit the selection.
            let key = string(&p["activeAccount"]).trim();
            let active = if !aqb_services::account_mirror_matches(id, p)
                || (!p["activeAccount"].is_null() && !p["activeAccount"].is_string())
            {
                None
            } else {
                let selected = if key.is_empty() {
                    users.first().and_then(|u| u["id"].as_str())
                } else {
                    Some(key)
                };
                selected.filter(|key| {
                    !key.is_empty() && users.iter().filter(|u| u["id"] == *key).count() == 1
                })
            };
            let mode = if users.is_empty() {
                "none"
            } else if users[0]["legacy"] == true {
                "legacy"
            } else {
                "accounts"
            };
            rows.push(json!({"id":id,"name":name(id),"mode":mode,"activeAccount":active,"accounts":users}));
        }
        Ok(json!({"schema":1,"ok":true,"path":self.path,"providers":rows}))
    }
}
