use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    All,
    Fast,
    Reader,
}

fn requested(only: &[String], id: &str) -> bool {
    only.is_empty() || only.iter().any(|s| s == id)
}
fn needs_reader(cfg: &Value) -> bool {
    let cookie = &cfg["providers"]["doubao"]["cookie"];
    services::needs_doubao_reader(cfg)
        && (cookie.is_null() || cookie.as_str().is_some_and(|s| s.trim().is_empty()))
}
pub(super) fn find<'a>(snapshot: &'a Value, id: &str) -> Option<&'a Value> {
    rows(&snapshot["providers"]).iter().find(|p| p["id"] == id)
}
pub(super) fn validate(cfg: &Value) -> Result<(), String> {
    if !cfg.is_object()
        || cfg.get("providers").is_some_and(|p| {
            p.as_object().is_none_or(|map| {
                map.values()
                    .any(|v| !v.is_object() || v.get("enabled").is_some_and(|x| !x.is_boolean()))
            })
        })
    {
        return Err("服务配置格式无效".into());
    }
    Ok(())
}
pub(super) fn collect(
    home: &Path,
    dir: &Path,
    cfg: &Value,
    only: &[String],
    read: impl FnOnce() -> Result<u64, &'static str>,
) -> RuntimeResult {
    validate(cfg)?;
    let mut effective = services::effective_config(cfg);
    // A locally supplied balance is transient. Never trust numbers written in config.json.
    let reading =
        (requested(only, "doubao") && needs_reader(&effective)).then(|| (stamp(), read()));
    let db = &mut effective["providers"]["doubao"];
    db.as_object_mut().unwrap().remove("clientBalance");
    if let Some((_, Ok(value))) = &reading {
        db["clientBalance"] = json!(value);
    }
    let mut result = aqb_providers::collect_in(&effective, home, dir, only)?;
    if let Some((at, balance)) = reading {
        if let Some(row) = result["providers"]
            .as_array_mut()
            .and_then(|a| a.iter_mut().find(|p| p["id"] == "doubao"))
        {
            row["sampledAt"] = json!(at);
            if let Err(reason) = balance {
                row["status"] = json!("error");
                row["error"] = json!(reason);
                row["headline"] = json!(reason);
                row["presentation"] = aqb_providers::presentation(row, &effective);
            }
        }
    }
    Ok(result)
}

/// Verify a prospective, flattened provider config. No persistence or check-in.
pub fn verify_provider(
    home: &Path,
    config_path: &Path,
    candidate: &Value,
    id: &str,
) -> RuntimeResult {
    validate(candidate)?;
    if !services::PROVIDERS.contains(&id) {
        return Err("不支持的服务".into());
    }
    let mut cfg = services::effective_config(candidate);
    cfg["providers"][id]["enabled"] = json!(true);
    cfg["hiddenProviders"] = json!([]);
    cfg["serviceStatusEnabled"] = json!(false);
    cfg["providers"]["opencode"]["costEnabled"] = json!(false);
    let result = collect(home, dir(config_path)?, &cfg, &[id.to_owned()], ocr::read)?;
    find(&result, id)
        .cloned()
        .ok_or_else(|| "未返回验证结果".into())
}

/// Reconcile two already committed snapshots without publishing or recording.
/// A delayed callback can neither restore a different account nor replace a
/// newer per-provider reading. Equal times prefer an in-memory live reading.
pub fn latest_snapshot(cfg: &Value, current: &Value, incoming: &Value) -> Value {
    let mut selected = services::current_accounts(cfg, incoming);
    if !rows(&incoming["providers"]).is_empty() && rows(&selected["providers"]).is_empty() {
        // All responses belonged to an older account selection. Even the
        // envelope's time and failure flags would be misleading here.
        selected = Value::Null;
    }
    let mut latest = baseline(cfg, current, selected);
    services::refresh_feed_age(&mut latest, Utc::now().timestamp());
    latest
}

