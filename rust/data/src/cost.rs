use crate::{
    calendar,
    model::{array, enabled, number, text},
    RETENTION_DAYS,
};
use chrono::{DateTime, Days, Local, TimeZone};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const FIELDS: [&str; 5] = ["input", "output", "reasoning", "cacheRead", "cacheWrite"];
pub(crate) fn tokens(v: &Value) -> Value {
    let mut t = json!({});
    for field in FIELDS {
        let count = v[field].as_i64().unwrap_or_else(|| {
            number(&v[field])
                .or_else(|| text(&v[field]).parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.) as i64
        });
        t[field] = json!(count.max(0));
    }
    t
}

pub fn database_path(home: &Path) -> PathBuf {
    fn path(var: &str, home: &Path) -> Option<PathBuf> {
        let raw = std::env::var(var).ok()?;
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        Some(if let Some(rest) = s.strip_prefix("~/") {
            home.join(rest)
        } else {
            PathBuf::from(s)
        })
    }
    if std::env::var_os("HOME").as_deref() == Some(home.as_os_str()) {
        if let Some(custom) = path("AGENT_QUOTA_OPENCODE_DB", home) {
            return custom;
        }
        if let Some(data) = path("XDG_DATA_HOME", home) {
            return data.join("opencode/opencode.db");
        }
    }
    home.join(".local/share/opencode/opencode.db")
}

fn table_columns(db: &Connection, name: &str) -> rusqlite::Result<BTreeSet<String>> {
    let mut stmt = db.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let rows = stmt.query_map([name], |r| r.get(0))?;
    rows.collect()
}

