use super::*;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use reqwest::{blocking::Client, redirect::Policy};
use std::{
    fs,
    io::Read,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const ENDPOINTS: [(&str, &str, &str); 7] = [
    (
        "claude",
        "Claude",
        "https://api.anthropic.com/api/oauth/usage",
    ),
    (
        "codex",
        "Codex",
        "https://chatgpt.com/backend-api/wham/usage",
    ),
    ("deepseek", "DeepSeek", "https://api.deepseek.com"),
    ("opencode", "OpenCode", "https://opencode.ai"),
    ("trae", "Trae", "https://www.trae.cn"),
    ("workbuddy", "WorkBuddy", "https://www.workbuddy.cn"),
    ("doubao", "豆包", "https://www.doubao.com"),
];
fn probe_with(request: impl Fn(&str) -> Result<u16, &'static str> + Sync) -> Value {
    thread::scope(|scope| {
        let request = &request;
        let handles=ENDPOINTS.into_iter().map(|(id,name,url)|scope.spawn(move||{
            let t=Instant::now();let result=request(url);
            let millis=result.is_ok().then(||t.elapsed().as_millis()as u64);
            json!({"id":id,"name":name,"url":url,"milliseconds":millis,"statusCode":result.ok(),"reachable":result.is_ok(),"error":result.err()})
        })).collect::<Vec<_>>();
        Value::Array(handles.into_iter().enumerate().map(|(i,h)|h.join().unwrap_or_else(|_|{
            let(id,name,url)=ENDPOINTS[i];
            json!({"id":id,"name":name,"url":url,"milliseconds":null,"statusCode":null,"reachable":false,"error":"测速失败"})
        })).collect())
    })
}
/// Only called by the explicit "测速" action. No account settings, authentication headers,
/// cookies, response bodies or redirected requests are involved.
pub fn probe_endpoints() -> Value {
    let client = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .timeout(Duration::from_secs(6))
        .build();
    probe_with(|url| {
        let client = client.as_ref().map_err(|_| "网络客户端不可用")?;
        client
            .head(url)
            .header("Cache-Control", "no-cache")
            .send()
            .map(|r| r.status().as_u16())
            .map_err(|e| {
                if e.is_timeout() {
                    "连接超时"
                } else {
                    "无法连接服务"
                }
            })
    })
}
fn parse_version(bytes: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(bytes).ok()?.lines().next()?.trim();
    // Keep only the version. Never show shell warnings, account names or path diagnostics.
    let part = line.split_ascii_whitespace().find(|part| {
        let v = part.trim_start_matches('v');
        v.len() <= 64
            && v.starts_with(|c: char| c.is_ascii_digit())
            && v.contains('.')
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    })?;
    Some(part.to_owned())
}
// An npm bin symlink can point at a full CLI runtime. For recognized packages,
// prefer its declared release version only when the entry point matches exactly.
fn npm_version(exe: &Path, name: &str) -> Option<String> {
    let package = match name {
        "claude" => "@anthropic-ai/claude-code",
        "codex" => "@openai/codex",
        "opencode" => "opencode-ai",
        _ => return None,
    };
    let target = fs::canonicalize(exe).ok()?;
    let suffix = Path::new("node_modules").join(package);
    let root = target.ancestors().take(5).find(|p| p.ends_with(&suffix))?;
    let path = root.join("package.json");
    const LIMIT: u64 = 64 * 1024;
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let data: Value = serde_json::from_slice(&bytes).ok()?;
    let entry = data["bin"][name].as_str()?;
    if data["name"] != package || root.join(entry) != target || Path::new(entry).is_absolute() {
        return None;
    }
    let v = data["version"].as_str()?;
    let mut parts = v.split('.');
    if parts.clone().count() != 3
        || !parts.all(|part| {
            !part.is_empty()
                && part.len() <= 10
                && part.bytes().all(|c| c.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        })
    {
        return None;
    }
    Some(v.to_owned())
}
fn version(home: &Path, name: &str) -> Option<String> {
    let dirs = [
        home.join(".local/bin"),
        home.join(".opencode/bin"),
        home.join(".volta/bin"),
        home.join(".nvm/current/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/opt/local/bin".into(),
        "/usr/bin".into(),
        "/bin".into(),
    ];
    let dir = dirs.iter().find(|d| {
        fs::metadata(d.join(name))
            .is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
    })?;
    let exe = dir.join(name);
    if let Some(value) = npm_version(&exe, name) {
        return Some(value);
    }
    let mut cmd = Command::new(exe);
    let mut child = cmd
        .env_clear()
        .env("HOME", home)
        .env("PATH", std::env::join_paths(&dirs).ok()?)
        .env("NO_COLOR", "1")
        .env("CI", "1")
        .arg("--version")
        .current_dir(home)
        .process_group(0)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            _ => {
                // SAFETY: process_group(0) creates a dedicated group with pid as pgid.
                // The child is still ours and hasn't been reaped on timeout.
                if child.id() > 1 {
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut stdout = child.stdout.take()?;
    // The command exited, but a surviving descendant could still hold a pipe writer.
    // Only drain bytes that are already available.
    use std::os::unix::io::AsRawFd;
    let mut avail: libc::c_int = 0;
    // SAFETY: stdout is a live file descriptor. FIONREAD writes exactly one int.
    if unsafe { libc::ioctl(stdout.as_raw_fd(), libc::FIONREAD, &mut avail) } != 0 || avail <= 0 {
        return None;
    }
    let mut buf = vec![0; avail.min(1024) as usize];
    let read = stdout.read(&mut buf).ok()?;
    parse_version(&buf[..read])
}
fn report(
    app: &str,
    mut copies: Vec<String>,
    config: &Path,
    exe: &str,
    versions: Vec<Value>,
    running: usize,
) -> Value {
    copies.retain(|p| p != app);
    copies.sort();
    copies.dedup();
    let summary = if copies.is_empty() {
        format!("运行中 {running} 个 · 未发现其他副本")
    } else {
        format!("运行中 {running} 个 · 其他副本 {} 份", copies.len())
    };
    let backups = config.parent().unwrap_or(Path::new(".")).join("backups");
    json!({"appPath":app,"duplicateApps":copies,"configPath":config.to_string_lossy(),"backupPath":backups.to_string_lossy(),
        "collectorPath":exe,"versions":versions,"running":running,"summary":summary})
}
pub fn inspect_install(home: &Path, config_path: &Path) -> Value {
    autoreleasepool(|_| {
        let app = bundle_path();
        let exe = NSBundle::mainBundle()
            .executablePath()
            .map(|p| p.to_string())
            .unwrap_or_default();
        let copies = NSWorkspace::sharedWorkspace()
            .URLsForApplicationsWithBundleIdentifier(&NSString::from_str(APP_ID))
            .iter()
            .filter_map(|u| u.path().map(|p| p.to_string()))
            .collect();
        let versions = ["codex", "claude", "opencode"]
            .iter()
            .filter_map(|name| Some(json!({"name":name,"version":version(home,name)?})))
            .collect();
        let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &NSString::from_str(APP_ID),
        )
        .len();
        report(&app, copies, config_path, &exe, versions, running)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_fixture_status_codes_are_not_login_tests() {
        let rows = probe_with(|url| {
            if url.contains("deepseek") {
                Err("连接超时")
            } else if url.contains("open") {
                Ok(403)
            } else {
                Ok(401)
            }
        });
        assert_eq!(rows.as_array().unwrap().len(), 7);
        assert_eq!(rows[0]["id"], "claude");
        assert_eq!(rows[0]["reachable"], true);
        assert_eq!(rows[0]["statusCode"], 401);
        assert!(rows[0]["milliseconds"].is_number());
        assert_eq!(rows[2]["reachable"], false);
        assert!(rows[2]["milliseconds"].is_null());
        assert_eq!(rows[3]["id"], "opencode");
        assert_eq!(rows[3]["statusCode"], 403);
    }
    #[test]
    fn npm_diagnostic_does_not_start_cli_to_read_matching_package_version() {
        use std::os::unix::fs::symlink;
        let home = tempfile::tempdir().unwrap();
        let local = home.path().join(".local");
        let pkg = local.join("lib/node_modules/@anthropic-ai/claude-code");
        let target = pkg.join("bin/claude.exe");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::create_dir_all(local.join("bin")).unwrap();
        fs::write(&target, b"#!/bin/sh\ntouch ran\necho '0.1.0'\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
        symlink(&target, local.join("bin/claude")).unwrap();
        let manifest = pkg.join("package.json");
        let valid = json!({"name":"@anthropic-ai/claude-code","bin":{"claude":"./bin/claude.exe"},"version":"2.1.160"});
        fs::write(&manifest, valid.to_string()).unwrap();
        assert_eq!(version(home.path(), "claude").as_deref(), Some("2.1.160"));
        assert!(!home.path().join("ran").exists());
        // Wrong command, unsafe paths, different package, bad version and oversized input
        // must all fall through to the existing bounded executable check.
        for (key, bad) in [
            ("bin", json!({"claude":"bin/other"})),
            ("bin", json!({"claude":"../bin/claude.exe"})),
            ("name", json!("other-cli")),
            ("version", json!("2.0.1 extra")),
            ("version", json!("1.2.x")),
            ("version", json!("1.2.3.4")),
            ("padding", json!("x".repeat(65536))),
        ] {
            let mut v = valid.clone();
            v[key] = bad;
            fs::write(&manifest, v.to_string()).unwrap();
            assert_eq!(version(home.path(), "claude").as_deref(), Some("0.1.0"));
        }
        assert!(home.path().join("ran").exists());
    }

    #[test]
    fn version_uses_direct_executable_no_shell_profile() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".local/bin");
        fs::create_dir_all(&dir).unwrap();
        let cmd = dir.join("aqb-mock-version");
        fs::write(
            &cmd,
            b"#!/bin/sh\n[ \"$1\" = --version ] || exit 1\necho fixture 1.2.3\n",
        )
        .unwrap();
        fs::set_permissions(&cmd, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            version(home.path(), "aqb-mock-version").as_deref(),
            Some("1.2.3")
        );
    }
    #[test]
    fn only_versions_and_distinct_installations() {
        assert_eq!(
            parse_version(b"codex-cli 1.2.3\nsynthetic warning").as_deref(),
            Some("1.2.3")
        );
        assert!(parse_version(b"error: private details").is_none());
        let r = report(
            "/A",
            vec!["/A".into(), "/B".into(), "/B".into()],
            Path::new("/fixture/config.json"),
            "binary",
            vec![json!({"name":"codex","version":"1.2.3"})],
            1,
        );
        assert_eq!(r["summary"], "运行中 1 个 · 其他副本 1 份");
        assert_eq!(r["versions"][0]["version"], "1.2.3");
        assert_eq!(r["backupPath"], "/fixture/backups");
    }
}