fn baseline(cfg: &Value, previous: &Value, incoming: Value) -> Value {
    let mut base = services::current_accounts(cfg, previous);
    if base.is_null() {
        return incoming;
    }
    if incoming.is_null() {
        return base;
    }
    // Old collectors stamped only the envelope. Pin the source time before
    // merging so that refreshing an unrelated row never ages it forward.
    let stamp_missing = |snap: &Value, row: &mut Value| {
        if row["sampledAt"].is_null() {
            row["sampledAt"] = snap
                .get("sampledAt")
                .filter(|v| !v.is_null())
                .unwrap_or(&snap["updatedAt"])
                .clone();
        }
    };
    let feeds_checked = |s: &Value| services::source_millis(&s["feedsCheckedAt"]);
    let feeds = feeds_checked(&incoming).cmp(&feeds_checked(&base));
    if feeds.is_gt() {
        base["feedsCheckedAt"] = incoming["feedsCheckedAt"].clone();
        base["providers"].as_array_mut().unwrap().retain(|row| {
            let id = text(&row["id"]);
            services::PROVIDERS.contains(&id) || find(&incoming, id).is_some()
        });
    }
    for row in rows(&incoming["providers"]) {
        let id = text(&row["id"]);
        let dst = base["providers"].as_array_mut().unwrap();
        if let Some(prior) = dst.iter_mut().find(|p| p["id"] == id) {
            let order = sampled(previous, prior).cmp(&sampled(&incoming, row));
            if order.is_gt() || order.is_eq() && (prior["cached"] != true || row["cached"] == true)
            {
                continue;
            }
            *prior = row.clone();
            stamp_missing(&incoming, prior);
        } else if !feeds.is_lt() || services::PROVIDERS.contains(&id) {
            let mut added = row.clone();
            stamp_missing(&incoming, &mut added);
            dst.push(added);
        }
    }
    if sampled(&incoming, &Value::Null) >= sampled(previous, &Value::Null) {
        for row in base["providers"].as_array_mut().unwrap() {
            stamp_missing(previous, row);
        }
        for field in ["updatedAt", "sampledAt", "isOffline", "errorMessage"] {
            if let Some(value) = incoming.get(field) {
                base[field] = value.clone();
            }
        }
    }
    base
}

/// A publication lock is held by the caller, never during collection.
pub(super) fn fresh(
    source: &Value,
    cfg: &Value,
    base: &Value,
    incoming: &Value,
    only: &[String],
) -> Value {
    let mut selected = services::current_accounts(cfg, incoming);
    if let Some(items) = selected.get_mut("providers").and_then(Value::as_array_mut) {
        let limit = Utc::now().timestamp_millis() + 60_000;
        items.retain_mut(|row| {
            let id = text(&row["id"]);
            if !requested(only, id)
                || source["providers"][id] != cfg["providers"][id]
                || (id == "doubao"
                    && aqb_providers::hidden_doubao_without_web(source)
                        != aqb_providers::hidden_doubao_without_web(cfg))
            {
                return false;
            }
            let prior = find(base, id);
            if !services::PROVIDERS.contains(&id) && matches!(text(&row["status"]), "ok" | "warn") {
                if let Some(old) = prior.filter(|o| matches!(text(&o["status"]), "ok" | "warn")) {
                    let old_time = services::source_millis(&old["sampledAt"]);
                    let new_time = services::source_millis(&row["sampledAt"]);
                    let recovered = services::cached_failure(old).is_some()
                        || (old["cached"] == true && row["cached"] != true);
                    if new_time < old_time || new_time == old_time && !recovered {
                        return false;
                    }
                }
                row["feedReadAt"] = incoming["sampledAt"].clone();
            }
            sampled(incoming, row).is_some_and(|t| {
                t <= limit
                    && prior
                        .and_then(|p| sampled(base, p))
                        .is_none_or(|before| t > before)
            })
        });
    }
    selected
}

pub(super) fn notify(
    path: &Path,
    out: &mut Value,
    send: impl Fn(&str, &str) -> Result<(), String>,
) -> Result<(), String> {
    if out["config"]["notifications"]["enabled"] != true {
        return Ok(());
    }
    let _guard = lock(path, "notify.flock")?;
    out["config"] = services::read_config(path)?;
    let now = Utc::now().timestamp();
    let candidates = services::notification_candidates(&out["config"], &out["snapshot"], now);
    for candidate in rows(&candidates) {
        // Verify the account and that this sample wasn't superseded while queued.
        let cfg = services::read_config(path)?;
        let disk = load_cache(dir(path)?, &cfg)?;
        let latest = baseline(&cfg, &out["snapshot"], disk);
        if !rows(&services::notification_candidates(
            &cfg,
            &latest,
            Utc::now().timestamp(),
        ))
        .contains(candidate)
        {
            continue;
        }
        send(text(&candidate["title"]), text(&candidate["body"]))?;
        out["config"] = services::mark_notified(path, candidate)?;
        out["notified"] = json!(out["notified"].as_u64().unwrap_or(0) + 1);
    }
    Ok(())
}