fn timeline(
    db: &Connection,
    table: &str,
    cols: &BTreeSet<String>,
    from: i64,
    to: i64,
) -> rusqlite::Result<Vec<Value>> {
    let message = matches!(table, "session_message" | "message");
    let (projection, filter) = if message {
        let session = if cols.contains("session_id") {
            "COUNT(DISTINCT session_id)"
        } else {
            "0"
        };
        let role = if cols.contains("type") {
            "type"
        } else {
            "json_extract(data,'$.role')"
        };
        (format!("
           SUM(MAX(0,CAST(json_extract(data,'$.cost') AS REAL))),
           SUM(MAX(0,CAST(json_extract(data,'$.tokens.input') AS INTEGER))),
           SUM(MAX(0,CAST(json_extract(data,'$.tokens.output') AS INTEGER))),
           SUM(MAX(0,CAST(json_extract(data,'$.tokens.reasoning') AS INTEGER))),
           SUM(MAX(0,CAST(COALESCE(json_extract(data,'$.tokens.cache.read'),json_extract(data,'$.tokens.cacheRead')) AS INTEGER))),
           SUM(MAX(0,CAST(COALESCE(json_extract(data,'$.tokens.cache.write'),json_extract(data,'$.tokens.cacheWrite')) AS INTEGER))),
           {session},json_group_array(DISTINCT json_extract(data,'$.modelID'))"),
        format!(" AND CASE WHEN json_valid(data) THEN {role}='assistant' ELSE 0 END"))
    } else {
        let sum = |name: &str| {
            if cols.contains(name) {
                format!("SUM(MAX(0,{name}))")
            } else {
                "0".into()
            }
        };
        let model = if cols.contains("model") {
            "json_group_array(DISTINCT model)"
        } else {
            "NULL"
        };
        (
            format!(
                "{},{},{},{},{},{},COUNT(*),{model}",
                sum("cost"),
                sum("tokens_input"),
                sum("tokens_output"),
                sum("tokens_reasoning"),
                sum("tokens_cache_read"),
                sum("tokens_cache_write")
            ),
            String::new(),
        )
    };
    // Fixed internal table identifiers. Each row is dated in local time, even
    // when a migration has left second and millisecond timestamps together.
    let sql=format!("SELECT date(CASE WHEN time_created<100000000000 THEN time_created ELSE time_created/1000 END,'unixepoch','localtime') AS day,
        {projection} FROM {table} WHERE ((time_created BETWEEN ?1 AND ?2) OR (time_created BETWEEN ?3 AND ?4)){filter} GROUP BY day ORDER BY day");
    let mut stmt = db.prepare(&sql)?;
    let rows=stmt.query_map([from,to,from/1000,to/1000],|r|{
        let num=|i| r.get::<_,Option<f64>>(i).map(|n|n.unwrap_or(0.).max(0.));
        let mut values=json!({});
        for (i,field) in FIELDS.iter().enumerate(){
            values[*field]=json!(num(i+2)? as i64);
        }
        let models=r.get::<_,Option<String>>(8)?.and_then(|s|serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
        let names:BTreeSet<&str>=array(&models).iter().filter_map(Value::as_str).filter(|s|!s.is_empty()).collect();
        Ok(json!({"date":r.get::<_,String>(0)?,"cost":num(1)?,"tokens":values,"sessions":num(7)? as i64,"models":names}))
    })?;
    rows.collect()
}

fn query(path: &Path, days: usize, now: DateTime<Local>) -> rusqlite::Result<Vec<Value>> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; BEGIN;")?;
    let start = now.date_naive() - Days::new(days as u64 - 1);
    let from = (0..24)
        .find_map(|h| {
            Local
                .from_local_datetime(&start.and_hms_opt(h, 0, 0)?)
                .earliest()
        })
        .ok_or(rusqlite::Error::InvalidQuery)?;
    let mut found = false;
    // Old and new tables can coexist after an upgrade. Resolve precedence
    // independently per date so today's reading is independent of the range.
    // Never add two tables' totals for the same date.
    let mut rows = std::collections::BTreeMap::<String, Value>::new();
    let measured = |r: &Value| {
        number(&r["cost"]).unwrap_or(0.) > 0.
            || FIELDS
                .iter()
                .any(|f| r["tokens"][*f].as_i64().unwrap_or(0) > 0)
    };
    for table in ["session_message", "message", "session_v2", "session"] {
        let cols = table_columns(&db, table)?;
        if !cols.contains("time_created") {
            continue;
        }
        if matches!(table, "session_message" | "message") && !cols.contains("data") {
            continue;
        }
        found = true;
        for row in timeline(
            &db,
            table,
            &cols,
            from.timestamp_millis(),
            now.timestamp_millis(),
        )? {
            let day = text(&row["date"]);
            if rows
                .get(day)
                .is_none_or(|old| !measured(old) && measured(&row))
            {
                rows.insert(day.to_owned(), row);
            }
        }
        if rows.len() == days && rows.values().all(measured) {
            break;
        }
    }
    if !found {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(calendar::keys(now.date_naive(), days)
        .into_iter()
        .map(|day| {
            rows.remove(&day).unwrap_or_else(|| {
            json!({"date":day,"cost":0,"tokens":tokens(&Value::Null),"sessions":0,"models":[]})
        })
        })
        .collect())
}

type Version = (u64, u64, i64, i64, i64, i64);
fn version(path: &Path) -> Option<Version> {
    let m = fs::metadata(path).ok()?;
    Some((
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    ))
}
struct Cached {
    path: PathBuf,
    days: usize,
    day: String,
    version: [Option<Version>; 2],
    time: Instant,
    rows: Vec<Value>,
}
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
pub fn invalidate_costs() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn database_daily(path: &Path, days: usize) -> io::Result<Vec<Value>> {
    let now = Local::now();
    let day = now.date_naive().to_string();
    let days = days.clamp(1, RETENTION_DAYS);
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    let version = [version(path), version(Path::new(&wal))];
    if version[0].is_none() {
        return Err(io::ErrorKind::NotFound.into());
    }
    if let Some(c) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if c.path == path
            && c.days == days
            && c.day == day
            && c.version == version
            && c.time.elapsed() < Duration::from_secs(30)
        {
            return Ok(c.rows.clone());
        }
    }
    let rows = query(path, days, now).map_err(|_| io::Error::other("OpenCode 数据库不可读"))?;
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Cached {
        path: path.into(),
        days,
        day,
        version,
        time: Instant::now(),
        rows: rows.clone(),
    });
    Ok(rows)
}
pub(crate) fn summarize(rows: &[Value], days: usize, readable: bool) -> Value {
    let mut counts = tokens(&Value::Null);
    let mut sessions = 0i64;
    let mut cost = 0.;
    for r in rows {
        cost += number(&r["cost"]).unwrap_or_default().max(0.);
        sessions = sessions.saturating_add(r["sessions"].as_i64().unwrap_or_default());
        let t = tokens(&r["tokens"]);
        for f in FIELDS {
            counts[f] = json!(counts[f]
                .as_i64()
                .unwrap()
                .saturating_add(t[f].as_i64().unwrap()));
        }
    }
    json!({"days":days,"cost":cost,"tokens":counts,"sessions":sessions,"readable":readable})
}
pub fn cost_summary(home: &Path, provider: &Value, config: &Value, days: usize) -> Value {
    let days = days.clamp(1, RETENTION_DAYS);
    if provider["cost"].is_object() && matches!(days, 1 | 7) {
        let key = if days == 1 { "today" } else { "last7Days" };
        let cost = &provider["cost"];
        return json!({"cost":number(&cost[key]).unwrap_or_default().max(0.),"tokens":tokens(&cost["tokens"][key]),"sessions":0,"days":days,"readable":true});
    }
    if (provider.is_null() || provider["id"] == "opencode")
        && enabled(config, "opencode")
        && config["providers"]["opencode"]["costEnabled"] != false
    {
        if let Ok(rows) = database_daily(&database_path(home), days) {
            return summarize(&rows, days, true);
        }
    }
    summarize(&[], days, false)
}
