use chrono::{DateTime, Datelike, Days, Local, NaiveDate, TimeZone};
use serde_json::{json, Value};

pub const RETENTION_DAYS: usize = 35;

pub fn today() -> String {
    Local::now().date_naive().to_string()
}

pub(crate) fn day(key: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(key, "%Y-%m-%d")
        .ok()
        .filter(|date| date.to_string() == key)
}

pub(crate) fn stamp(value: &str) -> Option<DateTime<Local>> {
    let s = value.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&Local));
    }
    if let Some(d) = day(s) {
        return Local
            .from_local_datetime(&d.and_hms_opt(0, 0, 0)?)
            .earliest();
    }
    let n = s.parse::<i64>().ok().filter(|n| *n > 0)?;
    Local
        .timestamp_millis_opt(if n > 1_000_000_000_000 {
            n
        } else {
            n.checked_mul(1000)?
        })
        .single()
}

pub(crate) fn keys(today: NaiveDate, n: usize) -> Vec<String> {
    (0..n.clamp(1, RETENTION_DAYS))
        .rev()
        .map(|i| (today - Days::new(i as u64)).to_string())
        .collect()
}

pub fn month(selected: &str) -> Value {
    month_at(selected, Local::now().date_naive())
}

pub(crate) fn month_at(selected: &str, today: NaiveDate) -> Value {
    let first = today - Days::new(RETENTION_DAYS as u64 - 1);
    let anchor = day(selected).unwrap_or(today).clamp(first, today);
    let start = anchor.with_day(1).unwrap();
    let end = (start + Days::new(32)).with_day(1).unwrap();
    let leading = start.weekday().num_days_from_monday() as usize;
    let count = (end - start).num_days() as usize;
    let mut slots = vec![None; (leading + count).div_ceil(7) * 7];
    for i in 0..count {
        slots[leading + i] = Some((start + Days::new(i as u64)).to_string());
    }
    json!({"start":start.to_string(),"days":slots,"rows":slots.len()/7,
           "firstAvailable":first.max(start).to_string(),"lastAvailable":today.min(end.pred_opt().unwrap()).to_string(),
           "previous":(start>first).then(||start.pred_opt().unwrap().to_string()),
           "next":(end<=today).then(||end.to_string()),"keys":keys(today,RETENTION_DAYS)})
}
