use chrono::{DateTime, Local, NaiveDate};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};
use walkdir::WalkDir;

pub fn provider_for_bundle(bundle: &str) -> Option<&'static str> {
    match bundle {
        "com.openai.codex" => Some("codex"),
        "com.anthropic.claudefordesktop" => Some("claude"),
        "ai.opencode.desktop" => Some("opencode"),
        "com.tencent.workbuddy.mac" => Some("workbuddy"),
        "cn.trae.app" => Some("trae"),
        crate::DOUBAO_BUNDLE => Some("doubao"),
        _ => None,
    }
}

/// Call on the AppKit thread. Does not activate or open any app.
pub fn frontmost_provider() -> Option<String> {
    autoreleasepool(|_| {
        let bundle = NSWorkspace::sharedWorkspace()
            .frontmostApplication()?
            .bundleIdentifier()?;
        provider_for_bundle(&bundle.to_string()).map(str::to_string)
    })
}
fn millis(n: i64) -> Option<i64> {
    if n <= 0 {
        None
    } else if n > 100_000_000_000 {
        Some(n)
    } else {
        n.checked_mul(1000)
    }
}
fn modified(path: &Path) -> Option<i64> {
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() {
        return None;
    }
    Some(DateTime::<Local>::from(m.modified().ok()?).timestamp_millis())
}

#[derive(Deserialize)]
struct Stamp<'a> {
    timestamp: &'a str,
}
fn read_tail(path: &Path) -> Option<i64> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let len = file.metadata().ok()?.len();
    let offset = len.saturating_sub(256 * 1024);
    let mut tail = vec![0; (len - offset) as usize];
    file.read_exact_at(&mut tail, offset).ok()?;
    tail.split(|b| *b == b'\n')
        .rev()
        .filter(|r| !r.is_empty())
        .take(6)
        .find_map(|line| {
            let raw = serde_json::from_slice::<Stamp<'_>>(line).ok()?.timestamp;
            DateTime::parse_from_rfc3339(raw)
                .map(|t| t.timestamp_millis())
                .ok()
                .or_else(|| millis(raw.parse().ok()?))
        })
}

/// Inspect at most the last 256 KiB per recent rollout. Decode timestamps only.
pub fn latest_codex_ms(home: &Path) -> Option<i64> {
    let root = home.join(".codex/sessions");
    let now = Local::now();
    WalkDir::new(&root)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.file_name().to_string_lossy().starts_with('.') {
                return false;
            }
            if e.depth() == 3 && e.file_type().is_dir() {
                let Ok(day) = e.path().strip_prefix(&root) else {
                    return false;
                };
                if let Ok(date) = NaiveDate::parse_from_str(&day.to_string_lossy(), "%Y/%m/%d") {
                    return (0..3).contains(&(now.date_naive() - date).num_days());
                }
            }
            true
        })
        .flatten()
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|v| v == "jsonl"))
        .filter_map(|e| read_tail(e.path()).or_else(|| modified(e.path())))
        .filter(|t| *t > 0 && *t <= now.timestamp_millis())
        .max()
}

fn opencode_db(db: &Path, now: i64) -> Option<i64> {
    if !db.is_file() {
        return None;
    }
    let cn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    cn.busy_timeout(Duration::from_millis(200)).ok()?;
    cn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .ok()?;
    [("session_v2","time_updated"),("session_message","time_created"),("message","time_created"),("session","time_updated")].into_iter().filter_map(|(table,col)|{
        let query=format!("SELECT MAX({col}) FROM {table} WHERE {col} BETWEEN 1 AND ?1 OR {col} BETWEEN 100000000001 AND ?2");
        millis(cn.query_row(&query,[now/1000,now],|row|row.get(0)).ok()?)
    }).max()
}

