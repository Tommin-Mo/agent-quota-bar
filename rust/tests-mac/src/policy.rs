//! Return only known, safe words. Never forward arbitrary AX strings to stdout.
pub const BUNDLE: &str = "com.tommin.agentquotabar.rustqa";
pub const STATUS: &str = "AgentQuotaBar 原生预览";
pub const QUOTA: &str = "额度概览";
pub const WINDOWS: &[&str] = &[
    QUOTA,
    "Agent 额度设置",
    "账户管理",
    "用量历史",
    "用量明细",
    "运行诊断",
    "登录与接入",
];
const SERVICES: &[&str] = &[
    "Claude",
    "Codex",
    "OpenCode",
    "WorkBuddy",
    "Trae",
    "豆包",
    "DeepSeek",
];
const BUTTONS: &[&str] = &[
    "设置",
    "用量历史",
    "切换明暗",
    "上一页",
    "下一页",
    "今天",
    "前一天",
    "后一天",
    "上个月",
    "下个月",
    "消耗分级说明",
    "明细",
    "关闭详情",
    "关闭明细",
    "外观与菜单栏",
    "通知与分级",
    "服务与账户",
    "自动化",
    "运行与关于",
    "墨绿主题",
    "水墨账簿主题",
    "赤陶主题",
    "靛蓝双环主题",
    "浅色",
    "深色",
    "跟随系统",
    "登录与接入",
    "接入目录",
    "添加账户",
    "切换",
    "编辑",
    "取消",
    "完成",
    "查看诊断详情",
    "连接方式 本机登录",
    "连接方式 登录文件",
    "连接方式 指定目录",
    "连接方式 令牌",
    "额度来源 Go 订阅",
    "额度来源 Zen 工作区",
    "连接方式 Cookie",
    "连接方式 访问令牌",
    "版本 国内版",
    "版本 国际版",
    "版本 SOLO 国内",
    "版本 SOLO 国际",
];
pub fn valid_window(title: &str) -> bool {
    WINDOWS.contains(&title)
}
pub fn status_item(raw: &str) -> Option<&'static str> {
    ["额度概览", "设置…", "用量历史", "服务与账户", "自动签到"]
        .into_iter()
        .find(|v| raw == *v)
}
fn date_label(raw: &str) -> Option<&str> {
    let (date, _) = raw.split_once('，')?;
    let b = date.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return None;
    }
    let y = date[0..4].parse::<u32>().ok()?;
    let m = date[5..7].parse::<u32>().ok()?;
    let d = date[8..10].parse::<u32>().ok()?;
    let days = match m {
        2 if y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return None,
    };
    (d >= 1 && d <= days).then_some(date)
}
pub fn button(raw: &str) -> Option<String> {
    if let Some(day) = date_label(raw) {
        return Some(day.to_owned());
    }
    let clean = raw
        .strip_suffix("，已选择")
        .or_else(|| raw.strip_suffix("，已选中"))
        .unwrap_or(raw);
    if BUTTONS.contains(&clean) {
        return Some(clean.into());
    }
    for name in SERVICES {
        if raw == *name
            || raw == format!("切换 {name} 账户")
            || raw == format!("{name} 账户管理")
            || raw == format!("连接 {name}")
            || raw == "豆包 配置"
        {
            return Some(raw.into());
        }
        if raw.starts_with(&format!("{name}　当日消耗 ")) {
            return Some(format!("{name} 当日消耗"));
        }
    }
    None
}
pub fn choose<'a, T>(
    rows: &'a [T],
    label: impl Fn(&T) -> &str,
    query: &str,
    prefix: bool,
) -> crate::Result<&'a T> {
    if query.trim().is_empty() || query.chars().any(char::is_control) {
        return Err("invalid or empty label");
    }
    let mut iter = rows.iter().filter(|row| {
        if prefix {
            label(row).starts_with(query)
        } else {
            label(row) == query
        }
    });
    let hit = iter.next().ok_or("safe target not found")?;
    if iter.next().is_some() {
        return Err("ambiguous target, use a more specific label");
    }
    Ok(hit)
}

