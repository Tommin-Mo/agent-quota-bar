//! Imported documents already contain a verified reading. They must not enter
//! the online refresh, permission, widget, notification or check-in pipelines.
use super::*;

/// Called after the file is created, with the row from providers::parse_import.
/// Return only the new row. UI state may have changed while disk I/O ran.
pub fn publish_import(path: &Path, mut row: Value) -> RuntimeResult {
    let directory = dir(path)?;
    let id = text(&row["id"]).to_owned();
    if !aqb_providers::valid_feed_id(&id)
        || row["status"] != "ok"
        || rows(&row["metrics"]).is_empty()
    {
        return Err("不支持的本地服务".into());
    }
    let _guard = lock(path, "flock").map_err(|_| "文件已导入，配置正忙，请稍后刷新")?;
    let cfg = services::read_config(path).map_err(|_| "文件已导入，配置暂不可用")?;
    let provider = &cfg["providers"][&id];
    if !provider.is_null() && !provider.is_object() {
        return Err("文件已导入，本地服务配置无效".into());
    }
    if provider.get("enabled").is_some_and(|value| value != true) {
        row = json!({"id":id,"name":row["name"],"status":"disabled","sampledAt":row["sampledAt"],"metrics":[]});
    }
    let at = stamp();
    row["feedReadAt"] = json!(at);
    let single = json!({"schema":1,"updatedAt":at,"sampledAt":at,"providers":[row]});
    if !services::valid_snapshot(&single)
        || rows(&services::current_accounts(&cfg, &single)["providers"]).is_empty()
    {
        return Err("文件已导入，本地服务配置已变化".into());
    }
    let mut out = json!({"row":row,"warnings":[]});
    match services::save_feed_cache(directory, &row) {
        Ok(None) => return Err("文件已导入，保留较新的读数".into()),
        Ok(Some(true)) => {
            if aqb_data::record_only(directory, &single, &cfg, &[id]).is_err() {
                warn(&mut out, "文件已导入，历史记录暂未更新");
            }
        }
        Ok(Some(false)) => {}
        Err(_) => warn(&mut out, "文件已导入，原额度缓存暂未更新"),
    }
    Ok(out)
}
