//! Optional health data never overrides a quota result. Cache misses and failures
//! share the same TTL so a broken status service does not delay every refresh.
use crate::{
    feeds::read_json,
    http::{Api, Request},
    list,
    metrics::clean,
    string,
};
use chrono::Utc;
use serde_json::{json, Value};
use std::{io::Write, path::Path};

fn endpoint(id: &str) -> Option<&'static str> {
    match id {
        "codex" => Some("https://status.openai.com/api/v2/status.json"),
        "opencode" => Some("https://status.opencode.ai/api/status"),
        "deepseek" => Some("https://status.deepseek.com/api/widget/v1/summary.json"),
        _ => None,
    }
}
fn state(id: &str, v: &Value) -> Option<&'static str> {
    match (id, string(v).to_ascii_lowercase().as_str()) {
        ("codex", "none") | ("opencode" | "deepseek", "operational") => Some("ok"),
        ("codex", "minor") | ("opencode" | "deepseek", "degraded") | (_, "maintenance") => {
            Some("degraded")
        }
        ("codex", "major" | "critical")
        | ("opencode", "outage")
        | ("deepseek", "partial_outage" | "full_outage") => Some("outage"),
        _ => None,
    }
}
fn parse(id: &str, data: &Value) -> Option<Value> {
    let mut desc = String::new();
    let status = match id {
        "codex" => {
            desc = clean(string(&data["status"]["description"]), 160);
            state(id, &data["status"]["indicator"])?
        }
        "opencode" => {
            let components = list(&data["components"]);
            let status = state(id, &data["status"]).or_else(|| {
                components
                    .iter()
                    .filter_map(|v| state(id, &v["status"]))
                    .max_by_key(|s| match *s {
                        "outage" => 2,
                        "degraded" => 1,
                        _ => 0,
                    })
            })?;
            if status != "ok" {
                if let Some(active) = list(&data["incidents"])
                    .iter()
                    .find(|v| v["resolvedAt"].is_null())
                {
                    desc = [string(&active["service"]), string(&active["reason"])]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .map(|s| clean(s, 160))
                        .collect::<Vec<_>>()
                        .join(" · ");
                }
                if desc.is_empty() {
                    let affected = components
                        .iter()
                        .filter(|v| state(id, &v["status"]).is_some_and(|s| s != "ok"))
                        .map(|v| clean(string(&v["service"]), 40))
                        .filter(|s| !s.is_empty())
                        .take(3)
                        .collect::<Vec<_>>();
                    if !affected.is_empty() {
                        desc = format!("{} {status}", affected.join(", "))
                    }
                }
            }
            status
        }
        "deepseek" => {
            let status = state(id, &data["overall"]["status"])?;
            if status != "ok" {
                desc = list(&data["ongoing_incidents"])
                    .iter()
                    .chain(list(&data["in_progress_maintenances"]))
                    .map(|v| clean(string(&v["title"]), 160))
                    .find(|s| !s.is_empty())
                    .unwrap_or_default()
            }
            status
        }
        _ => return None,
    };
    if desc.is_empty() {
        desc = match status {
            "ok" => "All systems operational",
            "degraded" => "Degraded performance",
            _ => "Service outage",
        }
        .into()
    }
    if id == "opencode" && data["stale"] == true {
        desc.push_str(" · stale")
    }
    Some(json!({"serviceStatus":status,"serviceStatusDescription":clean(&desc,160)}))
}
fn cached(path: &Path, id: &str, now: i64, fetch: impl FnOnce() -> Option<Value>) -> Option<Value> {
    let mut cache = read_json(path, 16384)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let entry = &cache[id];
    if entry["at"]
        .as_i64()
        .is_some_and(|n| (0..300_000).contains(&now.saturating_sub(n)))
    {
        return Some(entry["value"].clone());
    }
    let value = fetch();
    cache[id] = json!({"at":now,"value":value});
    if let Some(obj) = cache.as_object_mut() {
        obj.retain(|key, _| endpoint(key).is_some());
    }
    if let Some(dir) = path.parent() {
        if let Ok(mut file) = tempfile::NamedTempFile::new_in(dir) {
            if file.write_all(cache.to_string().as_bytes()).is_ok() {
                let _ = file.persist(path);
            }
        }
    }
    value
}
pub(crate) fn attach(api: &dyn Api, dir: &Path, id: &str, row: &mut Value, cache: bool) {
    let Some(url) = endpoint(id) else { return };
    let path = dir.join("status-cache.json");
    let fetch = || {
        let body = api.send(Request::get(url).timeout(2)).ok()?;
        parse(id, &body)
    };
    let result = if cache {
        cached(&path, id, Utc::now().timestamp_millis(), fetch)
    } else {
        fetch()
    };
    if let Some(v) =
        result.filter(|v| matches!(string(&v["serviceStatus"]), "ok" | "degraded" | "outage"))
    {
        row["serviceStatus"] = v["serviceStatus"].clone();
        row["serviceStatusDescription"] = json!(clean(string(&v["serviceStatusDescription"]), 160));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_mapping_and_failures() {
        for (id, v, state) in [
            (
                "codex",
                json!({"status":{"indicator":"minor","description":"a\nb"}}),
                "degraded",
            ),
            ("opencode", json!({"status":"operational"}), "ok"),
            (
                "opencode",
                json!({"components":[{"status":"degraded"},{"status":"outage"}]}),
                "outage",
            ),
            (
                "deepseek",
                json!({"overall":{"status":"partial_outage"}}),
                "outage",
            ),
        ] {
            let s = parse(id, &v).unwrap();
            assert_eq!(s["serviceStatus"], state);
            assert!(!s["serviceStatusDescription"]
                .as_str()
                .unwrap()
                .contains('\n'));
            assert_eq!(parse(id, &json!({"status":"unknown"})), None);
        }
    }
    #[test]
    fn negative_cache_has_bounded_ttl_and_handles_clock_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("status-cache.json");
        assert!(cached(&path, "codex", 1, || None).is_none());
        assert!(cached(&path, "codex", 300000, || panic!())
            .unwrap()
            .is_null());
        assert_eq!(
            cached(&path, "codex", 300001, || Some(json!(1))),
            Some(json!(1))
        );
        assert_eq!(cached(&path, "codex", 1, || Some(json!(2))), Some(json!(2)));
        assert!(cached(&path, "deepseek", 1, || None).is_none());
    }
}
