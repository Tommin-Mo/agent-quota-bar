use super::{list, string, Value};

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
    menu.push_str("\n---");
    for row in providers {
        let value = label(&row["presentation"]["primary"]);
        menu.push_str(&format!(
            "\n{}  {}",
            label(&row["name"]),
            if value.is_empty() {
                "暂无额度数据"
            } else {
                &value
            }
        ))
    }
    menu.push_str("\n---\n立即刷新 | refresh=true\n打开 AgentQuotaBar | bash=/usr/bin/open param1=/Applications/AgentQuotaBar.app");
    menu
}
