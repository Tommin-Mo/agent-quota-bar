//! Quota display rules. Only residual information creates an expansion target.
use crate::view::{Align::*, Face::*, *};
use aqb_data::{period_rank, reset_text};
use aqb_services::{
    checkin_status, display_order, provider_presentation, quota_percent_text, value_text,
};
use chrono::{DateTime, Datelike, Local, NaiveDate};
use serde_json::Value;
pub const WIDTH: f64 = 390.;
const X: f64 = 17.;
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

#[derive(Default)]
pub struct Panel {
    pub page: usize,
    pub expanded: Option<String>,
    pub refreshing: bool,
    pub checking: bool,
    pub offline: bool,
    pub spent: Value,
    pub message: Option<String>,
}
struct Limit {
    label: String,
    left: Option<f64>,
    amount: String,
    until: String,
    full: String,
}
struct Recovery {
    reason: &'static str,
    button: &'static str,
    action: Action,
}
// Route only to fixed local actions. Do not display raw network errors or use
// a URL, app id or command from a response as an action destination.
fn recovery(row: &Value, id: &str, cached: Option<&'static str>) -> Recovery {
    let message = match cached {
        Some(approved) => approved,
        None => ["error", "headline", "detail"]
            .iter()
            .map(|k| string(&row[*k]))
            .find(|s| !s.is_empty())
            .unwrap_or(""),
    }
    .to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| message.contains(w));
    let account = || Action::Account(id.into());
    let retry = || Action::single(id);
    let (reason, button, action) = if !aqb_services::PROVIDERS.contains(&id) {
        ("额度文件不可读", "检查文件", account())
    } else if id == "doubao" && has(&["屏幕录制", "屏幕权限"]) {
        (
            "缺少屏幕录制权限",
            "系统设置",
            Action::Open("screen-access".into()),
        )
    } else if id == "doubao" && has(&["打开豆包客户端", "豆包侧栏"]) {
        (
            if has(&["侧栏"]) {
                "请展开额度侧栏"
            } else {
                "客户端未打开"
            },
            "打开豆包",
            Action::Open("doubao".into()),
        )
    } else if has(&["429", "过于频繁", "限流", "too many requests"]) {
        ("请求频繁，稍后重试", "刷新频率", Action::Settings(4))
    } else if has(&[
        "代理地址",
        "代理配置",
        "检查网络与代理",
        "网络不可用",
        "network is unreachable",
        "网络初始化",
    ]) {
        ("检查网络与代理", "网络设置", Action::Settings(4))
    } else if has(&["超时", "timed out", "timeout"]) {
        ("连接超时", "重试", retry())
    } else if has(&["无法连接", "网络", "failed to connect", "could not resolve"]) {
        ("网络连接失败", "重试", retry())
    } else if has(&["登录配置不一致", "重新选择账户"]) {
        ("账户配置不一致", "重选账户", account())
    } else if id == "opencode" && has(&["go 额度访问受限"]) {
        ("Go 额度访问受限", "核对账户", account())
    } else if id == "opencode" && has(&["go 密钥无效"]) {
        ("Go 密钥无效", "更新密钥", account())
    } else if has(&["403", "forbidden", "访问受限"]) {
        ("访问受限", "核对账户", account())
    } else if has(&["401", "过期", "失效", "撤销", "unauthorized"]) {
        ("登录已失效", "重新连接", account())
    } else if row["status"] == "unconfigured"
        || has(&[
            "登录",
            "配置",
            "检查账户",
            "服务与账户",
            "账户配置",
            "工作区",
            "api key",
            "请确认 trae 版本",
            "请确认 opencode",
        ])
    {
        ("需要检查接入", "账户设置", account())
    } else {
        ("暂时无法读取", "重试", retry())
    };
    Recovery {
        reason: cached.unwrap_or(reason),
        button,
        action,
    }
}
fn local_day(now: i64) -> Option<NaiveDate> {
    DateTime::from_timestamp(now, 0).map(|d| d.with_timezone(&Local).date_naive())
}
fn date(raw: &str) -> Option<NaiveDate> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|s| s.with_timezone(&Local).date_naive())
        .or_else(|| NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok())
}

