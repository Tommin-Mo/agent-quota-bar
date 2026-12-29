use std::{
    env,
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn parse(bytes: &[u8]) -> Result<u64, &'static str> {
    let s = std::str::from_utf8(bytes).unwrap_or("").trim();
    match s {
        "permission" => Err("未授权屏幕录制，请检查系统设置"),
        "notRunning" => Err("请打开豆包客户端"),
        "notVisible" => Err("请展开豆包侧栏的可用额度"),
        _ if s.bytes().all(|c| c.is_ascii_digit()) => s
            .parse::<u64>()
            .ok()
            .filter(|v| *v <= 9_007_199_254_740_991)
            .ok_or("无法确认豆包额度"),
        _ => Err("暂时无法读取豆包额度"),
    }
}

/// The child prints a single small status. A hung child is killed and reaped.
/// No screenshot, account credentials or data paths cross this boundary.
fn run(cmd: &mut Command, limit: Duration) -> Result<u64, &'static str> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "无法启动豆包额度读取")?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err("读取豆包额度失败"),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(35)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("读取豆包额度超时");
            }
        }
    }
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .ok_or("读取豆包额度失败")?
        .take(129)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取豆包额度失败")?;
    if bytes.len() > 128 {
        return Err("无法确认豆包额度");
    }
    parse(&bytes)
}
pub(super) fn read() -> Result<u64, &'static str> {
    if !aqb_local_mac::screen_access() {
        return Err("未授权屏幕录制，请检查系统设置");
    }
    let exe = env::current_exe().map_err(|_| "找不到当前应用")?;
    let mut cmd = Command::new(exe);
    cmd.arg("--read-doubao-quota").env_clear();
    for name in ["HOME", "USER", "TMPDIR", "LANG", "PATH"] {
        if let Some(value) = env::var_os(name) {
            cmd.env(name, value);
        }
    }
    run(&mut cmd, Duration::from_secs(120))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_child_and_status() {
        assert_eq!(
            run(Command::new("/bin/echo").arg("123"), Duration::from_secs(1)),
            Ok(123)
        );
        for input in [
            "",
            "01.0",
            "-2",
            "1\n2",
            "permission",
            "notVisible",
            "9007199254740992",
        ] {
            assert!(parse(input.as_bytes()).is_err())
        }
        assert!(run(
            Command::new("/bin/sleep").arg("3"),
            Duration::from_millis(1)
        )
        .is_err());
    }
}
