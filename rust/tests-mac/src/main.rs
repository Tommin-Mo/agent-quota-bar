//! Test driver for RustQA or the explicitly selected signed production build. No launch or process discovery.
mod ax;
mod installed;
mod memory;
mod policy;
use ax::App;
use memory::{Target, Trace};
use std::{
    env,
    process::ExitCode,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, &'static str>;

const USAGE:&str="aqb-qa [--installed-readonly] <pid> dump | menu | item <status-menu-label> | press <label> | prefix <unique-prefix> | close <window> | wait <window> | sample <seconds> [interval-ms] | cycle <count> <open-label-or-menu> <window> [dwell-ms] [idle-ms]";
#[derive(Debug, PartialEq)]
enum Command<'a> {
    Dump,
    Menu,
    Item(&'a str),
    Press(&'a str, bool),
    Close(&'a str),
    Wait(&'a str),
    Sample(u64, u64),
    Cycle(u32, &'a str, &'a str, u64, u64),
}
fn number(raw: &str, lo: u64, hi: u64) -> Result<u64> {
    raw.parse()
        .ok()
        .filter(|x| (lo..=hi).contains(x))
        .ok_or("invalid numeric argument")
}
fn value(args: &[String], i: usize, default: u64, lo: u64, hi: u64) -> Result<u64> {
    args.get(i).map_or(Ok(default), |s| number(s, lo, hi))
}
fn parse(args: &[String]) -> Result<(i32, Command<'_>)> {
    let [pid, verb, rest @ ..] = args else {
        return Err(USAGE);
    };
    let pid = number(pid, 2, i32::MAX as u64)? as i32;
    let action = match (verb.as_str(), rest) {
        ("dump", []) => Command::Dump,
        ("menu", []) => Command::Menu,
        ("item", [s]) if policy::status_item(s).is_some() => Command::Item(s),
        ("press" | "prefix", [s]) if !s.trim().is_empty() => Command::Press(s, verb == "prefix"),
        ("close", [s]) if policy::valid_window(s) => Command::Close(s),
        ("wait", [s]) if policy::valid_window(s) => Command::Wait(s),
        ("sample", [secs, tail @ ..]) if tail.len() <= 1 => {
            Command::Sample(number(secs, 1, 300)?, value(tail, 0, 20, 10, 1000)?)
        }
        ("cycle", [n, open, title, tail @ ..])
            if tail.len() <= 2 && policy::valid_window(title) && !open.trim().is_empty() =>
        {
            if (open == "menu") != (title == policy::QUOTA) {
                return Err("use menu only with 额度概览");
            }
            Command::Cycle(
                number(n, 1, 50)? as u32,
                open,
                title,
                value(tail, 0, 350, 200, 5000)?,
                value(tail, 1, 1400, 200, 60000)?,
            )
        }
        _ => return Err(USAGE),
    };
    Ok((pid, action))
}
fn millis(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}
fn cycle(
    app: &App,
    trace: Trace,
    n: u32,
    open: &str,
    title: &str,
    dwell: u64,
    idle: u64,
) -> Result<()> {
    let iteration = AtomicU32::new(0);
    let (send, stop) = mpsc::channel::<()>();
    thread::scope(|scope| {
        let iteration = &iteration;
        let sampler = scope.spawn(move || -> Result<()> {
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                stop.recv_timeout(Duration::from_millis(20))
            {
                trace.point(iteration.load(Ordering::Relaxed), "sample")?;
            }
            Ok(())
        });
        let run = (|| -> Result<()> {
            trace.point(0, "baseline")?;
            let mut opens = Vec::new();
            for i in 1..=n {
                iteration.store(i, Ordering::Relaxed);
                if app.present(title)? {
                    return Err("requested window is already open; close it first");
                }
                // For Settings and History measure the button-to-window path separately
                // from opening the host panel. Never dismiss unrelated windows.
                if matches!(open, "设置" | "用量历史") && !app.present(policy::QUOTA)? {
                    trace.point(i, "host_open")?;
                    app.toggle_quota(false)?;
                    app.wait(policy::QUOTA, true)?;
                    thread::sleep(Duration::from_millis(220));
                }
                trace.point(i, "open_begin")?;
                let start = if open == "menu" {
                    app.toggle_quota(false)?
                } else {
                    app.press(open, false)?
                };
                let press_ms = millis(start);
                app.wait(title, true)?;
                let ms = millis(start);
                let window_ms = (ms - press_ms).max(0.);
                opens.push(ms);
                trace.point(i, "visible")?;
                thread::sleep(Duration::from_millis(dwell));
                if !app.present(title)? {
                    return Err("window disappeared before close");
                }
                trace.point(i, "settled")?;
                let start = app.close(title)?;
                app.wait(title, false)?;
                let closed = millis(start);
                trace.point(i, "closed")?;
                thread::sleep(Duration::from_millis(idle));
                trace.point(i, "idle")?;
                eprintln!("iteration={i} ax_open_ms={ms:.2} ax_close_ms={closed:.2} ax_press_ms={press_ms:.2} ax_wait_ms={window_ms:.2}");
            }
            if let [first, tail @ ..] = opens.as_mut_slice() {
                eprintln!("first_open_ms={first:.2}");
                if !tail.is_empty() {
                    tail.sort_by(f64::total_cmp);
                    let pct = |p: usize| tail[(tail.len() * p).div_ceil(100) - 1];
                    eprintln!(
                        "repeat_open_p50_ms={:.2} repeat_open_p95_ms={:.2}",
                        pct(50),
                        pct(95)
                    );
                }
            }
            Ok(())
        })();
        drop(send);
        let sampling = sampler.join().map_err(|_| "sampling thread failed")?;
        run.and(sampling)
    })
}
fn request(args: &[String]) -> Result<(bool, i32, Command<'_>)> {
    let production = args
        .first()
        .is_some_and(|arg| arg == "--installed-readonly");
    let (pid, cmd) = parse(&args[usize::from(production)..])?;
    if production {
        match &cmd {
            Command::Press(_, true) => return Err("use the full read-only label"),
            Command::Press(s, false) if !policy::readonly_any(s) => {
                return Err("not a read-only action")
            }
            Command::Cycle(_, open, title, ..) if !policy::readonly_cycle(open, title) => {
                return Err("not a read-only cycle")
            }
            Command::Item(s) if !policy::readonly_menu(s) => {
                return Err("not a read-only status item")
            }
            Command::Close(s) | Command::Wait(s) if !policy::readonly_window(s) => {
                return Err("not a read-only window")
            }
            _ => {}
        }
    }
    Ok((production, pid, cmd))
}
fn execute(args: &[String]) -> Result<()> {
    let (production, pid, cmd) = request(args)?;
    let target = Target::connect(pid, production)?;
    if let Command::Sample(secs, interval) = cmd {
        return Trace::begin(target).sample(secs, interval);
    }
    let app = App::connect(target)?;
    match cmd {
        Command::Sample(..) => unreachable!(),
        Command::Dump => app.dump(),
        Command::Menu => app.menu().map(|_| ()),
        Command::Item(label) => app.menu_item(label),
        Command::Press(label, prefix) => app.press(label, prefix).map(|_| ()),
        Command::Close(title) => {
            app.close(title)?;
            app.wait(title, false)
        }
        Command::Wait(title) => app.wait(title, true),
        Command::Cycle(n, open, title, dwell, idle) => {
            cycle(&app, Trace::begin(target), n, open, title, dwell, idle)
        }
    }
}
fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    match execute(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_bad_arguments_before_any_os_access() {
        for s in [
            "",
            "dump",
            "0 menu",
            "1 sample 1",
            "-1 dump",
            "4999999999 dump",
            "52 close Generic",
            "42 item 立即签到",
            "42 cycle 0 menu 额度概览",
            "42 cycle 1 menu 用量历史",
            "42 cycle 51 menu 额度概览",
            "42 sample 0",
            "42 sample 10 1",
            "42 dump extra",
            "42 activate",
        ] {
            let args = s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
            assert!(parse(&args).is_err())
        }
        let args = ["42", "cycle", "4", "menu", "额度概览"].map(String::from);
        assert_eq!(
            parse(&args),
            Ok((42, Command::Cycle(4, "menu", "额度概览", 350, 1400)))
        );
        let args = ["42", "cycle", "2", "设置", "Agent 额度设置", "500", "3500"].map(String::from);
        assert_eq!(
            parse(&args),
            Ok((42, Command::Cycle(2, "设置", "Agent 额度设置", 500, 3500)))
        );
    }

    #[test]
    fn installed_mode_explicit_and_strictly_scoped() {
        let ok = |args: &[&str]| {
            let args = args.iter().copied().map(String::from).collect::<Vec<_>>();
            request(&args).is_ok_and(|(mode, _, _)| mode)
        };
        assert!(!ok(&["42", "menu"]));
        assert!(!ok(&["42", "--installed-readonly", "menu"]));
        assert!(!ok(&["--installed-readonly", "1", "menu"]));
        let prod = |cmd: &[&str]| ok(&[&["--installed-readonly", "42"][..], cmd].concat());
        for label in [
            "设置",
            "用量历史",
            "今天",
            "前一天",
            "2026-12-27",
            "明细",
            "Codex 当日消耗",
            "服务与账户",
            "Claude 账户管理",
            "豆包 配置",
            "刷新额度",
        ] {
            assert!(prod(&["press", label]));
        }
        for label in [
            "自动签到",
            "签到",
            "切换明暗",
            "编辑",
            "添加账户",
            "配置",
            "打开目录",
            "连接 Codex",
            "立即签到",
            "账户管理",
            "豆包读取权限",
            "移除登录凭据",
            "刷新当前服务",
            "2026-02-29",
            "确认移除",
            "测速",
            "取消",
            "保存",
            "连接方式 令牌",
            "浅色",
            "设置 fixture-private-row",
        ] {
            assert!(!prod(&["press", label]));
        }
        assert!(!prod(&["item", "自动签到"]));
        assert!(!prod(&["prefix", "设置"]));
        assert!(!prod(&["cycle", "3", "刷新额度", "用量历史"]));
        assert!(!prod(&["cycle", "3", "编辑", "账户管理"]));
        assert!(prod(&["cycle", "3", "menu", "额度概览", "350", "60000"]));
        assert!(!prod(&["cycle", "3", "menu", "额度概览", "350", "60001"]));
        assert!(prod(&["sample", "60", "100"]));
        assert!(!policy::readonly_button("账户管理", "刷新额度"));
        assert!(!policy::readonly_button("Agent 额度设置", "今天"));
    }
}
