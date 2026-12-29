use super::{list, string, Value};
use chrono::{DateTime, Datelike, Local};
use std::{env, path::Path, process::Command};

const APP: &str = "/Applications/AgentQuotaBar.app";

fn can_open(exe: &Path, isolated: bool, verify: impl FnOnce() -> bool) -> bool {
    !isolated && exe == Path::new(APP).join("Contents/MacOS/AgentQuotaBar") && verify()
}

fn installed_here() -> bool {
    // The entry point has already checked the production bundle ID and flavor.
    // A fallback CLI in dist must never launch a different app at this path.
    let isolated =
        env::var_os("AGENT_QUOTA_CONFIG").is_some() || env::var_os("AQB_OUTPUT_DIR").is_some();
    env::current_exe().is_ok_and(|exe| {
        can_open(&exe, isolated, || {
            exe.canonicalize().is_ok_and(|path| path == exe)
                && Command::new("/usr/bin/codesign")
                    .args(["--verify", "--strict", "--deep", APP])
                    .output()
                    .is_ok_and(|output| output.status.success())
        })
    })
}

// A feed name is text only. In SwiftBar a newline starts a menu item,
// and a vertical bar starts executable attributes.
fn label(v: &Value) -> String {
    let text = string(v)
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
        .map(|c| if c == '|' { '｜' } else { c })
        .take(120)
        .collect::<String>();
    text.trim_start_matches(['-', ' ']).to_owned()
}

pub(super) fn render(v: Option<Value>) -> String {
    menu(v, installed_here())
}

fn stale(row: &Value) -> bool {
    row["stale"] == true || row["refreshFailed"] == true
}

fn menu(v: Option<Value>, installed: bool) -> String {
    let data = v.as_ref().unwrap_or(&Value::Null);
    let providers = list(&data["providers"]);
    let leaders = providers
        .iter()
        .filter_map(|r| {
            let p = &r["presentation"];
            Some((p["tier"].as_i64()?, p["score"].as_f64()?, r))
        })
        .collect::<Vec<_>>();
    let best = leaders
        .iter()
        .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut menu = match best {
        None if v.is_none() => "额度读取失败".to_owned(),
        None if providers.is_empty() => "没有启用的服务".to_owned(),
        None => "暂无可比较额度".into(),
        Some((3, _, _)) if providers.iter().any(|r| stale(r) || r["status"] == "error") => {
            "额度待更新".into()
        }
        Some((3, _, _)) => "额度未触发警戒".into(),
        Some((tier, score, row)) => {
            let tied = leaders
                .iter()
                .filter(|(t, s, _)| t == tier && s == score)
                .count();
            if tied > 1 {
                format!(
                    "{tied} 家{}",
                    if *tier == 0 {
                        "已耗尽"
                    } else {
                        "并列紧张"
                    }
                )
            } else {
                format!(
                    "{} {}",
                    label(&row["name"]),
                    label(&row["presentation"]["risk"])
                )
            }
        }
    };
    if best.is_some_and(|(tier, score, _)| {
        *tier < 3
            && leaders
                .iter()
                .any(|(t, s, r)| t == tier && s == score && stale(r))
    }) {
        menu.push_str(" · 缓存");
    }
    menu.push_str("\n---");
    let today = Local::now().date_naive();
    for row in providers {
        let value = label(&row["presentation"]["primary"]);
        menu.push_str(&format!(
            "\n{}  {}",
            label(&row["name"]),
            if value.is_empty() {
                match string(&row["status"]) {
                    "error" => "获取失败",
                    "unconfigured" => "未配置",
                    _ => "暂无额度数据",
                }
            } else {
                &value
            }
        ));
        if stale(row) {
            let reason = if row["refreshFailed"] == true {
                "刷新失败 · 缓存"
            } else {
                "缓存"
            };
            let when = DateTime::parse_from_rfc3339(string(&row["sampledAt"]))
                .map(|t| {
                    let local = t.with_timezone(&Local);
                    let format = if local.date_naive() == today {
                        "%H:%M"
                    } else if local.year() == today.year() {
                        "%-m/%-d %H:%M"
                    } else {
                        "%Y/%-m/%-d %H:%M"
                    };
                    local.format(format).to_string()
                })
                .unwrap_or_else(|_| "时间未知".into());
            menu.push_str(&format!(" · {reason} {when}"));
        }
    }
    menu.push_str("\n---\n立即刷新 | refresh=true");
    if installed {
        menu.push_str("\n打开 AgentQuotaBar | bash=/usr/bin/open param1=");
        menu.push_str(APP);
    }
    menu
}

#[test]
fn open_action_requires_the_verified_active_installation() {
    let exe = Path::new(APP).join("Contents/MacOS/AgentQuotaBar");
    assert!(!can_open(
        Path::new("dist/rust/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar"),
        false,
        || panic!()
    ));
    assert!(!can_open(&exe, true, || panic!()));
    assert!(!can_open(&exe, false, || false));
    let active = can_open(&exe, false, || true);
    assert!(
        menu(None, active).ends_with("bash=/usr/bin/open param1=/Applications/AgentQuotaBar.app")
    );
    assert!(!menu(None, false).contains("bash="));
}