pub(super) fn commit(
    home: &Path,
    path: &Path,
    previous: &Value,
    source: &Value,
    only: &[String],
    incoming: &Value,
    pending: bool,
) -> RuntimeResult {
    let directory = dir(path)?;
    let guard = lock(path, "flock")?;
    let cfg = services::read_config(path)?;
    validate(&cfg)?;
    let mut out = json!({"notified":0,"warnings":[],"pendingDoubao":pending && needs_reader(&cfg)});
    let disk = load_cache(directory, &cfg);
    if disk.is_err() {
        warn(&mut out, "旧快照格式异常，保留原文件")
    }
    let may_publish = disk.is_ok();
    let mut base = baseline(&cfg, previous, disk.unwrap_or_default());
    // A local feed may be unchanged for hours. Refresh its freshness separately
    // from accepting a new sample so a repeat cannot add history or notifications.
    services::refresh_feed_age(&mut base, Utc::now().timestamp());
    if !incoming.is_null() && !services::valid_snapshot(incoming) {
        out["snapshot"] = services::failed_snapshot(&cfg, &base, only);
        out["config"] = cfg;
        warn(&mut out, "本次额度格式异常，保留上次数据");
        drop(guard);
        add_spending(directory, &mut out);
        return Ok(out);
    }
    let mut batch = fresh(source, &cfg, &base, incoming, only);
    let mut retired = false;
    if only.is_empty() && incoming["providers"].is_array() {
        // A full refresh retires deleted feeds even if all other rows were
        // unchanged. A feed removed during collection cannot be resurrected.
        let feeds = aqb_providers::feed_ids(directory);
        let keep = |p: &Value| {
            let id = text(&p["id"]);
            services::PROVIDERS.contains(&id) || feeds.iter().any(|v| v == id)
        };
        if let Some(arr) = base.get_mut("providers").and_then(Value::as_array_mut) {
            let old_len = arr.len();
            arr.retain(keep);
            retired = arr.len() < old_len;
        }
        if let Some(arr) = batch.get_mut("providers").and_then(Value::as_array_mut) {
            arr.retain(keep);
        }
    }
    let accepted: Vec<_> = rows(&batch["providers"])
        .iter()
        .map(|p| text(&p["id"]).to_owned())
        .collect();
    if accepted.is_empty() {
        if retired {
            base["feedsCheckedAt"] = json!(stamp());
        }
        out["snapshot"] = base;
        out["config"] = cfg;
        if retired && may_publish {
            if services::save_cache(directory, &out["snapshot"]).is_err() {
                warn(&mut out, "未能保存最新快照")
            }
            publish(home, path, &mut out);
        }
        drop(guard);
        add_spending(directory, &mut out);
        return Ok(out);
    }
    let mut merged = services::merge_snapshot(&cfg, &base, &batch, &accepted);
    if only.is_empty() {
        merged["feedsCheckedAt"] = json!(stamp());
    } else if let Some(t) = base.get("feedsCheckedAt") {
        merged["feedsCheckedAt"] = t.clone();
    }
    // A recovered file can legitimately have the same source timestamp.
    // Let that repair the view without replaying a historical sample.
    batch["providers"].as_array_mut().unwrap().retain(|row| {
        let id = text(&row["id"]);
        services::PROVIDERS.contains(&id)
            || !find(&base, id).is_some_and(|prior| prior["sampledAt"] == row["sampledAt"])
    });
    if aqb_data::record(directory, &batch, &cfg).is_err() {
        warn(&mut out, "额度历史未能保存")
    }
    if may_publish && services::save_cache(directory, &merged).is_err() {
        warn(&mut out, "未能保存最新快照")
    }
    out["snapshot"] = merged;
    out["config"] = cfg;
    publish(home, path, &mut out);
    drop(guard);
    add_spending(directory, &mut out);
    if notify(path, &mut out, aqb_system::send_notification).is_err() {
        warn(&mut out, "通知未送达或未能记录")
    }
    out["snapshot"] = services::current_accounts(&out["config"], &out["snapshot"]);
    Ok(out)
}

fn run(home: &Path, path: &Path, previous: &Value, only: &[String], stage: Stage) -> RuntimeResult {
    let cfg = services::read_config(path)?;
    validate(&cfg)?;
    let directory = dir(path)?;
    let needs = requested(only, "doubao") && needs_reader(&cfg);
    let defer = needs && stage == Stage::Fast;
    let targets = if defer {
        let mut ids = if only.is_empty() {
            services::PROVIDERS
                .into_iter()
                .map(str::to_owned)
                .chain(aqb_providers::feed_ids(directory))
                .collect::<Vec<_>>()
        } else {
            only.to_owned()
        };
        ids.retain(|id| id != "doubao");
        ids
    } else {
        only.to_owned()
    };
    let batch = if (defer && targets.is_empty()) || (stage == Stage::Reader && !needs) {
        Value::Null
    } else {
        collect(home, directory, &cfg, &targets, ocr::read)?
    };
    commit(home, path, previous, &cfg, only, &batch, defer)
}

pub fn refresh(home: &Path, path: &Path, previous: &Value, only: &[String]) -> RuntimeResult {
    run(home, path, previous, only, Stage::All)
}
/// Publish remote and local-feed results first. If pendingDoubao is true,
/// schedule refresh_doubao separately, passing the newly published snapshot.
pub fn refresh_fast(home: &Path, path: &Path, previous: &Value, only: &[String]) -> RuntimeResult {
    // The GUI owns the instance lock, so only a sampler that started before
    // launch can still be collecting. Yield to it on the refresh worker only.
    // Release before network I/O and reread configuration after the handoff.
    drop(lock_for(path, "usage.flock", Duration::from_secs(60))?);
    run(home, path, previous, only, Stage::Fast)
}
pub fn refresh_doubao(home: &Path, path: &Path, previous: &Value) -> RuntimeResult {
    run(home, path, previous, &["doubao".into()], Stage::Reader)
}
