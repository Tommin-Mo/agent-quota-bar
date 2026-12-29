//! Narrow bridge to the pre-existing personal desktop-client integration.
//! Only enabled for the signed production application. Nothing here reads
//! databases, login files, browser cookies or secrets. Both sides speak quota JSON.
use crate::{list, metrics, now, string, Error, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::Read,
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};
static CLIENT: OnceLock<Client> = OnceLock::new();
struct Client {
    command: PathBuf,
    adapter: PathBuf,
    home: PathBuf,
    installed: bool,
}

const UNAVAILABLE: Error = Error::Missing("本机客户端接入不可用，请检查 Node.js 或更换连接方式");
const INVALID: Error = Error::Invalid("无法确认本机客户端读数，请检查登录状态");
const IDS: [&str; 2] = ["trae", "workbuddy"];

/// Called only for a production bundle, after checking the declared bundle
/// identifier and flavor. No PATH or environment-variable adapter overrides.
pub fn enable(home: &Path, installed: bool) {
    let Some(exe) = std::env::current_exe().ok() else {
        return;
    };
    if !exe.ends_with("Contents/MacOS/AgentQuotaBar") {
        return;
    }
    let Some(contents) = exe.parent().and_then(Path::parent) else {
        return;
    };
    let adapter = contents.join("Resources/ClientCompatibility/collector.js");
    if !adapter.symlink_metadata().is_ok_and(|s| s.is_file()) {
        return;
    }
    let Some(command) = ["/opt/homebrew/bin/node", "/usr/local/bin/node"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
    else {
        return;
    };
    let _ = CLIENT.set(Client {
        command,
        adapter,
        home: home.into(),
        installed,
    });
}
/// The companion receives a disposable preferences file with exactly the
/// two public mode selectors. Never pass the app's config or browser profile.
fn preferences(cfg: &Value) -> Result<Value> {
    let edition = match string(&cfg["providers"]["trae"]["edition"]) {
        "" => "cn",
        v @ ("cn" | "solo" | "sg" | "solo-sg") => v,
        _ => return Err(INVALID),
    };
    Ok(json!({"serviceStatusEnabled":false,"providers":{
        "trae":{"enabled":true,"edition":edition},
        "workbuddy":{"enabled":true,"autoCookie":false}
    }}))
}
fn selected(cfg: &Value, filter: &[String]) -> Vec<&'static str> {
    IDS.into_iter()
        .filter(|id| {
            let p = &cfg["providers"][*id];
            (filter.is_empty() || filter.iter().any(|f| f == *id))
                && p.get("enabled").is_none_or(|v| v == true)
                && aqb_services::installed_client(id, p)
        })
        .collect()
}
fn terminate(child: &mut Child) {
    if child.try_wait().is_ok_and(|s| s.is_none()) {
        // SAFETY: process_group(0) makes this unreaped child the leader
        // of its own group. This cannot address the GUI or another client.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.wait();
    }
}

// For a bounded, single message between the two shipped adapters. Only a
// successful, reaped producer can hand its anonymous pipe to the consumer.
// The app never reads, decodes, caches or logs the payload.
fn completed_pipe(cmd: &mut Command, until: Instant) -> Option<Stdio> {
    if Instant::now() >= until {
        return None;
    }
    let mut child = cmd.spawn().ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return child.stdout.take().map(Stdio::from),
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(8)),
            _ => {
                terminate(&mut child);
                return None;
            }
        }
    }
}