pub fn readonly_menu(label: &str) -> bool {
    matches!(label, "额度概览" | "设置…" | "用量历史" | "服务与账户")
}
pub fn readonly_window(title: &str) -> bool {
    matches!(
        title,
        QUOTA | "Agent 额度设置" | "账户管理" | "用量历史" | "用量明细"
    )
}
fn account_list(label: &str) -> bool {
    label
        .strip_suffix(" 账户管理")
        .is_some_and(|s| SERVICES.contains(&s) && s != "豆包")
}
pub fn readonly_cycle(open: &str, title: &str) -> bool {
    matches!(
        (open, title),
        ("menu", QUOTA)
            | ("设置", "Agent 额度设置")
            | ("用量历史", "用量历史")
            | ("明细", "用量明细")
    ) || (title == "账户管理" && account_list(open))
}
pub fn readonly_any(label: &str) -> bool {
    WINDOWS.iter().any(|title| readonly_button(title, label))
}
pub fn readonly_button(title: &str, label: &str) -> bool {
    match title {
        QUOTA => {
            matches!(
                label,
                "设置" | "用量历史" | "刷新额度" | "上一页" | "下一页"
            ) || SERVICES.contains(&label)
        }
        "Agent 额度设置" => {
            matches!(
                label,
                "外观与菜单栏"
                    | "通知与分级"
                    | "服务与账户"
                    | "自动化"
                    | "运行与关于"
                    | "豆包 配置"
                    | "上一页"
                    | "下一页"
            ) || account_list(label)
        }
        "用量历史" => {
            matches!(
                label,
                "上个月"
                    | "下个月"
                    | "前一天"
                    | "后一天"
                    | "今天"
                    | "消耗分级说明"
                    | "明细"
                    | "上一页"
                    | "下一页"
            ) || label
                .strip_suffix(" 当日消耗")
                .is_some_and(|s| SERVICES.contains(&s))
                || (label.len() == 10 && date_label(&format!("{label}，")).is_some())
        }
        "用量明细" => matches!(label, "关闭详情" | "关闭明细" | "上一页" | "下一页"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redact_and_reject() {
        for s in [
            "",
            "允许通知",
            "打开豆包",
            "官方页面",
            "打开目录",
            "恢复默认",
            "系统设置",
            "账号密码",
            "验证并保存",
            "立即签到",
            "退出 Agent 额度",
            "移除账户",
            "登录时启动",
            "屏幕权限",
            "测试连接",
            "测速",
            "配置凭据",
            "导入文件",
            "复制模板",
            "设置 fixture-private",
            "2025-02-29，fixture-private",
            "1234-99-99，fixture-private",
        ] {
            assert!(button(s).is_none());
        }
        assert_eq!(
            button("2024-02-29，已选，fixture-private").as_deref(),
            Some("2024-02-29")
        );
        assert_eq!(
            button("Codex　当日消耗 fixture-private").as_deref(),
            Some("Codex 当日消耗")
        );
        assert_eq!(button("墨绿主题，已选择").as_deref(), Some("墨绿主题"));
        assert!(status_item("退出 Agent 额度").is_none());
        assert!(status_item("刷新当前服务").is_none());
    }
    #[test]
    fn unique_only() {
        let values = ["设置", "设置A", "两个", "两个"];
        let find = |s, p| choose(&values, |v| *v, s, p);
        assert!(find("", true).is_err());
        assert!(find("设置", true).is_err());
        assert!(find("两个", false).is_err());
        assert!(find("不存在", true).is_err());
        assert_eq!(find("设置", false), Ok(&"设置"));
        assert_eq!(find("设置A", true), Ok(&"设置A"));
    }
}