fn interactive_cli(rows: &str) -> bool {
    let mut processes = HashMap::new();
    for line in rows.lines() {
        let Some((pid, rest)) = line.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        let Some((parent, name)) = rest.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        let (Ok(pid), Ok(ppid)) = (pid.parse::<i32>(), parent.parse::<i32>()) else {
            continue;
        };
        processes.insert(pid, (ppid, name.trim()));
    }
    fn exe(name: &str) -> &str {
        name.rsplit('/').next().unwrap_or(name)
    }
    for (parent, name) in processes.values() {
        if !exe(name).eq_ignore_ascii_case("opencode")
            || name.to_ascii_lowercase().contains("opencode.app/")
        {
            continue;
        }
        let mut pid = *parent;
        for _ in 0..6 {
            let Some((next, ancestor)) = processes.get(&pid) else {
                break;
            };
            if [
                "Terminal",
                "iTerm2",
                "Warp",
                "Ghostty",
                "kitty",
                "WezTerm",
                "Alacritty",
                "Code",
            ]
            .iter()
            .any(|s| s.eq_ignore_ascii_case(exe(ancestor)))
            {
                return true;
            }
            if *next <= 1 {
                break;
            }
            pid = *next;
        }
    }
    false
}
fn recent_cli(now: i64) -> Option<i64> {
    static CACHE: Mutex<Option<(Instant, Option<i64>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().ok()?;
    if let Some((checked, found)) = *cache {
        if checked.elapsed() < Duration::from_secs(15) {
            return found;
        }
    }
    // comm intentionally excludes executable arguments and environment values.
    let active = Command::new("/bin/ps")
        .args(["-axo", "pid=,ppid=,comm="])
        .output()
        .ok()
        .is_some_and(|out| {
            out.status.success() && interactive_cli(&String::from_utf8_lossy(&out.stdout))
        });
    let found = active.then_some(now);
    *cache = Some((Instant::now(), found));
    found
}

pub fn latest_opencode_ms(home: &Path) -> Option<i64> {
    let now = Local::now().timestamp_millis();
    let actual = std::env::var_os("HOME").as_deref() == Some(home.as_os_str());
    let custom = |key: &str| {
        actual
            .then(|| std::env::var_os(key))
            .flatten()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let root = custom("XDG_DATA_HOME")
        .unwrap_or_else(|| home.join(".local/share"))
        .join("opencode");
    let db = custom("AGENT_QUOTA_OPENCODE_DB").unwrap_or_else(|| root.join("opencode.db"));
    opencode_db(&db, now)
        .or_else(|| {
            [
                root.join("log/opencode.log"),
                home.join("Library/Logs/OpenCode/main.log"),
            ]
            .iter()
            .filter_map(|p| modified(p))
            .filter(|t| (0..1_800_000).contains(&(now - *t)))
            .max()
        })
        .or_else(|| if actual { recent_cli(now) } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn terminal_detection_uses_executable_names() {
        let root="2 1 /System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal\n4 2 /bin/zsh\n";
        assert!(interactive_cli(&format!(
            "{root}28 4 /usr/local/bin/opencode"
        )));
        assert!(!interactive_cli(&format!(
            "{root}28 4 /Applications/OpenCode.app/Contents/MacOS/OpenCode"
        )));
        assert!(!interactive_cli(
            "2 1 /Applications/OpenCode\n4 2 /usr/local/bin/opencode"
        ));
        assert!(!interactive_cli(&format!(
            "{root}28 4 /usr/local/bin/opencode-worker"
        )));
    }
    #[test]
    fn match_exact_bundle() {
        assert_eq!(provider_for_bundle("com.openai.codex"), Some("codex"));
        assert_eq!(provider_for_bundle(crate::DOUBAO_BUNDLE), Some("doubao"));
        assert!(provider_for_bundle("com.openai.codex.other").is_none());
    }
    #[test]
    fn prefer_event_time_to_touched_file() {
        let home = tempdir().unwrap();
        let root = home.path().join(".codex/sessions");
        let stamp = Local::now() - chrono::TimeDelta::minutes(23);
        fs::create_dir_all(&root).unwrap();
        let file = root.join("fixture.jsonl");
        fs::write(
            file,
            format!(
                "{}\n{{\"timestamp\":\"{}\"}}\n{{\"timestamp\":",
                "x".repeat(300_000),
                stamp.to_rfc3339()
            ),
        )
        .unwrap();
        let stale = root.join("2001/01/01");
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("ignore.jsonl"), "{}").unwrap();
        assert_eq!(latest_codex_ms(home.path()), Some(stamp.timestamp_millis()));
    }
    #[test]
    fn only_known_database_activity_in_private_fixture() {
        let home = tempdir().unwrap();
        assert!(latest_opencode_ms(home.path()).is_none());
        let root = home.path().join(".local/share/opencode");
        fs::create_dir_all(&root).unwrap();
        let sql = Connection::open(root.join("opencode.db")).unwrap();
        sql.execute_batch(
            "CREATE TABLE session_message(time_created INTEGER);
            INSERT INTO session_message VALUES (1600000000),(9999999999999)",
        )
        .unwrap();
        assert_eq!(latest_opencode_ms(home.path()), Some(1600000000000));
        sql.execute_batch("CREATE TABLE session_v2(time_updated INTEGER); INSERT INTO session_v2 VALUES (1630000000123)").unwrap();
        assert_eq!(latest_opencode_ms(home.path()), Some(1630000000123));
    }
}