struct Entry {
    id: String,
    name: String,
    can_switch: bool,
    recovery: Option<Recovery>,
    cached_issue: Option<Recovery>,
    cached: bool,
    caption: String,
    attention: bool,
    amount: String,
    unit: String,
    health: String,
    limits: Vec<Limit>,
    extra: Vec<String>,
    hint: String,
}
/// Keep totals in the value column. Preserve exact allocations in the
/// hover/accessibility description when every unit has the same source.
fn wallet_detail(id: &str, detail: &str, total: Option<f64>) -> String {
    let Some(total) = total.filter(|n| n.is_finite() && *n > 0.) else {
        return detail.into();
    };
    let amount = |s: &str| {
        s.trim()
            .trim_start_matches(['¥', '$', '€', '£'])
            .replace(',', "")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
    };
    let matches = |v: f64| (v - total).abs() < 0.00001;
    match id {
        "doubao" => {
            for name in ["赠送", "套餐", "活动", "订阅", "奖励"] {
                if detail
                    .strip_prefix(name)
                    .and_then(amount)
                    .is_some_and(matches)
                {
                    return format!("{name}额度");
                }
            }
        }
        "deepseek" => {
            if let Some((gift, paid)) = detail
                .strip_prefix("赠金 ")
                .and_then(|v| v.split_once(" · 充值 "))
            {
                if let (Some(g), Some(p)) = (amount(gift), amount(paid)) {
                    if g == 0. && matches(p) {
                        return "充值余额 · 无赠金".into();
                    }
                    if p == 0. && matches(g) {
                        return "赠金余额 · 无充值".into();
                    }
                }
            }
        }
        "trae" => {
            if let Some((used, capacity)) = detail
                .strip_prefix("已用 ")
                .and_then(|v| v.split_once(" / "))
            {
                if amount(used) == Some(0.) && amount(capacity).is_some_and(matches) {
                    return "本期未使用".into();
                }
            }
        }
        _ => {}
    }
    detail.into()
}
fn windows(row: &Value, cfg: &Value, t: Theme, now: i64, presentation: &Value) -> Vec<Limit> {
    if presentation["primaryMetric"]["kind"] == "credit" {
        return vec![];
    }
    let mut ms = array(&row["metrics"])
        .iter()
        .filter(|x| x["kind"] == "percent")
        .collect::<Vec<_>>();
    ms.sort_by(|a, b| {
        period_rank(string(&a["label"])).total_cmp(&period_rank(string(&b["label"])))
    });
    let first = match t.style {
        Style::Clay => ms
            .iter()
            .enumerate()
            .filter_map(|(i, m)| Some((i, m["remainingPercent"].as_f64()?)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|v| v.0),
        Style::Glass => ms.iter().position(|m| **m == presentation["primaryMetric"]),
        _ => None,
    };
    if let Some(i) = first {
        let m = ms.remove(i);
        ms.insert(0, m);
    }
    ms.iter()
        .map(|m| {
            let left = m["remainingPercent"]
                .as_f64()
                .filter(|n| (0.0..=100.).contains(n));
            let amount = left
                .map(|n| format!("{}%", quota_percent_text(cfg, n)))
                .unwrap_or_else(|| "未知".into());
            let reset = reset_text(m, now.saturating_mul(1000));
            Limit {
                label: string(&m["label"]).into(),
                left,
                amount,
                until: string(&reset["short"]).into(),
                full: string(&reset["full"]).into(),
            }
        })
        .collect()
}
impl Entry {
    fn build(
        row: &Value,
        cfg: &Value,
        t: Theme,
        now: i64,
        spent: &Value,
        snapshot_day: Option<NaiveDate>,
    ) -> Self {
        let id = string(&row["id"]).to_string();
        let name =
            if aqb_services::PROVIDERS.contains(&id.as_str()) || string(&row["name"]).is_empty() {
                caption_name(&id)
            } else {
                string(&row["name"])
            }
            .to_owned();
        // Legacy flat accounts are always single. Avoid cloning their
        // configuration or retaining labels/credentials in the scene.
        let can_switch = array(&cfg["providers"][&id]["accounts"]).len() >= 2
            && array(&aqb_services::accounts(cfg, &id)).len() >= 2;
        let p = provider_presentation(cfg, row);
        let alive =
            matches!(string(&row["status"]), "ok" | "warn") && !array(&row["metrics"]).is_empty();
        let cached_issue = aqb_services::cached_failure(row)
            .filter(|_| alive)
            .map(|reason| recovery(row, &id, Some(reason)));
        let recovery = (!alive).then(|| recovery(row, &id, None));
        let current = local_day(now);
        let sample = date(string(&row["sampledAt"])).or(snapshot_day);
        let stale = sample.zip(current).is_some_and(|(s, t)| s != t);
        let cached = row["cached"] == true || stale;
        let mut amount = string(&p["displayPrimaryValue"]).to_owned();
        let unit = string(&p["unitSuffix"]).to_owned();
        let mut limits = if alive {
            windows(row, cfg, t, now, &p)
        } else {
            vec![]
        };
        let mut extra = vec![];
        let mut terms = vec![];
        let mut breakdown = None;
        let mut attention = false;
        if let Some(issue) = &recovery {
            attention = true;
            terms.push(issue.reason.to_string());
            amount.clear();
        } else {
            if cached {
                terms.push(match sample.filter(|_| stale) {
                    Some(d) => format!("{}/{} 缓存", d.month(), d.day()),
                    None => "缓存".into(),
                })
            } else if matches!(string(&row["serviceStatus"]), "outage" | "degraded") {
                attention = true;
                terms.push(if row["serviceStatus"] == "outage" {
                    "服务故障".into()
                } else {
                    "服务降级".into()
                });
            }
            let plan = plan_label(&id, string(&row["plan"]));
            if !plan.is_empty() {
                terms.push(plan.into());
            }
            let future = |key: &str| {
                date(string(&row[key])).filter(|d| current.is_some_and(|today| *d >= today))
            };
            let renewal = (row["subscriptionWillRenew"] == true)
                .then(|| future("subscriptionRenewsAt"))
                .flatten();
            if let Some(dt) = renewal.or_else(|| future("subscriptionUntil")) {
                let suffix = if renewal.is_some() {
                    "续订"
                } else {
                    "到期"
                };
                terms.push(format!("{}/{} {suffix}", dt.month(), dt.day()));
            }
            if let Some(n) = spent[&id]
                .as_f64()
                .filter(|v| !stale && v.is_finite() && *v > 0.)
            {
                let currency = string(&p["primaryMetric"]["currency"]);
                let v = if currency.is_empty() {
                    number(n, 2)
                } else {
                    aqb_data::format_money(n, currency)
                };
                let qualifier = if spent["overnight"][&id]
                    .as_f64()
                    .is_some_and(|x| x > 0. && x <= n)
                {
                    "今日约"
                } else {
                    "今日"
                };
                terms.push(format!("{qualifier} −{v}"));
            }
            let visible = if t.style == Style::Ink { 5 } else { 3 };
            // Prioritize the main window and depleted quotas in the visible slots.
            // A named model can be much longer than a period label. Use the
            // full-width details line rather than clipping its scope away.
            let columns = limits.len().min(visible);
            let mut pos = 0;
            limits.retain(|m| {
                let space = match (t.style, pos, columns) {
                    (Style::Ink, _, _) if m.until.is_empty() => 141.,
                    (Style::Ink, _, _) => 68.,
                    (Style::Clay, 0, _) => 64.,
                    (Style::Clay, _, _) if m.until.is_empty() => 116.,
                    (Style::Clay, _, _) => 49.,
                    (_, _, 1) if m.until.is_empty() => 144.,
                    (_, _, 1) => 74.,
                    (Style::Glass, 0, _) => 50.,
                    (Style::Glass, _, _) => 81.,
                    _ => 208. / columns as f64,
                };
                let wide = visual_width(&m.label, 11.5) > space;
                let keep = pos < visible && (!wide || pos == 0 || m.left == Some(0.));
                if wide || !keep {
                    extra.push(
                        format!("{}　{}　{}", m.label, m.amount, m.full)
                            .trim_end()
                            .to_owned(),
                    );
                }
                if keep {
                    pos += 1;
                }
                keep
            });
            for m in array(&row["metrics"]) {
                if m["kind"] == "percent" && !limits.is_empty() {
                    continue;
                }
                let val = value_text(cfg, m);
                let label = string(&m["label"]);
                let detail = string(&m["detail"]).trim();
                if m == &p["primaryMetric"] {
                    // Only surface details that add information, never repeat
                    // the same wallet balance as an expansion.
                    if m["kind"] == "credit"
                        && !detail.is_empty()
                        && detail != val
                        && detail != format!("{label} {val}")
                        && matches!(id.as_str(), "deepseek" | "trae" | "doubao" | "workbuddy")
                    {
                        let parts = detail
                            .split(" · ")
                            .filter(|part| {
                                if !part.contains("到期") {
                                    return true;
                                }
                                part.split_whitespace()
                                    .find_map(date)
                                    .zip(current)
                                    .is_some_and(|(d, today)| d >= today)
                            })
                            .collect::<Vec<_>>();
                        let detail = parts.join(" · ");
                        let compact = wallet_detail(&id, &detail, m["value"].as_f64());
                        if compact != detail {
                            breakdown = Some(detail);
                        }
                        terms.push(compact);
                    }
                    continue;
                }
                if val.is_empty() {
                    continue;
                }
                let reset = reset_text(m, now.saturating_mul(1000));
                let secondary = if m["kind"] == "percent" {
                    string(&reset["full"])
                } else if m["kind"] == "text" && !detail.is_empty() && detail != val {
                    detail
                } else {
                    ""
                };
                let line = format!("{label}　{val}　{secondary}").trim_end().to_owned();
                if !extra.contains(&line) {
                    extra.push(line)
                }
            }
            if let Some(cost) = row
                .pointer("/cost/today")
                .and_then(Value::as_f64)
                .filter(|v| !stale && *v > 0.)
            {
                extra.push(format!("今日估算费用　US$ {}", number(cost, 4)));
            }
            if amount.is_empty() {
                amount = "未知".into()
            }
        }
        let mut cap = String::new();
        let mut overflow = Vec::new();
        for term in terms {
            if term.is_empty() {
                continue;
            }
            let candidate = if cap.is_empty() {
                term.clone()
            } else {
                format!("{cap} · {term}")
            };
            // Keep short plan/date pairs visible without turning them into a details pane.
            if visual_width(&candidate, 11.)
                <= if t.style == Style::Clay {
                    130.
                } else if limits.is_empty() {
                    150.
                } else {
                    104.
                }
            {
                cap = candidate;
            } else {
                overflow.push(term)
            }
        }
        if !overflow.is_empty() {
            extra.insert(0, overflow.join(" · "));
        }
        let mut hint = vec![name.clone()];
        if !cap.is_empty() {
            hint.push(cap.clone());
        }
        if let Some(issue) = &recovery {
            hint.push(issue.button.into());
        } else if limits.is_empty() {
            hint.push(format!("{amount} {unit}"));
        } else {
            for m in &limits {
                hint.push(format!("{} 剩余 {} {}", m.label, m.amount, m.full));
            }
        }
        if let Some(issue) = &cached_issue {
            hint.push(issue.reason.into());
        }
        hint.extend(breakdown);
        hint.extend(extra.clone());
        Self {
            id,
            name,
            can_switch,
            recovery,
            cached_issue,
            cached,
            caption: cap,
            amount,
            unit,
            attention,
            health: string(&p["health"]).into(),
            limits,
            extra,
            hint: hint.join("\n"),
        }
    }
    fn wrap_details(&mut self, width: f64) {
        if !self.extra.iter().any(|v| visual_width(v, 12.) > width) {
            return;
        }
        let mut lines = vec![];
        for item in &self.extra {
            let mut start = 0;
            let mut used = 0.;
            for (i, ch) in item.char_indices() {
                let w = visual_width(&item[i..i + ch.len_utf8()], 12.);
                if used + w > width {
                    lines.push(item[start..i].trim().to_owned());
                    start = i;
                    used = 0.;
                }
                used += w;
            }
            lines.push(item[start..].trim().to_owned());
        }
        self.extra = lines;
    }
    fn height(&self, t: Theme) -> f64 {
        self.base_height(t) + if self.cached_issue.is_some() { 32. } else { 0. }
    }
    fn base_height(&self, t: Theme) -> f64 {
        match (t.style, self.limits.len()) {
            (Style::Clay, 0) => 74.,
            (Style::Clay, n) => {
                99. + (n - 1) as f64 * 22.
                    + if self.limits[0].until.is_empty() {
                        0.
                    } else {
                        18.
                    }
            }
            (_, 0) => 54.,
            (Style::Ink, n) => (n as f64 * 29. + 16.).max(58.),
            (_, 1) => 64.,
            (Style::Glass, _) => 86.,
            _ => {
                if self.limits.iter().any(|m| !m.until.is_empty()) {
                    88.
                } else {
                    72.
                }
            }
        }
    }
    fn wallet_color(&self, t: Theme) -> Color {
        if self.cached {
            return t.muted;
        }
        match self.health.as_str() {
            "tight" => t.amber,
            "critical" => t.red,
            _ => t.ink,
        }
    }
    fn tone(&self, t: Theme, m: &Limit) -> Color {
        if self.cached {
            t.muted
        } else {
            m.left.map(|n| t.percent(n)).unwrap_or(t.muted)
        }
    }
}
fn visual_width(text: &str, size: f64) -> f64 {
    text.chars()
        .map(|c| {
            size * match c {
                ' ' => 0.3,
                '·' | '/' => 0.45,
                'W' | 'M' | 'w' | 'm' => 0.9,
                c if c.is_ascii() => 0.56,
                _ => 1.,
            }
        })
        .sum()
}

impl Panel {
    fn entries(&self, t: Theme, cfg: &Value, snapshot: &Value, now: i64) -> Vec<Entry> {
        let rows = array(&snapshot["providers"]);
        let snapshot_day =
            date(string(&snapshot["sampledAt"])).or_else(|| date(string(&snapshot["updatedAt"])));
        display_order(cfg, snapshot)
            .into_iter()
            .filter(|id| !array(&cfg["hiddenProviders"]).iter().any(|v| v == id))
            .filter(|id| cfg["providers"][id]["enabled"] != false)
            .filter_map(|id| rows.iter().find(|v| v["id"] == id))
            .filter(|r| r["status"] != "disabled")
            .map(|row| Entry::build(row, cfg, t, now, &self.spent, snapshot_day))
            .collect()
    }
    pub fn scene(
        &self,
        t: Theme,
        cfg: &Value,
        snapshot: &Value,
        now: i64,
        max_height: f64,
    ) -> Scene {
        let mut entries = self.entries(t, cfg, snapshot, now);
        let mut c = Scene::new(WIDTH, 0., t);
        let mut y = header(&mut c, self, snapshot);
        if entries.is_empty() {
            c.text(
                rect(17., y + 15., WIDTH - 34., 25.),
                if self.refreshing {
                    "正在读取额度"
                } else {
                    "还没有可显示的服务"
                },
                Strong,
                15.,
                t.ink,
                Center,
            );
            c.button(
                rect(121., y + 53., 148., 32.),
                "管理服务与账户",
                Action::Settings(2),
                true,
            );
            y += 110.;
        }
        // Reserve one line for opening details on the same page. Very long
        // breakdowns continue on the next page with their service heading.
        let mut pages = vec![vec![]];
        let mut used = 0.;
        let max_rows = (max_height - y - 79.).max(132.);
        let mut prev = None;
        let mut i = 0;
        while i < entries.len() {
            let n = if t.style == Style::Clay
                && i + 1 < entries.len()
                && entries[i].limits.is_empty() == entries[i + 1].limits.is_empty()
            {
                2
            } else {
                1
            };
            let group = &mut entries[i..i + n];
            let periodic = !group[0].limits.is_empty();
            let mut section = prev != Some(periodic);
            let base = group.iter().map(|e| e.height(t)).fold(0., f64::max);
            let minimum = group
                .iter()
                .map(|e| e.height(t) + if e.extra.is_empty() { 0. } else { 30. })
                .fold(0., f64::max);
            if used > 0. && used + minimum + if section { 31. } else { 0. } > max_rows {
                pages.push(vec![]);
                used = 0.;
                section = true;
            }
            let expanded = group
                .iter_mut()
                .find(|e| self.expanded.as_deref() == Some(&e.id));
            let (top, lines) = if let Some(entry) = expanded {
                let width = match (t.style, n) {
                    (Style::Clay, 2) => (WIDTH - 2. * X - 18.) * 0.5,
                    (Style::Clay, _) => WIDTH - 2. * X,
                    _ => WIDTH - 2. * X - 37.,
                };
                entry.wrap_details(width - 8.);
                (entry.height(t), entry.extra.len())
            } else {
                (0., 0)
            };
            let mut start = 0;
            loop {
                if section {
                    used += 31.;
                }
                let capacity = ((max_rows - used - top - 8.) / 22.).floor().max(1.) as usize;
                let end = (start + capacity).min(lines);
                let h = if end > start {
                    base.max(top + (end - start) as f64 * 22. + 8.)
                } else {
                    base
                };
                used += h;
                pages
                    .last_mut()
                    .unwrap()
                    .push((i, n, h, section, start, end));
                if end == lines {
                    break;
                }
                start = end;
                pages.push(vec![]);
                used = 0.;
                section = true;
            }
            i += n;
            prev = Some(periodic);
        }
        let page = self.page.min(pages.len() - 1);
        c.page = page;
        let mut matched = false;
        for (index, &(i, n, h, section, start, end)) in pages[page].iter().enumerate() {
            let periodic = !entries[i].limits.is_empty();
            if section {
                matched = false;
                let mut run = entries[i..].iter().take_while(|e| !e.limits.is_empty());
                let sample = &entries[i].limits;
                if periodic
                    && t.style == Style::Forest
                    && sample.len() > 1
                    && run.clone().count() > 1
                {
                    matched = run.all(|e| {
                        e.limits
                            .iter()
                            .map(|m| &m.label)
                            .eq(sample.iter().map(|m| &m.label))
                    });
                }
                section_heading(&mut c, y, periodic, if matched { sample } else { &[] });
                y += 31.;
            } else if index > 0 {
                c.line(
                    if t.style == Style::Clay { X } else { X + 37. },
                    y,
                    WIDTH
                        - if t.style == Style::Clay {
                            2. * X
                        } else {
                            2. * X + 37.
                        },
                );
            }
            for j in 0..n {
                let r = if t.style == Style::Clay {
                    let col = (WIDTH - 2. * X - 18.) * 0.5;
                    if j == 1 {
                        c.fill(rect(WIDTH / 2., y + 9., 0.7, h - 18.), t.line, 0.);
                    }
                    rect(
                        X + j as f64 * (col + 18.),
                        y,
                        if n == 1 { WIDTH - 2. * X } else { col },
                        h,
                    )
                } else {
                    rect(X, y, WIDTH - 2. * X, h)
                };
                let entry = &entries[i + j];
                let shown = if self.expanded.as_deref() == Some(&entry.id) {
                    entry.extra.get(start..end).unwrap_or_default()
                } else {
                    &[]
                };
                self.draw_row(&mut c, entry, r, matched, shown);
            }
            y += h;
        }
        if pages.len() > 1 {
            c.tool(
                rect(124., y, 28., 26.),
                "上一页",
                "chevron.left",
                Action::Page(-1),
                page > 0,
            );
            c.text(
                rect(153., y, 84., 26.),
                format!("{} / {}", page + 1, pages.len()),
                Digit,
                12.,
                t.muted,
                Center,
            );
            c.tool(
                rect(238., y, 28., 26.),
                "下一页",
                "chevron.right",
                Action::Page(1),
                page + 1 < pages.len(),
            );
            y += 27.;
        }
        footer(&mut c, y, cfg, snapshot, self, now);
        c.height = y + if t.style == Style::Ink { 52. } else { 42. };
        c
    }
    fn recovery_button(&self, c: &mut Scene, e: &Entry, issue: &Recovery, b: Rect) {
        c.button(b, issue.button, issue.action.clone(), false);
        if let Some(button) = c.targets.last_mut() {
            button.label = format!("{} {}", e.name, issue.button);
            button.hint = e.hint.clone();
            if matches!(issue.action, Action::Refresh(_)) {
                button.enabled = !self.refreshing && !self.offline;
            }
        }
    }
    fn draw_row(&self, c: &mut Scene, e: &Entry, r: Rect, shared: bool, shown: &[String]) {
        let t = c.theme;
        let clay = t.style == Style::Clay;
        let y = r.y;
        let extra = if shown.is_empty() {
            0.
        } else {
            shown.len() as f64 * 22. + 8.
        };
        let h = e.base_height(t);
        let mid = y + h / 2.;
        let m = if clay { y + 23. } else { mid };
        let mark = if clay { 25. } else { 27. };
        let indent = mark + 10.;
        let expandable = !e.extra.is_empty();
        c.mark(
            rect(r.x, m - mark / 2., mark, mark),
            &e.id,
            if e.recovery.is_none() {
                t.accent
            } else {
                t.muted
            },
        );
        let name_x = r.x + indent;
        let name_w = if clay {
            r.w - indent
        } else if e.limits.is_empty() {
            154.
        } else {
            106.
        };
        let title_y = if e.caption.is_empty() {
            m - 11.
        } else {
            m - 19.
        };
        let fs = if t.style == Style::Ink { 15. } else { 16. };
        c.text(
            rect(
                name_x,
                title_y,
                name_w - if expandable { 13. } else { 0. },
                22.,
            ),
            &e.name,
            Name,
            fs,
            t.ink,
            Left,
        );
        if expandable {
            let px = (name_x + visual_width(&e.name, fs) * 1.12 + 5.).min(name_x + name_w - 11.);
            c.icon(
                rect(px, title_y + 5., 10., 11.),
                if extra > 0. {
                    "chevron.up"
                } else {
                    "chevron.down"
                },
                t.accent,
            );
        }
        if !e.caption.is_empty() {
            c.text(
                rect(name_x, m + 2., name_w + 1., 17.),
                &e.caption,
                Body,
                11.,
                if e.attention { t.amber } else { t.muted },
                Left,
            );
        }
        if let Some(issue) = &e.recovery {
            let b = if clay {
                rect(name_x, r.y + 43., 80., 25.)
            } else {
                rect(r.max_x() - 80., mid - 14., 80., 28.)
            };
            self.recovery_button(c, e, issue, b);
        } else if e.limits.is_empty() {
            wallet(c, e, r, mid);
        } else if clay {
            clay_periods(c, e, r);
        } else {
            let slot = rect(r.x + 148., y, r.w - 148., h);
            match t.style {
                Style::Ink => ink_periods(c, e, slot),
                Style::Glass if e.limits.len() > 1 => glass_periods(c, e, slot),
                _ => forest_periods(c, e, slot, shared),
            }
        }
        if extra > 0. {
            for (idx, detail) in shown.iter().enumerate() {
                c.text(
                    rect(
                        if clay { r.x } else { name_x },
                        y + h + idx as f64 * 22.,
                        if clay { r.w } else { r.w - indent },
                        20.,
                    ),
                    detail,
                    Body,
                    12.,
                    t.muted,
                    Left,
                );
            }
        }
        if let Some(issue) = &e.cached_issue {
            // Recovery never replaces the retained amount, or intercepts a
            // click in the expansion target above it.
            let x = if clay { r.x } else { name_x };
            let top = y + h + extra;
            let end = (x + visual_width(issue.reason, 11.) + 12.).min(r.max_x() - 68.);
            c.text(
                rect(x, top, end - x - 6., 25.),
                issue.reason,
                Medium,
                11.,
                t.amber,
                Left,
            );
            self.recovery_button(c, e, issue, rect(end, top, 68., 25.));
        }
        let grip = if e.can_switch {
            // Keep the entire mark clickable. A separate grip in the gutter
            // stays centred on the same drag landing line as a single account.
            let switch = rect(r.x, m - 18., mark + 6., 36.);
            let badge = rect(switch.max_x() - 16., switch.max_y() - 16., 16., 16.);
            c.fill(badge.inset(-1.5, -1.5), t.paper, 9.5);
            c.fill(badge, t.accent, 8.);
            c.icon(
                badge.inset(2.5, 2.5),
                "arrow.left.arrow.right",
                t.accent.contrast(),
            );
            let label = format!("切换 {} 账户", e.name);
            let button = c.hit(switch, &label, Action::Account(e.id.clone()));
            button.hint = label;
            let handle = rect(r.x - 16., m - 17., 15., 34.);
            c.fill(handle.inset(1., 9.), t.paper, 0.);
            c.icon(handle.inset(2., 11.5), "line.3.horizontal", t.muted);
            handle
        } else {
            rect(r.x - 3., m - 17., mark + 6., 34.)
        };
        {
            let drag = c.hit(
                grip,
                format!("调整 {} 的显示顺序", e.name),
                Action::Reorder(e.id.clone(), h as i32),
            );
            drag.kind = Native::Move;
            drag.hint = "拖动排序，或用上下方向键移动".into();
        }
        let body = rect(
            r.x + indent - 3.,
            r.y + 1.,
            r.w - indent + 3.,
            h + extra - 2.,
        );
        if e.recovery.is_some() {
            c.note(rect(name_x, title_y, name_w, 36.), e.hint.clone())
        } else if expandable {
            let btn = c.hit(body, &e.name, Action::Expand(e.id.clone()));
            btn.hint = e.hint.clone();
        } else {
            c.note(body, e.hint.clone());
        }
    }
}
fn header(c: &mut Scene, p: &Panel, snap: &Value) -> f64 {
    let t = c.theme;
    if t.style == Style::Glass {
        c.paint.push(Paint::Glass(
            rect(WIDTH - 164., 10., 148., 37.),
            18.,
            t.wash,
        ));
    }
    let title = match t.style {
        Style::Ink => "额度账簿",
        Style::Clay => "用量速览",
        _ => "额度概览",
    };
    c.text(rect(X, 10., 172., 36.), title, Title, 19., t.ink, Left);
    if t.style == Style::Ink {
        c.fill(
            rect(105., 19., 18., 18.),
            if t.dark {
                Color(0x943f31)
            } else {
                Color(0xab3829)
            },
            3.,
        );
        c.text(
            rect(105., 18.5, 18., 18.),
            "余",
            Title,
            12.,
            Color(0xfff9ef),
            Center,
        );
    }
    for (i, (icon, label, action)) in [
        ("calendar", "用量历史", Action::Show(Pane::History)),
        (
            if t.dark { "sun.max" } else { "moon" },
            "切换明暗",
            Action::Appearance,
        ),
        (
            "arrow.clockwise",
            if p.refreshing {
                "正在刷新"
            } else {
                "刷新额度"
            },
            Action::Refresh(None),
        ),
        ("gearshape", "设置", Action::Show(Pane::Settings)),
    ]
    .into_iter()
    .enumerate()
    {
        let x = WIDTH - 162. + i as f64 * 36.;
        c.tool(
            rect(x, 11., 35., 35.),
            label,
            icon,
            action,
            i != 2 || !p.refreshing,
        );
    }
    if let Some(msg) = p
        .message
        .as_deref()
        .or_else(|| {
            if p.offline {
                Some("当前离线，保留上次额度")
            } else {
                snap["errorMessage"].as_str()
            }
        })
        .filter(|v| !v.is_empty())
    {
        c.text(
            rect(X, 48., WIDTH - 2. * X, 21.),
            msg,
            Medium,
            12.,
            t.amber,
            Left,
        );
        73.
    } else {
        56.
    }
}
fn footer(c: &mut Scene, y: f64, cfg: &Value, snap: &Value, p: &Panel, now: i64) {
    let t = c.theme;
    let center = y + if t.style == Style::Ink { 32. } else { 21. };
    if t.style == Style::Ink {
        let sky = y + 2.;
        c.fill(
            rect(276., sky + 1., 17., 17.),
            if t.dark {
                Color(0xffe4a9)
            } else {
                Color(0xc86449)
            },
            9.,
        );
        for i in 0..3 {
            let peak = sky + 26. + i as f64 * 6.;
            let mut points = vec![(0., y + 52.)];
            let phase = i as f64 * 1.9;
            for x in (0..=390).step_by(2) {
                let a = x as f64;
                points.push((
                    a,
                    peak + 7. * (a * 0.034 + phase).sin()
                        + 1.7 * (a * 0.09).sin()
                        + 0.58 * (a * 0.831).sin(),
                ));
            }
            points.push((WIDTH, y + 52.));
            c.paint.push(Paint::Polygon(
                points,
                t.paper.mix(t.accent, (i + 1) as f64 * 0.065),
            ));
        }
        for (a, b) in [(186., sky + 9.), (202., sky + 4.)] {
            c.paint.push(Paint::Path(
                vec![(a, b), (a + 5., b + 2.), (a + 10., b - 1.)],
                t.accent,
                1.1,
            ));
        }
    } else {
        c.line(X, y, WIDTH - 2. * X);
    }
    let stamp = DateTime::parse_from_rfc3339(string(&snap["updatedAt"]))
        .ok()
        .map(|d| {
            let local = d.with_timezone(&Local);
            let fmt = match local_day(now) {
                Some(today) if local.date_naive() == today => "更新于 %H:%M:%S",
                Some(today) if local.year() == today.year() => "更新于 %-m/%-d %H:%M",
                _ => "更新于 %Y/%-m/%-d",
            };
            local.format(fmt).to_string()
        });
    let stamp = if p.refreshing {
        "正在刷新"
    } else {
        stamp.as_deref().unwrap_or("等待首次刷新")
    };
    c.text(
        rect(X, center - 10., 146., 20.),
        stamp,
        Digit,
        11.,
        t.muted,
        Left,
    );
    let check = checkin_status(cfg, now);
    let ready = check["canClaim"] == true;
    let pending = ["workbuddy", "trae"]
        .iter()
        .any(|id| string(&check["results"][*id]) == "结果待确认");
    let has_record = ["workbuddy", "trae"].iter().any(|id| {
        matches!(
            string(&check["results"][*id]),
            "已签到" | "无签到" | "其他账户已处理"
        )
    });
    let complete = !ready;
    if !p.checking && !ready && !pending && !has_record {
        return;
    }
    let status = if p.checking {
        "签到中"
    } else if ready {
        "立即签到"
    } else if pending {
        "核对签到"
    } else {
        "今日签到记录"
    };
    let b = rect(WIDTH - 123., center - 14., 109., 28.);
    let color = if complete || p.checking {
        t.muted
    } else {
        t.accent
    };
    c.icon(
        rect(b.x + 16., b.mid_y() - 6., 13., 13.),
        if pending {
            "exclamationmark.circle"
        } else if complete && has_record {
            "checkmark.circle"
        } else {
            "checkmark.circle.badge.questionmark"
        },
        color,
    );
    c.text(
        rect(b.x + 31., center - 10., 75., 20.),
        status,
        Medium,
        12.,
        color,
        Right,
    );
    let hit = c.hit(
        b,
        status,
        if complete {
            Action::Settings(3)
        } else {
            Action::Checkin
        },
    );
    hit.hint = string(&check["statusText"]).into();
    hit.enabled = !p.checking && (complete || (!p.offline && !p.refreshing));
}
fn section_heading(c: &mut Scene, y: f64, periodic: bool, shared: &[Limit]) {
    let t = c.theme;
    let heading = if periodic {
        "周期剩余"
    } else {
        "积分与余额"
    };
    if matches!(t.style, Style::Clay | Style::Ink) {
        c.text(rect(X, y, 115., 31.), heading, Strong, 12., t.muted, Left);
        c.line(
            if periodic { 78. } else { 90. },
            y + 15.,
            WIDTH - 2. * X - if periodic { 64. } else { 76. },
        );
    } else {
        c.fill(
            rect(0., y, WIDTH, 31.),
            t.surface.mix(t.accent, if t.dark { 0.08 } else { 0.07 }),
            0.,
        );
        c.text(rect(X, y, 130., 31.), heading, Medium, 12., t.muted, Left);
    }
    for (i, m) in shared.iter().enumerate() {
        let slot = (WIDTH - X * 2. - 148.) / shared.len() as f64;
        c.text(
            rect(X + 148. + i as f64 * slot, y, slot, 31.),
            &m.label,
            Medium,
            11.5,
            t.muted,
            Center,
        );
    }
}
fn wallet(c: &mut Scene, e: &Entry, r: Rect, mid: f64) {
    let t = c.theme;
    let clay = t.style == Style::Clay;
    let has_unit = !e.unit.is_empty();
    let (x, y, w) = if clay {
        (r.x + 35., r.y + 54., r.w - 35.)
    } else {
        (r.x + 163., mid, r.w - 163.)
    };
    let unit_w = if has_unit { 32. } else { 0. };
    let main = if clay {
        (visual_width(&e.amount, 19.) + 5.).min(w - unit_w)
    } else {
        w - unit_w
    };
    c.text(
        rect(x, y - 15., main, 30.),
        &e.amount,
        Number,
        if clay { 19. } else { 18. },
        e.wallet_color(t),
        if clay { Left } else { Right },
    );
    if has_unit {
        c.text(
            rect(x + main + 4., y - 10., 29., 22.),
            &e.unit,
            Body,
            12.,
            t.muted,
            Left,
        );
    }
}
fn track(c: &mut Scene, r: Rect, m: &Limit, color: Color) {
    let Some(v) = m.left else { return };
    c.fill(r, c.theme.line, 2.);
    if v > 0. {
        c.fill(rect(r.x, r.y, (r.w * v / 100.).max(1.5), r.h), color, 2.)
    }
}
fn countdown(c: &mut Scene, r: Rect, m: &Limit, align: Align) {
    if m.until.is_empty() {
        return;
    }
    let width = (visual_width(&m.until, 11.) + 17.).min(r.w);
    let x = match align {
        Left => r.x,
        Right => r.max_x() - width,
        Center => r.mid_x() - width / 2.,
    };
    c.icon(rect(x, r.mid_y() - 5.5, 11., 11.), "clock", c.theme.accent);
    c.text(
        rect(x + 14., r.y, width - 13., r.h),
        &m.until,
        Digit,
        11.,
        c.theme.muted,
        Left,
    );
}
fn forest_periods(c: &mut Scene, e: &Entry, r: Rect, shared: bool) {
    let t = c.theme;
    if e.limits.len() == 1 {
        let m = &e.limits[0];
        let cy = r.mid_y() - 6.;
        let color = e.tone(t, m);
        let wc = if m.until.is_empty() { 0. } else { 70. };
        c.text(
            rect(r.x, cy - 10., r.w - wc - 64., 20.),
            &m.label,
            Medium,
            13.,
            t.muted,
            Left,
        );
        countdown(c, rect(r.max_x() - wc - 63., cy - 10., wc, 20.), m, Center);
        c.text(
            rect(r.max_x() - 62., cy - 14., 62., 28.),
            &m.amount,
            Number,
            18.,
            color,
            Right,
        );
        track(c, rect(r.x, cy + 16., r.w, 4.), m, color);
        return;
    }
    let width = r.w / e.limits.len() as f64;
    let timed = e.limits.iter().any(|m| !m.until.is_empty());
    let cy = r.mid_y()
        - if shared {
            if timed {
                15.
            } else {
                5.
            }
        } else if timed {
            5.
        } else {
            -3.
        };
    for (i, m) in e.limits.iter().enumerate() {
        let x = r.x + i as f64 * width;
        let color = e.tone(t, m);
        if !shared {
            c.text(
                rect(x, cy - 29., width, 17.),
                &m.label,
                Medium,
                11.5,
                t.muted,
                Center,
            );
        }
        c.text(
            rect(x, cy - 12., width, 24.),
            &m.amount,
            Number,
            17.,
            color,
            Center,
        );
        track(c, rect(x + 6., cy + 14., width - 12., 3.), m, color);
        countdown(c, rect(x, cy + 20., width, 17.), m, Center);
    }
}
fn ink_periods(c: &mut Scene, e: &Entry, r: Rect) {
    for (idx, m) in e.limits.iter().enumerate() {
        let top = r.mid_y() - e.limits.len() as f64 * 14.5 + idx as f64 * 29.;
        let width = if m.until.is_empty() { r.w - 67. } else { 68. };
        c.text(
            rect(r.x, top, width, 29.),
            &m.label,
            Body,
            12.,
            c.theme.muted,
            Left,
        );
        if m.until.is_empty() {
            c.line(
                r.x + (visual_width(&m.label, 12.) + 10.).min(width),
                top + 15.,
                (width - visual_width(&m.label, 12.) - 10.).max(0.),
            );
        } else {
            countdown(c, rect(r.x + 70., top, 73., 29.), m, Center);
        }
        c.text(
            rect(r.max_x() - 61., top, 61., 29.),
            &m.amount,
            Number,
            16.,
            e.tone(c.theme, m),
            Right,
        );
    }
}
fn glass_periods(c: &mut Scene, e: &Entry, r: Rect) {
    let t = c.theme;
    let prime = &e.limits[0];
    let cy = r.mid_y() - if prime.until.is_empty() { 0. } else { 7. };
    let ring = rect(r.x - 4., cy - 29., 58., 58.);
    c.paint.push(Paint::Ring(ring, t.line, 1., 3.6));
    if let Some(left) = prime.left {
        c.paint
            .push(Paint::Ring(ring, e.tone(t, prime), left / 100., 3.6));
    }
    c.text(
        rect(ring.x + 3., cy - 15., 52., 19.),
        &prime.amount,
        Number,
        14.5,
        if e.cached || prime.left.is_none_or(|v| v <= t.warning) {
            e.tone(t, prime)
        } else {
            t.ink
        },
        Center,
    );
    c.text(
        rect(ring.x + 4., cy + 4., 50., 14.),
        &prime.label,
        Body,
        11.,
        t.muted,
        Center,
    );
    countdown(c, rect(ring.x - 6., cy + 29., 70., 17.), prime, Center);
    let off = r.x + 71.;
    let len = r.max_x() - off;
    for (i, m) in e.limits.iter().skip(1).enumerate() {
        let y = r.mid_y() - (e.limits.len() - 1) as f64 * 18. + i as f64 * 36.;
        let color = e.tone(t, m);
        c.text(
            rect(off, y, len - 56., 20.),
            &m.label,
            Body,
            11.5,
            t.muted,
            Left,
        );
        c.text(
            rect(r.max_x() - 55., y, 55., 20.),
            &m.amount,
            Number,
            14.,
            color,
            Right,
        );
        let gap = if m.until.is_empty() {
            0.
        } else {
            countdown(c, rect(off, y + 20., 67., 16.), m, Left);
            72.
        };
        track(c, rect(off + gap, y + 26., len - gap, 3.), m, color);
    }
}
fn clay_periods(c: &mut Scene, e: &Entry, r: Rect) {
    let t = c.theme;
    let m = &e.limits[0];
    let color = e.tone(t, m);
    c.text(
        rect(r.x + 2., r.y + 47., r.w - 72., 31.),
        &m.amount,
        Number,
        24.,
        color,
        Left,
    );
    c.text(
        rect(r.max_x() - 67., r.y + 53., 64., 23.),
        &m.label,
        Body,
        12.,
        t.muted,
        Right,
    );
    let n = 25;
    let step = (r.w - 4.) / n as f64;
    if let Some(left) = m.left {
        for i in 0..n {
            let bar = rect(r.x + 2. + i as f64 * step, r.y + 81., step - 1.8, 8.);
            c.fill(bar, t.line, 0.6);
            let v = (left * 0.25 - i as f64).clamp(0., 1.);
            if v > 0. {
                c.fill(rect(bar.x, bar.y, bar.w * v, bar.h), color, 0.6);
            }
        }
    }
    let mut y = r.y + 94.;
    if !m.until.is_empty() {
        c.caption(rect(r.x + 1., y, 49., 17.), "重置");
        countdown(c, rect(r.max_x() - 91., y, 89., 17.), m, Right);
        y += 18.;
    }
    for win in e.limits.iter().skip(1) {
        c.caption(
            rect(
                r.x + 1.,
                y,
                if win.until.is_empty() { r.w - 53. } else { 49. },
                22.,
            ),
            &win.label,
        );
        countdown(c, rect(r.x + 51., y, r.w - 100., 22.), win, Center);
        c.text(
            rect(r.max_x() - 48., y, 46., 22.),
            &win.amount,
            Number,
            13.,
            e.tone(t, win),
            Right,
        );
        y += 22.;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const NOW: i64 = 1_798_761_600;

    fn scene(t: Theme, p: &Panel, rows: Value, h: f64) -> Scene {
        p.scene(
            t,
            &json!({}),
            &json!({"updatedAt":"2025-01-03T00:00:00Z","providers":rows}),
            NOW,
            h,
        )
    }

    fn text(s: &Scene, value: &str) -> bool {
        s.paint
            .iter()
            .any(|p| matches!(p, Paint::Text(_,v,..) if v.contains(value)))
    }

    fn overlaps(a: Rect, b: Rect) -> bool {
        a.x < b.max_x() && b.x < a.max_x() && a.y < b.max_y() && b.y < a.max_y()
    }

    #[test]
    fn overnight_amount_has_a_qualifier_in_each_theme() {
        for style in Style::ALL {
            let row = json!({"id":"trae","status":"ok","metrics":[{"kind":"credit","value":50,"label":"积分"}]});
            for (adjustment, expected) in [(20., "今日约 −25"), (0., "今日 −25"), (26., "今日 −25")]
            {
                let spent = json!({"trae":25,"overnight":{"trae":adjustment}});
                let e = Entry::build(
                    &row,
                    &json!({}),
                    Theme::new(style, false),
                    NOW,
                    &spent,
                    None,
                );
                assert!(e.caption.contains(expected), "{}", e.caption);
            }
        }
    }
    #[test]
    fn errors_route_to_the_relevant_recovery_without_echoing_responses() {
        for style in Style::ALL {
            for (id, status, reason, action) in [
                (
                    "doubao",
                    "error",
                    "未授权屏幕录制，请检查系统设置",
                    Action::Open("screen-access".into()),
                ),
                (
                    "doubao",
                    "error",
                    "请展开豆包侧栏的可用额度",
                    Action::Open("doubao".into()),
                ),
                (
                    "codex",
                    "error",
                    "连接超时，请稍后刷新",
                    Action::single("codex"),
                ),
                (
                    "deepseek",
                    "error",
                    "请求过于频繁，请稍后刷新",
                    Action::Settings(4),
                ),
                (
                    "opencode",
                    "error",
                    "代理地址无效，请检查设置",
                    Action::Settings(4),
                ),
                (
                    "opencode",
                    "error",
                    "Go 额度访问受限",
                    Action::Account("opencode".into()),
                ),
                (
                    "opencode",
                    "error",
                    "Go 密钥无效",
                    Action::Account("opencode".into()),
                ),
                (
                    "claude",
                    "unconfigured",
                    "请在服务与账户连接 Claude Code",
                    Action::Account("claude".into()),
                ),
                (
                    "codex",
                    "error",
                    "登录已过期，请在服务与账户重新连接",
                    Action::Account("codex".into()),
                ),
                (
                    "workbuddy",
                    "error",
                    "服务暂时不可用（HTTP 503）",
                    Action::single("workbuddy"),
                ),
                (
                    "trae",
                    "error",
                    "请确认 Trae 版本",
                    Action::Account("trae".into()),
                ),
                (
                    "demo",
                    "error",
                    "额度文件格式有误",
                    Action::Account("demo".into()),
                ),
            ] {
                let rows = json!([{"id":id,"name":"Demo","status":status,"error":format!("{reason} fixture-private-row")}]);
                let s = scene(Theme::new(style, false), &Panel::default(), rows, 720.);
                assert!(
                    s.targets.iter().any(|b| b.action == action),
                    "{id} {style:?} {reason}"
                );
                assert!(!format!("{s:?}").contains("fixture-private-row"));
            }
        }
    }

    #[test]
    fn one_week_is_one_row_and_old_sample_never_pretends_to_be_today() {
        for style in Style::ALL {
            let rows = json!([{"id":"codex","status":"ok","plan":"Pro 200","subscriptionUntil":"2024-12-25",
                "sampledAt":"2025-01-03T00:00:00Z","metrics":[{"label":"本周","kind":"percent","remainingPercent":43}]}]);
            let s = scene(Theme::new(style, true), &Panel::default(), rows, 720.);
            assert!(text(&s, "43%") && text(&s, "本周"));
            assert!(!text(&s, "12/25 到期"));
            assert!(text(&s, "2025"));
            assert!(!s
                .targets
                .iter()
                .any(|b| matches!(b.action, Action::Expand(_))));
            assert!(s
                .targets
                .iter()
                .any(|b| matches!(b.action, Action::Reorder(..))));
            assert!(!s.paint.iter().any(|p| matches!(p, Paint::Ring(..))));
        }
    }

    #[test]
    fn expand_keeps_equal_values_with_different_meanings_and_separate_drag_targets() {
        for style in Style::ALL {
            for dark in [true, false] {
                let rows = json!([
                    {"id":"codex","status":"ok","metrics":[{"kind":"percent","label":"本周","remainingPercent":42},
                      {"kind":"text","label":"专属额度","value":"42%"}]},
                    {"id":"opencode","status":"ok","metrics":[{"kind":"percent","label":"5 小时","remainingPercent":99},{"kind":"percent","label":"本周","remainingPercent":25},{"kind":"percent","label":"本月","remainingPercent":48}]}
                ]);
                let t = Theme::new(style, dark);
                let s = scene(
                    t,
                    &Panel {
                        expanded: Some("codex".into()),
                        ..Default::default()
                    },
                    rows,
                    740.,
                );
                assert!(text(&s, "专属额度"));
                assert_eq!(
                    s.targets
                        .iter()
                        .filter(|b| matches!(b.action, Action::Reorder(..)))
                        .count(),
                    2
                );
                assert_eq!(
                    s.targets
                        .iter()
                        .filter(|b| matches!(b.action, Action::Expand(..)))
                        .count(),
                    1
                );
                for (i, b) in s.targets.iter().enumerate() {
                    assert!(!s.targets[..i]
                        .iter()
                        .any(|other| overlaps(b.rect, other.rect)));
                }
                assert!(text(&s, "5 小时") && text(&s, "本周") && text(&s, "本月"));
            }
        }
    }

    #[test]
    fn doubao_only_has_no_claim_control_with_a_legacy_opt_in() {
        let cfg = json!({"providers":{"doubao":{"enabled":true,"cookie":"<fixture>"}},"checkin":{"doubao":{"enabled":true}}});
        let snapshot = json!({"providers":[{"id":"doubao","name":"豆包","status":"ok","metrics":[{"kind":"credit","value":100,"label":"额度"}]}]});
        let scene =
            Panel::default().scene(Theme::new(Style::Forest, false), &cfg, &snapshot, NOW, 740.);
        assert!(!scene
            .targets
            .iter()
            .any(|b| matches!(b.action, Action::Checkin | Action::Settings(3))));
    }

    #[test]
    fn all_hidden_has_manage_action_and_no_unavailable_checkin() {
        let s = Panel::default().scene(
            Theme::new(Style::Forest, false),
            &json!({"hiddenProviders":["codex"]}),
            &json!({"providers":[{"id":"codex","status":"ok","metrics":[]}]}),
            NOW,
            740.,
        );
        assert!(s.targets.iter().any(|b| b.action == Action::Settings(2)));
        assert!(!s.targets.iter().any(|b| b.action == Action::Checkin));
    }

    #[test]
    fn simultaneous_resets_and_quota_values_have_distinct_space_in_all_themes() {
        let sample = DateTime::from_timestamp(NOW, 0).unwrap().to_rfc3339();
        let rows = json!([{"id":"codex","status":"ok","sampledAt":sample, "metrics":[
            {"kind":"percent","label":"5 小时","remainingPercent":80,"resetAt":(NOW+9000)*1000},
            {"kind":"percent","label":"本周","remainingPercent":30,"resetAt":(NOW+9000)*1000},
            {"kind":"percent","label":"本月","remainingPercent":10,"resetAt":(NOW+9000)*1000}
        ]},{"id":"opencode","status":"ok","sampledAt":sample,"metrics":[
            {"kind":"percent","label":"本周","remainingPercent":80}]}]);
        for style in Style::ALL {
            for dark in [true, false] {
                let t = Theme::new(style, dark);
                let s = scene(t, &Panel::default(), rows.clone(), 640.);
                assert_eq!(
                    s.paint
                        .iter()
                        .filter(|p| matches!(p, Paint::Text(_,v,..) if v=="2h 30m"))
                        .count(),
                    3
                );
                let mut boxes = vec![];
                for paint in &s.paint {
                    if let Paint::Text(r, v, ..) = paint {
                        if matches!(
                            v.as_str(),
                            "本周" | "本月" | "5 小时" | "80%" | "30%" | "10%" | "2h 30m"
                        ) {
                            assert!(!boxes.iter().any(|b| overlaps(*b, *r)), "{style:?} {v}");
                            boxes.push(*r)
                        }
                    }
                }
                for expected in [t.healthy, t.red, t.amber] {
                    assert!(s.paint.iter().any(|p|matches!(p,Paint::Box(_,v,_)|Paint::Ring(_,v,..)|Paint::Text(_,_,Number,_,v,_) if *v==expected)));
                }
                assert!(!s
                    .targets
                    .iter()
                    .any(|b| matches!(b.action, Action::Expand(_))));
            }
        }
    }

    #[test]
    fn long_detail_lists_stay_on_screen_and_each_item_is_reachable() {
        let mut metrics = vec![json!({"kind":"credit","label":"余额","value":1200})];
        for k in 0..21 {
            metrics.push(json!({"kind":"text","label":format!("子项{k:02}"),"value":"有可用余额"}));
        }
        let rows = json!([{"id":"workbuddy","status":"ok","metrics":metrics},{"id":"trae","status":"ok","metrics":[{"kind":"credit","label":"积分","value":300}]}]);
        for style in Style::ALL {
            let mut count = 0;
            let mut panel = Panel {
                expanded: Some("workbuddy".into()),
                ..Default::default()
            };
            for page in 0..12 {
                panel.page = page;
                let s = scene(Theme::new(style, false), &panel, rows.clone(), 400.);
                assert!(s.height <= 400., "{style:?} {}", s.height);
                assert_eq!(s.page_after(-1), page.checked_sub(1));
                count += s
                    .paint
                    .iter()
                    .filter(|p| matches!(p,Paint::Text(_,v,..) if v.contains("子项")))
                    .count();
                if !s
                    .targets
                    .iter()
                    .any(|b| b.enabled && b.action == Action::Page(1))
                {
                    break;
                }
            }
            assert_eq!(count, 21);
        }
    }

    #[test]
    fn caption_hides_internal_names_and_second_copy_of_single_amount() {
        let rows = json!([{"id":"codex","name":"Codex","status":"ok","plan":"prolite","metrics":[{"label":"本周","kind":"percent","remainingPercent":34}]},{"id":"doubao","status":"ok","metrics":[{"kind":"credit","label":"可用额度","value":6397,"detail":"赠送 6397"}]}]);
        for style in Style::ALL {
            let s = scene(
                Theme::new(style, false),
                &Panel::default(),
                rows.clone(),
                730.,
            );
            assert!(text(&s, "Pro 100"));
            assert!(!text(&s, "prolite") && !text(&s, "赠送 6397"));
            assert!(text(&s, "6,397") && text(&s, "赠送额度"));
            assert!(!s
                .targets
                .iter()
                .any(|b| matches!(b.action, Action::Expand(_))));
        }
    }
    #[test]
    fn credit_breakdown_survives_a_balance_equal_to_one_of_the_parts() {
        let rows = json!([{"id":"deepseek","status":"ok","metrics":[{"kind":"credit","label":"余额","value":0.26,"currency":"CNY","detail":"赠金 ¥0.00 · 充值 ¥0.26"}]}]);
        let s = scene(
            Theme::new(Style::Forest, false),
            &Panel {
                expanded: Some("deepseek".into()),
                ..Default::default()
            },
            rows,
            640.,
        );
        assert!(text(&s, "赠金") && text(&s, "充值"));
    }

    #[test]
    fn exhausted_ring_and_long_scoped_periods_remain_readable() {
        let sample = DateTime::from_timestamp(NOW, 0).unwrap().to_rfc3339();
        let label = "代码审查与文档生成共享额度 · 本周";
        let rows = json!([{"id":"codex","status":"warn","sampledAt":sample,"metrics":[
            {"kind":"percent","label":"本周","remainingPercent":0},
            {"kind":"percent","label":label,"remainingPercent":64},
            {"kind":"percent","label":"5 小时","remainingPercent":78}
        ]}]);
        for style in Style::ALL {
            let t = Theme::new(style, true);
            let s = scene(
                t,
                &Panel {
                    expanded: Some("codex".into()),
                    ..Default::default()
                },
                rows.clone(),
                640.,
            );
            assert!(
                s.paint.iter().any(
                    |p| matches!(p,Paint::Text(_,v,Number,_,color,_) if v=="0%" && *color==t.red)
                ),
                "{style:?}"
            );
            if style == Style::Glass {
                assert!(s.paint.iter().any(|p|matches!(p,Paint::Ring(_,color,progress,_) if *color==t.red && *progress==0.)));
            }
            assert!(s.paint.iter().any(|p| matches!(p,Paint::Text(r,v,_,size,..) if v.contains(label) && visual_width(v,*size)<=r.w)), "{style:?}");
        }
    }

    #[test]
    fn switch_icon_is_only_for_visible_multi_account_services() {
        let accounts = json!([{"id":"a","label":"fixture-private-one"},{"id":"b","label":"fixture-private-two"}]);
        let multi = json!({"providers":{"codex":{"accounts":accounts},"opencode":{"accounts":accounts},"trae":{"accounts":accounts},"doubao":{"accounts":accounts},"claude":{"accounts":accounts},"deepseek":{"accounts":accounts,"enabled":false}},"hiddenProviders":["claude"]});
        let one = json!({"providers":{"codex":{"accounts":[accounts[0]]},"opencode":{"accounts":[accounts[1]]},"trae":{"accounts":[null,accounts[0]]}},"hiddenProviders":["claude","deepseek"]});
        let baseline = json!({"hiddenProviders":["claude","deepseek"]});
        let snap = json!({"providers":[
            {"id":"codex","status":"ok","metrics":[{"kind":"percent","label":"本周","remainingPercent":40},{"kind":"text","label":"重置券","value":"2"}]},
            {"id":"opencode","status":"ok","metrics":[{"kind":"percent","label":"本周","remainingPercent":80}]},
            {"id":"trae","status":"error","error":"网络超时"},
            {"id":"doubao","status":"ok","metrics":[{"kind":"credit","label":"余额","value":123}]},
            {"id":"claude","status":"ok","metrics":[{"kind":"percent","label":"本周","remainingPercent":30}]},
            {"id":"deepseek","status":"ok","metrics":[{"kind":"credit","label":"余额","value":1}]}
        ]});
        for style in Style::ALL {
            for dark in [false, true] {
                let panel = Panel {
                    expanded: Some("codex".into()),
                    ..Default::default()
                };
                let draw = |cfg| panel.scene(Theme::new(style, dark), cfg, &snap, NOW, 840.);
                let normal = draw(&baseline);
                assert_eq!(draw(&one), normal);
                let s = draw(&multi);
                assert_eq!(s.height, normal.height);
                assert!(!format!("{s:?}").contains("fixture-private"));
                assert_eq!(
                    s.targets
                        .iter()
                        .filter(|b| matches!(b.action, Action::Account(_)))
                        .count(),
                    3,
                    "{style:?}"
                );
                assert!(s.targets.iter().any(|b| b.action == Action::single("trae")));
                assert!(s
                    .targets
                    .iter()
                    .any(|b| b.action == Action::Expand("codex".into())));
                for id in ["codex", "opencode", "trae"] {
                    let action = Action::Account(id.into());
                    let target = s.targets.iter().find(|b| b.action == action).unwrap();
                    assert!(
                        target.kind == Native::Button
                            && target.enabled
                            && target.label.contains("切换")
                            && !target.hint.is_empty()
                    );
                    let mark = s
                        .paint
                        .iter()
                        .find_map(|p| match p {
                            Paint::Mark(r, key, _) if key == id => Some(*r),
                            _ => None,
                        })
                        .unwrap();
                    assert_eq!(
                        s.paint
                            .iter()
                            .find(|p| matches!(p,Paint::Mark(_,key,_) if key==id)),
                        normal
                            .paint
                            .iter()
                            .find(|p| matches!(p,Paint::Mark(_,key,_) if key==id))
                    );
                    assert!(target.rect.x <= mark.x && target.rect.max_x() >= mark.max_x());
                    assert!(s.paint.iter().any(|p|matches!(p,Paint::Icon(r,sym,_) if sym=="arrow.left.arrow.right"&&overlaps(*r,target.rect))));
                    let drag = s
                        .targets
                        .iter()
                        .find(|b| matches!(&b.action,Action::Reorder(k,_) if k==id))
                        .unwrap();
                    assert!(drag.kind == Native::Move && drag.rect.mid_y() == mark.mid_y());
                }
                for (i, b) in s.targets.iter().enumerate() {
                    assert!(b.rect.x >= 0. && b.rect.max_x() <= s.width);
                    assert!(
                        !s.targets[..i]
                            .iter()
                            .any(|other| overlaps(b.rect, other.rect)),
                        "{style:?} {}",
                        b.label
                    );
                }
            }
        }
    }

    #[test]
    fn cached_failure_preserves_quota_and_uses_only_vetted_recovery_actions() {
        let cfg = json!({"providers":{"codex":{"accounts":[{"id":"a"},{"id":"b"}]}}});
        for style in Style::ALL {
            for (id, error, reason, action) in [
                (
                    "doubao",
                    "缺少屏幕录制权限",
                    "缺少屏幕录制权限",
                    Action::Open("screen-access".into()),
                ),
                (
                    "doubao",
                    "请展开豆包侧栏",
                    "请展开豆包侧栏",
                    Action::Open("doubao".into()),
                ),
                (
                    "doubao",
                    "登录已失效",
                    "登录已失效",
                    Action::Account("doubao".into()),
                ),
                (
                    "doubao",
                    "请求过于频繁",
                    "请求过于频繁",
                    Action::Settings(4),
                ),
                (
                    "codex",
                    "检查网络与代理",
                    "检查网络与代理",
                    Action::Settings(4),
                ),
                ("codex", "连接超时", "连接超时", Action::single("codex")),
                (
                    "codex",
                    "缺少屏幕录制权限 fixture-private",
                    "暂时无法读取",
                    Action::single("codex"),
                ),
            ] {
                let metric = if id == "codex" {
                    json!({"kind":"percent","label":"本周","remainingPercent":46})
                } else {
                    json!({"kind":"credit","label":"可用额度","value":137})
                };
                let snap = json!({"providers":[{"id":id,"status":"ok","cached":true,"refreshError":error,"metrics":[metric,{"kind":"text","label":"附加额度","value":"4"}]}, {"id":"trae","status":"ok","metrics":[{"kind":"credit","label":"积分","value":300}]}]});
                let panel = Panel {
                    expanded: Some(id.into()),
                    ..Default::default()
                };
                let s = panel.scene(Theme::new(style, true), &cfg, &snap, NOW, 740.);
                assert!(
                    text(&s, "缓存")
                        && text(&s, "附加额度")
                        && text(&s, if id == "codex" { "46%" } else { "137" })
                );
                assert!(text(&s, reason), "{style:?} {id} {reason}");
                assert!(s.targets.iter().any(|b| b.enabled && b.action == action));
                assert!(!format!("{s:?}").contains("fixture-private"));
                for (i, b) in s.targets.iter().enumerate() {
                    assert!(
                        !s.targets[..i]
                            .iter()
                            .any(|other| overlaps(b.rect, other.rect)),
                        "{style:?} {}",
                        b.label
                    );
                }
            }
        }
    }
}
