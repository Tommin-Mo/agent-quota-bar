use super::*;

pub(super) fn checkin_with(
    path: &Path,
    mode: &str,
    execute: impl FnMut(&Value, &[String], &dyn Fn(&str) -> bool) -> RuntimeResult,
) -> RuntimeResult {
    let report = services::run_checkin(path, mode, execute)?;
    let cfg = services::read_config(path)?;
    Ok(json!({"config":cfg,"refresh":report["refresh"],"report":report}))
}

/// Manual and GUI auto requests never include Doubao. Only the installed
/// scheduled worker may reserve an eligible Doubao claim. No retry here.
pub fn checkin(home: &Path, path: &Path, mode: &str) -> RuntimeResult {
    if mode == "background" && !aqb_system::owns_background_tasks(home, path) {
        return Err("当前副本不能执行后台签到".into());
    }
    checkin_with(path, mode, |cfg, only, guard| {
        if only.is_empty()
            || !only.iter().all(|id| {
                matches!(id.as_str(), "trae" | "workbuddy")
                    || (mode == "background" && id == "doubao" && only.len() == 1)
            })
        {
            return Err("签到服务范围无效".into());
        }
        aqb_providers::checkin_guarded(cfg, home, only, guard)
    })
}
pub fn checkin_background(home: &Path, path: &Path) -> RuntimeResult {
    checkin(home, path, "background")
}

pub fn usage_sample(home: &Path, path: &Path) -> RuntimeResult {
    if !aqb_system::owns_background_tasks(home, path) {
        return Err("当前副本不能执行后台采样".into());
    }
    // The inexpensive instance lock also covers an app that is still
    // launching. Avoid querying the running-app catalog on each idle wake.
    let Some(_worker) = aqb_system::acquire_usage_lock(home, path)? else {
        return Ok(json!({"skipped":"busy"}));
    };
    if aqb_system::gui_running() {
        return Ok(json!({"skipped":"gui-running"}));
    }
    sample_with(home, path, aqb_providers::collect_in)
}

pub(super) fn sample_with(
    home: &Path,
    path: &Path,
    collect: impl FnOnce(&Value, &Path, &Path, &[String]) -> RuntimeResult,
) -> RuntimeResult {
    let directory = dir(path)?;
    let source = services::read_config(path)?;
    refresh::validate(&source)?;
    let mut cfg = services::effective_config(&source);
    cfg["serviceStatusEnabled"] = json!(false);
    let ids = ["deepseek", "trae", "workbuddy", "codex", "opencode"].map(String::from);
    let batch = collect(&cfg, home, directory, &ids)?;
    if !services::valid_snapshot(&batch) {
        return Err("后台额度格式异常，本次未入账".into());
    }
    let _guard = lock(path, "flock")?;
    let current = services::read_config(path)?;
    let base = load_cache(directory, &current)?;
    let selected = refresh::fresh(&source, &current, &base, &batch, &ids);
    aqb_data::record_only(directory, &selected, &current, &ids).map_err(|_| "后台记录未能保存")?;
    let sampled = rows(&selected["providers"])
        .iter()
        .filter(|p| matches!(text(&p["status"]), "ok" | "warn"))
        .count();
    // The widget needs fresh values even when the GUI is closed. Keep
    // providers outside this job's scope, and never return account data.
    let mut out = json!({"sampled":sampled, "warnings":[]});
    out["snapshot"] = services::merge_snapshot(&current, &base, &selected, &ids);
    out["config"] = current;
    publish_widget(home, &mut out);
    Ok(json!({"sampled":sampled,"warnings":out["warnings"].take()}))
}