// None is the existing sampler's explicit yield *before* any provider I/O.
// It is valid at most once and only for ordinary installed GUI sampling.
fn output(mut child: Child, until: Instant, allow_defer: bool) -> Result<Option<Value>> {
    let mut bytes = Vec::with_capacity(2048);
    let result = (|| {
        let mut stdout = child.stdout.take().ok_or(INVALID)?;
        let mut fd = libc::pollfd {
            fd: stdout.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let mut buf = [0_u8; 8192];
        loop {
            let left = until.saturating_duration_since(Instant::now()).as_millis();
            if left == 0 {
                return Err(Error::Timeout);
            }
            // SAFETY: stdout owns the descriptor, fd is one complete pollfd.
            let n = unsafe { libc::poll(&mut fd, 1, left as i32) };
            if n == 0 {
                return Err(Error::Timeout);
            }
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(INVALID);
            }
            let n = stdout.read(&mut buf).map_err(|_| INVALID)?;
            if n == 0 {
                break;
            }
            if bytes.len() + n > 128 * 1024 {
                return Err(INVALID);
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        loop {
            if let Some(status) = child.try_wait().map_err(|_| INVALID)? {
                if allow_defer && status.code() == Some(75) && bytes.is_empty() {
                    return Ok(None);
                }
                if !status.success() {
                    return Err(INVALID);
                }
                break;
            }
            if Instant::now() >= until {
                return Err(Error::Timeout);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let data: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if data["schema"] != 1 {
            return Err(INVALID);
        }
        Ok(Some(data))
    })();
    if result.is_err() {
        terminate(&mut child);
    }
    result
}
fn sampler_input(client: &Client, scratch: &Path, until: Instant) -> Option<Stdio> {
    let helper = client.adapter.parent()?.join("workbuddy-key");
    if !helper.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return None;
    }
    let executable = [Path::new("/"), &client.home]
        .into_iter()
        .map(|root| root.join("Applications/WorkBuddy.app/Contents/MacOS/Electron"))
        .find(|p| p.is_file())?;
    // Keep the original app's bundled, opt-in compatibility entry point
    // and environment. No user-supplied path, arguments or command override.
    let mut cmd = Command::new(executable);
    cmd.arg(helper)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_clear()
        .env("HOME", &client.home)
        .env("TMPDIR", std::env::temp_dir())
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("MallocSpaceEfficient", "1")
        .env("ELECTRON_RUN_AS_NODE", "1")
        .process_group(0)
        .current_dir(scratch);
    completed_pipe(
        &mut cmd,
        until.min(Instant::now() + Duration::from_secs(15)),
    )
}
fn invoke(cfg: &Value, ids: &[&str], claim: Option<&dyn Fn(&str) -> bool>) -> Result<Value> {
    if ids.is_empty()
        || ids.iter().any(|id| {
            !IDS.contains(id)
                || !aqb_services::installed_client(id, &cfg["providers"][*id])
                || cfg["providers"][*id]["enabled"] == false
        })
    {
        return Err(INVALID);
    }
    let client = CLIENT.get().ok_or(UNAVAILABLE)?;
    let scratch = tempfile::Builder::new()
        .prefix("aqb-client-")
        .tempdir()
        .map_err(|_| UNAVAILABLE)?;
    let selector = scratch.path().join("config.json");
    fs::write(&selector, preferences(cfg)?.to_string()).map_err(|_| UNAVAILABLE)?;
    let mut cmd = Command::new(&client.command);
    cmd.arg(&client.adapter)
        .arg(format!("--only={}", ids.join(",")))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .current_dir(scratch.path())
        .env_clear()
        .env(
            "PATH",
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin",
        )
        .env("AGENT_QUOTA_CONFIG", &selector)
        .env("HOME", &client.home)
        .env("TMPDIR", std::env::temp_dir());
    if let Some(guard) = claim {
        if ids.len() != 1 || !client.installed || !guard(ids[0]) {
            return Err(INVALID);
        }
        // The Rust scheduler has durably reserved this one provider. Never
        // give the companion --write-config or a Doubao selector.
        cmd.arg("--checkin");
    } else {
        // The sampler removes both variables before launching any client.
        cmd.env("MallocSpaceEfficient", "1")
            .env("AQB_SAMPLER_ALLOCATOR", "1");
    }
    let stage = client.installed && claim.is_none() && ids.contains(&"workbuddy");
    if stage {
        cmd.arg("--defer-workbuddy");
    }
    let until = Instant::now() + Duration::from_secs(36);
    if let Some(value) = output(cmd.spawn().map_err(|_| UNAVAILABLE)?, until, stage)? {
        return Ok(value);
    }
    // Resume with a closed input if the helper is unavailable so the other
    // service in this same batch can still respond. Never retry the helper.
    let input = sampler_input(client, scratch.path(), until).unwrap_or_else(Stdio::null);
    if Instant::now() >= until {
        return Err(Error::Timeout);
    }
    cmd.arg("--resume-workbuddy").stdin(input);
    output(cmd.spawn().map_err(|_| UNAVAILABLE)?, until, false)?.ok_or(INVALID)
}
fn unique<'a>(data: &'a Value, key: &str, id: &str) -> Result<&'a Value> {
    let mut found = list(data).iter().filter(|r| r[key] == id);
    let item = found.next().ok_or(INVALID)?;
    if found.next().is_some() {
        return Err(INVALID);
    }
    Ok(item)
}
fn reading(data: &Value, id: &str) -> Result<Value> {
    let row = unique(&data["providers"], "id", id)?;
    let status = match string(&row["status"]) {
        x @ ("ok" | "warn") => x,
        "unconfigured" => return Err(Error::Missing("请先登录本机客户端，或在账户管理中添加账户")),
        _ => return Err(INVALID),
    };
    let mut meters = Vec::new();
    for m in list(&row["metrics"]).iter().take(16) {
        let numeric = match string(&m["kind"]) {
            "credit" => m["value"].as_f64().is_some(),
            "percent" => m["remainingPercent"]
                .as_f64()
                .is_some_and(|v| (0.0..=100.).contains(&v)),
            "text" => m["value"].is_string(),
            _ => false,
        };
        if !numeric {
            return Err(INVALID);
        }
        let mut meter = json!({});
        for key in [
            "kind",
            "label",
            "value",
            "currency",
            "headlineValue",
            "detail",
            "remainingPercent",
            "usedPercent",
            "windowSeconds",
            "resetAt",
        ] {
            if let Some(v) = m
                .get(key)
                .filter(|v| v.is_number() || v.as_str().is_some_and(|s| s.len() < 512))
            {
                meter[key] = v.clone();
            }
        }
        meters.push(meter);
    }
    if meters.is_empty() {
        return Err(INVALID);
    }
    let mut out = metrics::base(id, status, meters, string(&row["detail"]));
    for key in [
        "account",
        "headline",
        "consumed",
        "plan",
        "expiresAt",
        "sampledAt",
    ] {
        if let Some(v) = row
            .get(key)
            .filter(|v| v.is_number() || v.as_str().is_some_and(|s| s.len() < 512))
        {
            out[key] = v.clone();
        }
    }
    if out["sampledAt"].is_null() {
        out["sampledAt"] = json!(now());
    }
    Ok(out)
}
pub(crate) fn snapshot(cfg: &Value, filter: &[String]) -> Option<Result<Value>> {
    let ids = selected(cfg, filter);
    if ids.is_empty() {
        return None;
    }
    Some(invoke(cfg, &ids, None))
}
pub(crate) fn row(batch: &Result<Value>, id: &str) -> Result<Value> {
    match batch {
        Ok(data) => reading(data, id),
        Err(e) => Err(*e),
    }
}
fn report(data: &Value, id: &str) -> Result<Value> {
    let r = unique(&data["results"], "provider", id)?;
    let (status, msg) = match string(&r["status"]) {
        "ok" => ("ok", "已签到"),
        "already" => ("already", "今日已签到"),
        "inactive" => ("inactive", "当前未开放签到"),
        _ => return Err(Error::Invalid("未确认到账，请在官方客户端核对")),
    };
    let mut result = json!({"provider":id,"status":status,"message":msg});
    for k in ["points", "streak"] {
        if r[k].as_f64().is_some_and(|v| v >= 0.) {
            result[k] = r[k].clone();
        }
    }
    Ok(result)
}
pub(crate) fn checkin(config: &Value, id: &str, guard: &dyn Fn(&str) -> bool) -> Result<Value> {
    let v = invoke(config, &[id], Some(guard))?;
    report(&v, id)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_clients_only_and_no_forwarded_preferences() {
        let cfg = json!({"providers":{"workbuddy":{"clientMode":"installed","autoCookie":true},"trae":{"clientMode":"installed","edition":"solo"},"codex":{"clientMode":"installed"}},"proxy":"do-not-export"});
        assert_eq!(selected(&cfg, &[]), ["trae", "workbuddy"]);
        assert_eq!(selected(&cfg, &["workbuddy".to_owned()]), ["workbuddy"]);
        assert!(selected(&cfg, &["codex".to_owned()]).is_empty());
        let p = preferences(&cfg).unwrap();
        assert_eq!(p["providers"]["workbuddy"]["autoCookie"], false);
        assert!(!p.to_string().contains("do-not-export"));
        assert!(invoke(&cfg, &["doubao"], None).is_err());
    }
    #[test]
    fn a_stage_boundary_is_not_a_failed_refresh_or_a_retry() {
        let run = |script: &str, allowed: bool| {
            let child = Command::new("/bin/sh")
                .args(["-c", script])
                .process_group(0)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            output(child, Instant::now() + Duration::from_secs(2), allowed)
        };
        assert!(matches!(run("exit 75", true), Ok(None)));
        assert!(run("exit 75", false).is_err());
        assert!(run("echo 0; exit 75", true).is_err());
        assert!(run("exit 1", true).is_err());
        assert!(run("echo invalid", true).is_err());
        assert!(matches!(run(r#"echo '{"schema":1}'"#, true), Ok(Some(_))));
    }
    #[test]
    fn a_slow_stage_cannot_block_or_publish_a_partial_reply() {
        for script in ["sleep 5", "echo ok; exit 1", "/usr/bin/yes 0"] {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", script])
                .process_group(0)
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let start = Instant::now();
            assert!(completed_pipe(&mut cmd, start + Duration::from_millis(160)).is_none());
            assert!(start.elapsed() < Duration::from_secs(2));
        }
        let mut cmd = Command::new("/bin/echo");
        cmd.arg("fixture").process_group(0).stdout(Stdio::piped());
        let input = completed_pipe(&mut cmd, Instant::now() + Duration::from_secs(1)).unwrap();
        let r = Command::new("/usr/bin/wc")
            .arg("-c")
            .stdin(input)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&r.stdout).trim(), "8");
    }
    #[test]
    fn result_integrity() {
        let metric = json!({"kind":"credit","label":"积分","value":21.05,"unexpected":"private"});
        let r = json!({"id":"workbuddy","status":"ok","account":"local","metrics":[metric],"secret":"private"});
        let data = json!({"providers":[r]});
        let row = reading(&data, "workbuddy").unwrap();
        assert_eq!(row["metrics"][0]["value"], 21.05);
        assert!(!row.to_string().contains("private"));
        assert!(reading(&json!({"providers":[r,r]}), "workbuddy").is_err());
        assert!(reading(&data, "trae").is_err());
        assert!(reading(&json!({"providers":[{"id":"trae","status":"ok","metrics":[{"kind":"credit","value":"unknown"}]}]}),"trae").is_err());
        let mut report_data =
            json!({"results":[{"provider":"trae","status":"already","message":"private"}]});
        assert!(report(&report_data, "workbuddy").is_err());
        assert!(!report(&report_data, "trae")
            .unwrap()
            .to_string()
            .contains("private"));
        report_data["results"][0]["status"] = json!("pending");
        assert!(report(&report_data, "trae").is_err());
    }
}
