//! Derive both windows from the same read-only timeline the calendar uses.
use chrono::Local;
use serde_json::{json, Value};
use std::path::Path;

pub(crate) fn summary(home: &Path) -> Option<Value> {
    let days = aqb_data::database_daily(&aqb_data::database_path(home), 7).ok()?;
    if days.is_empty() {
        return None;
    }
    let today = Local::now().date_naive().to_string();
    let mut cost = [0_f64; 2];
    let mut tokens = [json!({}), json!({})];
    for day in days {
        for i in 0..=1 {
            if i == 0 && day["date"] != today {
                continue;
            }
            cost[i] += day["cost"].as_f64()?;
            for key in ["input", "output", "reasoning", "cacheRead", "cacheWrite"] {
                let n = day["tokens"][key].as_i64()?;
                let sum = tokens[i][key].as_i64().unwrap_or_default().checked_add(n)?;
                tokens[i][key] = json!(sum);
            }
        }
    }
    if tokens[0].as_object()?.is_empty() {
        tokens[0] = json!({"input":0,"output":0,"reasoning":0,"cacheRead":0,"cacheWrite":0})
    }
    let [day, week] = cost.map(|v| (v * 1e6).round() / 1e6);
    Some(
        json!({"currency":"USD","today":day,"last7Days":week,"tokens":{"today":tokens[0],"last7Days":tokens[1]}}),
    )
}
