//! Settings are assembled one page at a time. A service's status, visibility,
//! ordering and account actions share one row. No geometry is derived from a label.
use crate::accounts::{connection_state, Connection};
use crate::view::{Align::*, Face::*, *};
use aqb_services::{checkin_status, display_order};
use serde_json::{json, Value};

pub const SIZE: (f64, f64) = (792., 584.);
pub const AUTOMATION_TAB: usize = 3;
pub const TABS: [(&str, &str); 5] = [
    ("外观与菜单栏", "paintpalette"),
    ("通知与分级", "bell"),
    ("服务与账户", "person.2"),
    ("自动化", "clock.arrow.circlepath"),
    ("运行与关于", "gearshape"),
];
const LEFT: f64 = 28.;
const W: f64 = SIZE.0 - 2. * LEFT;
const L: f64 = LEFT + 20.;
const R: f64 = SIZE.0 - L;
const BTN: f64 = 116.;
const HEIGHT: f64 = 32.;
// Fit a ninth row without shrinking the 32 pt controls. Keep later pages
// balanced so a lone service never sits on an otherwise empty page.
const PAGE: usize = 9;
fn page_size(total: usize) -> usize {
    total.div_ceil(total.div_ceil(PAGE).max(1)).max(1)
}
pub fn page_for_service(patch: &Value, id: &str) -> Option<usize> {
    let ids = items(&patch["providerOrder"]);
    Some(ids.iter().position(|item| item == id)? / page_size(ids.len()))
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

#[derive(Default)]
pub struct Settings {
    pub tab: usize,
    pub page: usize,
    pub notification: Value,
    pub login: Value,
    pub reminder: Option<u8>,
    pub screen: Option<bool>,
    pub custom_proxy: bool,
    pub probes: Value,
    pub diagnostics: Value,
    pub message: String,
    pub error: bool,
    pub checking: bool,
    pub isolated: bool,
    pub config_label: String,
}
// A registered app awaiting approval cannot be enabled by registering again.
pub fn login_enabled(login: &Value) -> Option<bool> {
    if login["requiresApproval"] == true {
        return None;
    }
    match (text(&login["status"]), login["enabled"].as_bool()) {
        ("enabled", Some(true)) => Some(true),
        ("notRegistered", Some(false)) => Some(false),
        _ => None,
    }
}
pub fn is_hidden(cfg: &Value, id: &str) -> bool {
    items(&cfg["hiddenProviders"]).iter().any(|v| v == id)
}
pub fn toggle_hidden(cfg: &Value, id: &str) -> Value {
    let mut ids = items(&cfg["hiddenProviders"]).to_vec();
    if is_hidden(cfg, id) {
        ids.retain(|v| v != id)
    } else {
        ids.push(json!(id))
    }
    json!({"hiddenProviders":ids})
}
pub fn reorder(cfg: &Value, snap: &Value, id: &str, n: i32, visible: bool) -> Option<Value> {
    let mut order = display_order(cfg, snap);
    // Never change hidden positions when dragging inside the quota popup.
    let slots = order
        .iter()
        .enumerate()
        .filter_map(|(i, k)| {
            let movable = !visible
                || (!is_hidden(cfg, k)
                    && cfg["providers"][k]["enabled"] != false
                    && items(&snap["providers"])
                        .iter()
                        .any(|v| v["id"] == k.as_str() && v["status"] != "disabled"));
            movable.then_some(i)
        })
        .collect::<Vec<_>>();
    let from = slots.iter().position(|&i| order[i] == id)?;
    let to = (from as i64 + i64::from(n)).clamp(0, slots.len().saturating_sub(1) as i64) as usize;
    if from == to {
        return None;
    }
    if from < to {
        for i in from..to {
            order.swap(slots[i], slots[i + 1]);
        }
    } else {
        for i in (to..from).rev() {
            order.swap(slots[i], slots[i + 1]);
        }
    }
    Some(json!({"providerOrder":order}))
}
fn box_at(y: f64, h: f64) -> Rect {
    rect(LEFT, y, W, h)
}
fn row(y: f64, h: f64) -> Rect {
    rect(L, y, R - L, h)
}
fn right(r: Rect, w: f64) -> Rect {
    rect(r.max_x() - w, r.mid_y() - HEIGHT / 2., w, HEIGHT)
}
fn divider(c: &mut Scene, y: f64) {
    c.line(L, y, R - L)
}
fn heading(c: &mut Scene, y: f64, title: &str) {
    c.text(
        rect(LEFT + 2., y, W, 23.),
        title,
        Strong,
        14.,
        c.theme.ink,
        Left,
    );
}
fn title(c: &mut Scene, r: Rect, label: &str) {
    c.text(
        rect(r.x, r.y, 240., r.h),
        label,
        Medium,
        14.,
        c.theme.ink,
        Left,
    );
}
fn pair(c: &mut Scene, r: Rect, main: &str, caption: &str) {
    c.text(
        rect(r.x, r.mid_y() - 21., r.w - 105., 21.),
        main,
        Medium,
        14.,
        c.theme.ink,
        Left,
    );
    c.caption(rect(r.x, r.mid_y() + 1., r.w - 105., 21.), caption);
}
fn select(c: &mut Scene, r: Rect, label: &str, value: &str, action: Action) {
    c.fill(r, c.theme.wash, 7.);
    c.text(
        rect(r.x + 10., r.y, r.w - 30., r.h),
        value,
        Medium,
        13.,
        c.theme.accent,
        Left,
    );
    c.icon(
        rect(r.max_x() - 23., r.mid_y() - 5.5, 12., 11.),
        "chevron.down",
        c.theme.accent,
    );
    c.hit(r, format!("{label}，{value}"), action);
}
fn segments(c: &mut Scene, r: Rect, key: &str, active: &str, options: &[(&str, &str)]) {
    let t = c.theme;
    c.fill(r, t.wash, 8.);
    let w = (r.w - 4.) / options.len() as f64;
    for (i, (label, value)) in options.iter().enumerate() {
        let sub = rect(r.x + 2. + w * i as f64, r.y + 2., w, r.h - 4.);
        let on = *value == active;
        if on {
            c.fill(sub, t.accent, 6.);
        }
        c.text(
            sub,
            *label,
            if on { Strong } else { Medium },
            13.,
            if on { t.accent.contrast() } else { t.accent },
            Center,
        );
        c.hit(
            sub,
            if on {
                format!("{label}，已选择")
            } else {
                label.to_string()
            },
            Action::set(key, *value),
        );
    }
}
fn slider(
    c: &mut Scene,
    r: Rect,
    key: &str,
    label: &str,
    value: f64,
    (min, max, step): (f64, f64, f64),
) {
    c.hit(r, format!("{label}滑块"), Action::None).kind = Native::Slider {
        key: key.into(),
        value,
        min,
        max,
        step,
    };
}
fn numeric(c: &mut Scene, r: Rect, key: &str, label: &str, value: f64) {
    c.fill(r, c.theme.paper, 7.);
    c.outline(r, c.theme.line, 7., 1.);
    c.hit(r, label, Action::None).kind = Native::Edit {
        key: key.to_string(),
        text: number(value, 2).replace(',', ""),
        placeholder: String::new(),
        secret: false,
        numeric: true,
    }
}
fn palette(c: &mut Scene, r: Rect) {
    let t = c.theme;
    title(c, r, "额度颜色");
    for (i, (key, name, color)) in [
        ("healthyColor", "充足", t.healthy),
        ("warningColor", "警戒", t.amber),
        ("dangerColor", "危险", t.red),
    ]
    .iter()
    .enumerate()
    {
        let b = rect(R - BTN - 316. + i as f64 * 104., r.mid_y() - 16., 92., 32.);
        c.caption(rect(b.x, b.y, 33., 32.), *name);
        let swatch = rect(b.x + 35., b.y + 3., 40., 26.);
        c.fill(swatch, *color, 6.);
        c.outline(swatch, t.ink.mix(*color, 0.15), 6., 0.6);
        c.hit(b, format!("{name}颜色"), Action::Color(key.to_string()))
            .hint = format!("#{:06X}", color.0);
    }
    c.button(right(r,BTN),"恢复主题色",Action::Patch(json!({"style.customColors.healthyColor":false,"style.customColors.warningColor":false,"style.customColors.dangerColor":false,"style.healthyColor":"","style.warningColor":"","style.dangerColor":""})),false)
}
impl Settings {
    pub fn scene(&self, t: Theme, cfg: &Value, snap: &Value, now: i64) -> Scene {
        let (width, height) = SIZE;
        let mut c = Scene::new(width, height, t);
        let w = (W - 4. * 6.) / 5.;
        for (idx, (title, symbol)) in TABS.iter().enumerate() {
            let b = rect(LEFT + idx as f64 * (w + 6.), 17., w, 37.);
            let on = idx == self.tab;
            let ink = if on { t.accent.contrast() } else { t.muted };
            if on {
                c.fill(b, t.accent, 8.);
            }
            let x = b.mid_x() - (title.chars().count() as f64 * 14. + 24.) / 2.;
            c.icon(rect(x, b.mid_y() - 8., 16., 16.), symbol, ink);
            c.text(
                rect(x + 23., b.y, b.max_x() - x - 25., b.h),
                *title,
                if on { Strong } else { Medium },
                14.,
                ink,
                Left,
            );
            let target = c.hit(b, *title, Action::Settings(idx));
            target.hint = format!("{title}   ⌘{}", idx + 1);
        }
        match self.tab {
            1 => self.alerts(&mut c, cfg),
            2 => self.services(&mut c, cfg, snap),
            AUTOMATION_TAB => self.automate(&mut c, cfg, now),
            4 => self.about(&mut c, cfg),
            _ => self.appearance(&mut c, cfg, snap),
        }
        let status = if !self.message.is_empty() {
            self.message.as_str()
        } else if self.isolated {
            "预览模式 · 不会修改正式配置"
        } else {
            ""
        };
        c.text(
            rect(LEFT, height - 31., W, 22.),
            status,
            Body,
            12.,
            if self.error { t.red } else { t.muted },
            Left,
        );
        c
    }
    fn appearance(&self, c: &mut Scene, cfg: &Value, snap: &Value) {
        let t = c.theme;
        let w = (W - 36.) / 4.;
        for (i, style) in Style::ALL.into_iter().enumerate() {
            let sample = Theme::new(style, t.dark);
            let b = rect(LEFT + i as f64 * (w + 12.), 76., w, 96.);
            let on = t.style == style;
            c.fill(b, sample.surface, sample.radius);
            c.outline(
                b,
                if on { t.accent } else { t.line },
                sample.radius,
                if on { 1.8 } else { 1. },
            );
            c.text(
                rect(b.x + 15., b.y + 9., w - 40., 26.),
                style.label(),
                Title,
                15.,
                sample.ink,
                Left,
            );
            if on {
                c.icon(
                    rect(b.max_x() - 30., b.y + 14., 16., 16.),
                    "checkmark.circle.fill",
                    t.accent,
                );
            }
            let a = sample.accent;
            let mx = b.x + 16.;
            let y = b.y + 48.;
            match style {
                Style::Forest => {
                    c.mark(rect(mx, y + 2., 25., 25.), "codex", a);
                    for j in 0..3 {
                        let x = mx + 40. + j as f64 * 37.;
                        c.fill(rect(x, y + 6., 20., 6.), sample.ink, 3.);
                        c.fill(rect(x, y + 19., 29., 4.), sample.line, 2.);
                        c.fill(rect(x, y + 19., [20., 28., 14.][j], 4.), a, 2.);
                    }
                }
                Style::Ink => {
                    for j in 0..2 {
                        let y = y - 1. + j as f64 * 18.;
                        c.fill(rect(mx, y, 44., 6.), sample.muted, 2.);
                        c.fill(rect(mx + 109., y, 32., 6.), a, 2.);
                        c.fill(rect(mx, y + 12., w - 32., 0.7), sample.line, 0.);
                    }
                    c.fill(rect(mx + 71., y - 21., 11., 11.), sample.red, 2.);
                }
                Style::Glass => {
                    for j in 0..2 {
                        let r = rect(mx + 36. * j as f64, y, 28., 28.);
                        c.paint.push(Paint::Ring(r, sample.line, 1., 3.));
                        c.paint
                            .push(Paint::Ring(r, a, if j == 0 { 0.71 } else { 0.42 }, 3.));
                    }
                    for j in 0..2 {
                        let line = rect(mx + 77., y + 6. + j as f64 * 13., 64., 4.);
                        c.fill(line, sample.line, 2.);
                        c.fill(rect(line.x, line.y, [35., 51.][j], 4.), a, 2.);
                    }
                }
                Style::Clay => {
                    for j in 0..2 {
                        let x = mx + j as f64 * 79.;
                        c.fill(rect(x, y + 2., 31., 9.), sample.ink, 2.);
                        for k in 0..8 {
                            c.fill(
                                rect(x + 8. * k as f64, y + 19., 6.5, 7.),
                                if k < 5 + j { a } else { sample.line },
                                0.5,
                            );
                        }
                    }
                }
            }
            c.hit(
                b,
                format!("{}主题{}", style.label(), if on { "，已选择" } else { "" }),
                Action::set("designTheme", style.key()),
            );
        }
        c.card(box_at(186., 58.));
        let r = row(186., 58.);
        title(c, r, "明暗外观");
        segments(
            c,
            right(r, 318.),
            "appearance",
            text(&cfg["appearance"]),
            &[("跟随系统", "system"), ("浅色", "light"), ("深色", "dark")],
        );
        heading(c, 263., "菜单栏");
        let fixed = cfg["menuBarMode"] == "fixed";
        c.card(box_at(291., if fixed { 164. } else { 112. }));
        let r = row(291., 56.);
        title(c, r, "显示方式");
        segments(
            c,
            right(r, 318.),
            "menuBarMode",
            text(&cfg["menuBarMode"]),
            &[
                ("最近使用", "auto"),
                ("固定服务", "fixed"),
                ("额度优先", "merged"),
            ],
        );
        let mut y = 347.;
        divider(c, y);
        if fixed {
            let r = row(y, 52.);
            title(c, r, "固定的服务");
            let choices: Vec<(String, Value)> = display_order(cfg, snap)
                .into_iter()
                .filter(|k| !is_hidden(cfg, k) && cfg["providers"][k]["enabled"] != false)
                .map(|k| {
                    (
                        aqb_providers::feed_name(snap, &k)
                            .unwrap_or_else(|| caption_name(&k))
                            .into(),
                        json!(k),
                    )
                })
                .collect::<Vec<_>>();
            let selected = choices
                .iter()
                .find(|(_, id)| id == &cfg["menuBarProvider"])
                .map(|(s, _)| s.as_str())
                .unwrap_or(if choices.is_empty() {
                    "请先显示服务"
                } else {
                    "请重新选择"
                })
                .to_owned();
            select(
                c,
                right(r, 152.),
                "固定的服务",
                &selected,
                Action::Choice("menuBarProvider".into(), choices),
            );
            y += 52.;
            divider(c, y)
        }
        let r = row(y, 56.);
        title(c, r, "图标大小");
        let v = cfg["menuBarIconScaleFactor"].as_f64().unwrap_or(1.);
        slider(
            c,
            rect(R - 434., r.mid_y() - 14., 236., 28.),
            "menuBarIconScaleFactor",
            "图标大小",
            v,
            (0.5, 1.5, 0.01),
        );
        c.text(
            rect(R - 188., r.y, 62., 56.),
            format!("{v:.2}×"),
            Digit,
            13.,
            t.ink,
            Center,
        );
        c.button(
            right(r, BTN),
            "恢复默认",
            Action::set("menuBarIconScaleFactor", 1.),
            false,
        );
        let p = y + 70.;
        c.card(box_at(p, 60.));
        palette(c, row(p, 60.));
    }

    fn alerts(&self, c: &mut Scene, cfg: &Value) {
        let t = c.theme;
        heading(c, 71., "通知");
        c.card(box_at(101., 98.));
        let r = row(101., 49.);
        title(c, r, "低额度通知");
        c.toggle(
            right(r, 42.),
            "低额度通知",
            cfg["notifications"]["enabled"] == true,
            Action::Toggle("notifications.enabled".into()),
        );
        divider(c, 150.);
        let r = row(150., 49.);
        title(c, r, "通知权限");
        let mut status = text(&self.notification["statusText"]).to_owned();
        if self.notification["enabled"] == true
            && self.notification["presentation"] == "未开启弹出提示"
        {
            status.push_str(" · 未开启弹出提示");
        }
        let s = status.as_str();
        let reserve = if self.notification["enabled"] == true {
            2. * (BTN + 10.)
        } else {
            BTN + 12.
        };
        if self.notification["enabled"] == true {
            c.button(
                rect(R - 2. * BTN - 10., r.mid_y() - HEIGHT / 2., BTN, HEIGHT),
                "测试通知",
                Action::TestNotification,
                false,
            );
        }
        c.label_right(
            rect(L + 210., r.y, R - L - 210. - reserve, r.h),
            if s.is_empty() {
                if self.isolated {
                    "预览中未查询"
                } else {
                    "正在读取"
                }
            } else {
                s
            },
        );
        let ask = matches!(
            text(&self.notification["status"]),
            "notDetermined" | "unknown" | ""
        );
        c.button(
            right(r, BTN),
            if ask { "允许通知" } else { "系统设置" },
            Action::Notify,
            false,
        );
        heading(c, 216., "订阅剩余额度");
        c.card(box_at(246., 104.));
        for (i, (key, label, symbol, v, tone, min, max)) in [
            (
                "style.warningPercent",
                "警戒阈值",
                "exclamationmark.triangle",
                t.warning,
                t.amber,
                2.,
                99.,
            ),
            (
                "style.dangerPercent",
                "危险阈值",
                "exclamationmark.octagon",
                t.danger,
                t.red,
                1.,
                t.warning - 1.,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let r = row(246. + i as f64 * 52., 52.);
            if i > 0 {
                divider(c, r.y);
            }
            c.icon(rect(L, r.mid_y() - 8., 16., 16.), symbol, tone);
            c.text(
                rect(L + 26., r.y, 160., r.h),
                format!("{label}（%）"),
                Medium,
                14.,
                t.ink,
                Left,
            );
            // Share a 1–99% axis. End the interactive range at the last
            // valid value, leaving the rest of the axis visibly inactive.
            let px = 246. / 98.;
            let x = R - 425.;
            let w = 20. + px * (max - min);
            if i > 0 {
                c.fill(rect(x + 10., r.mid_y() - 1., 246., 2.), t.line, 1.);
            }
            slider(
                c,
                rect(x + (min - 1.) * px, r.mid_y() - 14., w, 28.),
                key,
                label,
                v,
                (min, max, 0.1),
            );
            numeric(c, right(r, BTN), key, &format!("{label}，百分比"), v);
        }
        heading(c, 367., "积分与余额提醒");
        c.card(box_at(397., 150.));
        for (i, (id, unit, default)) in [
            ("trae", "积分", 200.),
            ("workbuddy", "积分", 500.),
            ("deepseek", "人民币", 5.),
        ]
        .into_iter()
        .enumerate()
        {
            let r = row(397. + i as f64 * 50., 50.);
            if i > 0 {
                divider(c, r.y);
            }
            c.mark(rect(L - 1., r.mid_y() - 11., 22., 22.), id, t.accent);
            c.text(
                rect(L + 31., r.y, 206., r.h),
                caption_name(id),
                Name,
                14.,
                t.ink,
                Left,
            );
            c.label_right(rect(R - BTN - 92., r.y, 80., r.h), unit);
            numeric(
                c,
                right(r, BTN),
                &format!("style.thresholds.{id}"),
                &format!("{} {unit}阈值", caption_name(id)),
                cfg["style"]["thresholds"][id].as_f64().unwrap_or(default),
            );
        }
    }
    fn services(&self, c: &mut Scene, cfg: &Value, snap: &Value) {
        let t = c.theme;
        let ids = display_order(cfg, snap);
        let count = ids.len().div_ceil(PAGE).max(1);
        let page = self.page.min(count - 1);
        c.page = page;
        let size = page_size(ids.len());
        let visible = ids.iter().skip(page * size).take(size).collect::<Vec<_>>();
        let h = (380. / (visible.len() as f64).max(1.)).floor().min(55.);
        let bottom = 115. + h * visible.len() as f64;
        c.card(box_at(76., bottom - 76. + 56.));
        let name_x = L + 66.;
        let state_x = L + 294.;
        let eye = (state_x + R - BTN / 2.) / 2.;
        for (x, w, title, align) in [
            (name_x, 138., "额度页顺序", Left),
            (state_x - 84., 168., "连接状态", Center),
            (eye - 26., 52., "显示", Center),
            (R - BTN, BTN, "账户与接入", Center),
        ] {
            c.text(rect(x, 76., w, 39.), title, Medium, 12., t.muted, align);
        }
        for (i, id) in visible.into_iter().enumerate() {
            let key = id.as_str();
            let r = row(115. + i as f64 * h, h);
            divider(c, r.y);
            let name = aqb_providers::feed_name(snap, key).unwrap_or_else(|| caption_name(key));
            let y = r.mid_y();
            let pos = page * size + i;
            let b = rect(L - 10., r.y, 36., r.h);
            c.icon(
                rect(b.mid_x() - 7.5, y - 7., 15., 14.),
                "line.3.horizontal",
                t.muted,
            );
            let hit = c.hit(
                b,
                format!("{name} 排序，第 {} 项", pos + 1),
                Action::Reorder(key.into(), h as i32),
            );
            hit.kind = Native::Move;
            hit.hint = if count > 1 {
                "拖到列表上方或下方可跨页，或聚焦后按 ↑ ↓"
            } else {
                "拖动排序，或聚焦后按 ↑ ↓"
            }
            .into();
            c.mark(rect(L + 31., y - 12., 24., 24.), key, t.accent);
            // Imported feeds need room for custom names. Built-ins can use that
            // space for plan names without moving the status column.
            let built_in = aqb_services::PROVIDERS.contains(&key);
            let name_w = if built_in { 96. } else { 138. };
            c.text(rect(name_x, r.y, name_w, r.h), name, Name, 15., t.ink, Left);
            let p = items(&snap["providers"]).iter().find(|v| v["id"] == key);
            let enabled = cfg["providers"][key]["enabled"] != false;
            let (state, color) = match p {
                _ if !enabled => ("已停用".to_string(), t.muted),
                Some(p) => match connection_state(p) {
                    Connection::Cached(cause) => (
                        cause.map_or_else(
                            || "上次读数".to_string(),
                            |reason| format!("{reason} · 上次读数"),
                        ),
                        t.amber,
                    ),
                    Connection::Live => {
                        let plan = plan_label(key, text(&p["plan"]));
                        (
                            if plan.is_empty() {
                                "已连接".to_owned()
                            } else {
                                format!("已连接  ·  {plan}")
                            },
                            t.muted,
                        )
                    }
                    Connection::Other("") => ("等待刷新".to_owned(), t.muted),
                    Connection::Other(reason) => (
                        reason.to_owned(),
                        match text(&p["status"]) {
                            "error" => t.red,
                            "disabled" => t.muted,
                            _ => t.amber,
                        },
                    ),
                },
                None if key == "claude"
                    && aqb_services::accounts(cfg, key)
                        .as_array()
                        .is_none_or(Vec::is_empty) =>
                {
                    ("待配置".to_string(), t.amber)
                }
                _ => ("等待刷新".to_string(), t.muted),
            };
            let needs_access = key == "doubao"
                && self.screen == Some(false)
                && text(&cfg["providers"]["doubao"]["cookie"]).is_empty();
            let status_w = if built_in && !needs_access {
                254.
            } else {
                168.
            };
            let status = rect(state_x - status_w / 2., r.y, status_w, r.h);
            c.text(status, &state, Medium, 13., color, Center);
            c.note(status, format!("{name}，{state}"));
            if needs_access {
                let access = rect(status.max_x() + 3., y - 16., 56., HEIGHT);
                c.text(access, "读取权限", Medium, 12., t.accent, Center);
                c.hit(access, "豆包读取权限", Action::Open("screen-access".into()));
            }
            let show = !is_hidden(cfg, key) && enabled;
            c.toggle(
                rect(eye - 26., y - 18., 52., 36.),
                &format!("显示 {name}"),
                show,
                Action::Toggle(format!("visible.{id}")),
            );
            let action = Action::Account(id.clone());
            c.button(
                right(r, BTN),
                if key == "doubao" {
                    "配置"
                } else if built_in {
                    "账户管理"
                } else {
                    "接入目录"
                },
                action,
                false,
            );
            if let Some(button) = c.targets.last_mut() {
                button.label = format!("{name} {}", button.label);
            }
        }
        divider(c, bottom);
        let r = row(bottom, 56.);
        c.button(
            rect(L, r.mid_y() - 16., BTN, 32.),
            "接入目录",
            Action::Account("catalog".into()),
            false,
        );
        if count > 1 {
            c.tool(
                rect(332., r.mid_y() - 16., 32., 32.),
                "上一页",
                "chevron.left",
                Action::Page(-1),
                page > 0,
            );
            c.text(
                rect(364., r.mid_y() - 16., 64., 32.),
                format!("{} / {count}", page + 1),
                Digit,
                12.,
                t.muted,
                Center,
            );
            c.tool(
                rect(428., r.mid_y() - 16., 32., 32.),
                "下一页",
                "chevron.right",
                Action::Page(1),
                page + 1 < count,
            );
        }
        c.button(
            right(r, BTN),
            "恢复默认顺序",
            Action::set(
                "providerOrder",
                aqb_services::default_config()["providerOrder"].clone(),
            ),
            false,
        );
    }
    fn automate(&self, c: &mut Scene, cfg: &Value, now: i64) {
        let t = c.theme;
        let state = checkin_status(cfg, now);
        heading(c, 71., "自动签到");
        c.card(box_at(101., 151.));
        let r = row(101., 48.);
        title(c, r, "Trae 与 WorkBuddy");
        c.toggle(
            right(r, 42.),
            "Trae 与 WorkBuddy 自动签到",
            state["auto"] == true,
            Action::Toggle("checkin.auto".into()),
        );
        divider(c, 149.);
        let r = row(149., 48.);
        title(c, r, "签到时间");
        let schedule = |key: &str, optional: bool| {
            let mut list = (0..24)
                .map(|hour| (format!("每天 {hour:02}:00"), json!(hour)))
                .collect::<Vec<_>>();
            if optional {
                list.insert(0, ("不提醒".into(), Value::Null));
            }
            Action::Choice(key.into(), list)
        };
        let hour = state["hour"].as_u64().unwrap_or(9);
        select(
            c,
            right(r, BTN),
            "签到时间",
            &format!("每天 {hour:02}:00"),
            schedule("checkin.hour", false),
        );
        divider(c, 197.);
        let r = row(197., 55.);
        for (i, id) in ["trae", "workbuddy"].into_iter().enumerate() {
            let x = L + i as f64 * 240.;
            c.mark(rect(x, r.mid_y() - 11., 22., 22.), id, t.accent);
            c.text(
                rect(x + 31., r.y, 99., r.h),
                caption_name(id),
                Name,
                14.,
                t.ink,
                Left,
            );
            let v = text(&state["results"][id]);
            c.text(
                rect(x + 135., r.y, 96., r.h),
                v,
                Medium,
                12.,
                if v == "签到失败" { t.red } else { t.muted },
                Left,
            );
        }
        let done = state["completed"] == true;
        let available = state["canClaim"] == true && !self.checking;
        let pending = ["trae", "workbuddy"]
            .iter()
            .any(|id| state["results"][*id] == "结果待确认");
        c.button(
            right(r, BTN),
            if self.checking {
                "签到中"
            } else if available {
                "立即签到"
            } else if pending {
                "结果待确认"
            } else if done {
                "今日已完成"
            } else {
                "暂无可签到项"
            },
            Action::Checkin,
            available,
        );
        let b = c.targets.last_mut().unwrap();
        b.enabled = available;
        b.hint = text(&state["statusText"]).into();
        heading(c, 269., "豆包工作");
        c.card(box_at(299., 56.));
        let r = row(299., 56.);
        title(c, r, "签到提醒（北京时间）");
        let v = self
            .reminder
            .map(|h| format!("每天 {h:02}:00"))
            .unwrap_or_else(|| "不提醒".into());
        c.button(
            rect(R - 2. * BTN - 10., r.mid_y() - 16., BTN, 32.),
            "打开豆包",
            Action::Open("doubao".into()),
            false,
        );
        select(
            c,
            right(r, BTN),
            "豆包签到提醒",
            &v,
            schedule("reminder", true),
        );
        heading(c, 372., "启动");
        c.card(box_at(402., 62.));
        let r = row(402., 62.);
        if self.login["status"] == "notFound" && !text(&self.login["statusText"]).is_empty() {
            pair(c, r, "登录时启动", text(&self.login["statusText"]));
        } else {
            title(c, r, "登录时启动");
        }
        if let Some(enabled) = login_enabled(&self.login) {
            c.toggle(right(r, 42.), "登录时启动", enabled, Action::LoginItem);
        } else if self.login["status"] == "updating" {
            c.label_right(right(r, BTN), "正在更新登录项…");
        } else if self.isolated {
            c.label_right(right(r, BTN), "预览中未查询");
        } else {
            let approval = self.login["status"] == "requiresApproval"
                || self.login["requiresApproval"] == true;
            c.button(
                right(r, BTN),
                if approval {
                    "在系统设置中允许"
                } else {
                    "查看登录项设置"
                },
                Action::Open("login-items".into()),
                false,
            );
        }
    }

    fn about(&self, c: &mut Scene, cfg: &Value) {
        let t = c.theme;
        heading(c, 71., "刷新与网络");
        c.card(box_at(101., 110.));
        let r = row(101., 55.);
        title(c, r, "刷新频率");
        let interval = cfg["refreshSeconds"].as_u64().unwrap_or(300);
        let choices = [60, 300, 900, 1800]
            .into_iter()
            .map(|n| (format!("{} 分钟", n / 60), json!(n)))
            .collect();
        let value = if interval.is_multiple_of(60) {
            format!("{} 分钟", interval / 60)
        } else {
            format!("{interval} 秒")
        };
        select(
            c,
            right(r, BTN),
            "刷新频率",
            &value,
            Action::Choice("refreshSeconds".into(), choices),
        );
        divider(c, 156.);
        let r = row(156., 55.);
        title(c, r, "网络代理");
        let proxy = text(&cfg["proxy"]);
        let custom = self.custom_proxy || !matches!(proxy, "" | "auto" | "off" | "none");
        if custom {
            let field = rect(R - BTN - 317., r.mid_y() - 16., 232., 32.);
            c.fill(field, t.paper, 7.);
            c.outline(field, t.line, 7., 1.);
            // URLs may contain credentials. Always leave the stored value out of the view.
            let placeholder = if self.custom_proxy {
                "例如 http://127.0.0.1:端口"
            } else {
                "已设置，填写新地址以更换"
            };
            c.hit(field, "代理地址", Action::None).kind = Native::Edit {
                key: "proxy".into(),
                text: String::new(),
                placeholder: placeholder.into(),
                secret: true,
                numeric: false,
            };
            c.button(
                rect(field.max_x() + 7., field.y, 68., 32.),
                "应用",
                Action::Set("proxy.input".into(), Value::Null),
                false,
            );
        }
        select(
            c,
            right(r, BTN),
            "网络代理",
            if custom {
                "自定义地址"
            } else if matches!(proxy, "off" | "none") {
                "关闭代理"
            } else {
                "跟随系统"
            },
            options(
                "proxy",
                &[
                    ("跟随系统", "auto"),
                    ("关闭代理", "off"),
                    ("自定义地址", "custom"),
                ],
            ),
        );
        heading(c, 228., "运行与关于");
        c.card(box_at(258., 288.));
        for (i, label) in [
            "Agent 额度",
            "配置文件",
            "自动备份",
            "端点连通性",
            "安装诊断",
            "服务与界面图标",
        ]
        .into_iter()
        .enumerate()
        {
            let r = row(258. + i as f64 * 48., 48.);
            if i > 0 {
                divider(c, r.y);
            }
            if i == 0 {
                c.paint
                    .push(Paint::AppIcon(rect(r.x, r.mid_y() - 16., 32., 32.)));
                title(c, r.with_x(r.x + 40.), label);
            } else {
                title(c, r, label);
            }
            let summary = |c: &mut Scene, s: &str, act: Action, title: &str| {
                c.label_right(rect(L + 157., r.y, R - L - 171. - BTN, r.h), s);
                c.button(right(r, BTN), title, act, false);
            };
            match i {
                0 => c.label_right(
                    rect(R - 236., r.y, 236., r.h),
                    format!("v{}  ·  build {}", env!("CARGO_PKG_VERSION"), crate::BUILD),
                ),
                1 => summary(
                    c,
                    if self.config_label.is_empty() {
                        "~/.config/agent-quota/config.json"
                    } else {
                        &self.config_label
                    },
                    Action::Reveal("config".into()),
                    "在访达中显示",
                ),
                2 => summary(
                    c,
                    "保留最近 20 份",
                    Action::Reveal("backups".into()),
                    "在访达中显示",
                ),
                3 => {
                    let s = if self.probes.is_array() {
                        let rows = items(&self.probes);
                        let good = rows.iter().filter(|v| v["reachable"] == true).count();
                        format!("{good}/{} 可达", rows.len())
                    } else if self.probes == "busy" {
                        "测试中".into()
                    } else {
                        "未测试".into()
                    };
                    summary(c, &s, Action::TestConn, "测速");
                    c.targets.last_mut().unwrap().enabled = self.probes != "busy";
                    if self.probes.is_array() {
                        let b = rect(R - BTN - 118., r.y, 100., r.h);
                        c.hit(b, "查看测速详情", Action::Show(Pane::About));
                    }
                }
                4 => {
                    let result = text(&self.diagnostics["summary"]);
                    let s = if self.diagnostics == "busy" {
                        "检查中"
                    } else if result.is_empty() {
                        "未检查"
                    } else {
                        result
                    };
                    summary(c, s, Action::Diagnostics, "检查");
                    c.targets.last_mut().unwrap().enabled = self.diagnostics != "busy";
                    if self.diagnostics.is_object() {
                        c.hit(
                            rect(L + 240., r.y, R - L - 240. - BTN - 9., r.h),
                            "查看诊断详情",
                            Action::Show(Pane::About),
                        );
                    }
                }
                _ => c.label_right(
                    rect(R - 376., r.y, 376., r.h),
                    "TheSVG  ·  Simple Icons  ·  SF Symbols",
                ),
            }
        }
    }
    pub fn report(&self, t: Theme) -> Scene {
        let mut c = Scene::new(546., 100., t);
        let mut y = 16.;
        if self.probes.is_array() {
            c.text(
                rect(22., y, 490., 26.),
                "端点连通性",
                Title,
                16.,
                t.ink,
                Left,
            );
            y += 34.;
            for v in items(&self.probes).iter().take(14) {
                c.label(rect(22., y, 226., 34.), text(&v["name"]));
                let value = if v["reachable"] == true {
                    v["milliseconds"]
                        .as_f64()
                        .map(|n| format!("{} ms", number(n, 0)))
                        .unwrap_or_else(|| "可达".into())
                } else {
                    "不可达".into()
                };
                c.text(
                    rect(252., y, 272., 34.),
                    value,
                    Digit,
                    13.,
                    if v["reachable"] == true {
                        t.accent
                    } else {
                        t.red
                    },
                    Right,
                );
                y += 34.;
                c.line(22., y, 502.);
            }
            y += 14.;
        }
        if self.diagnostics.is_object() {
            let d = &self.diagnostics;
            c.text(rect(22., y, 490., 26.), "安装诊断", Title, 16., t.ink, Left);
            y += 32.;
            c.label(rect(22., y, 502., 24.), text(&d["summary"]));
            y += 29.;
            for (name, key) in [
                ("应用", "appPath"),
                ("备份", "backupPath"),
                ("采集", "collectorPath"),
            ] {
                c.caption(rect(22., y, 46., 30.), name);
                let r = rect(74., y, 451., 30.);
                c.label_right(r, text(&d[key]));
                c.note(r, text(&d[key]));
                y += 30.;
            }
            for v in items(&d["versions"]).iter().take(6) {
                c.caption(rect(22., y, 180., 25.), text(&v["name"]));
                c.label_right(rect(212., y, 312., 25.), text(&v["version"]));
                y += 25.;
            }
        }
        c.height = y + 17.;
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn service_columns_balance_short_states_and_keep_controls_aligned() {
        let mut cfg = aqb_services::default_config();
        cfg["hiddenProviders"] = json!(["claude"]);
        let snap = json!({"providers":[
            {"id":"codex","status":"ok","plan":"enterprise_cbp_automation","metrics":[{}]},
            {"id":"doubao","status":"ok","metrics":[{}],"cached":true,"refreshError":"缺少屏幕权限"},
            {"id":"external","name":"自定义额度数据来源","status":"ok","metrics":[{}]}
        ]});
        let ui = Settings {
            tab: 2,
            screen: Some(false),
            ..Default::default()
        }
        .scene(Theme::new(Style::Forest, false), &cfg, &snap, 0);
        let column = |label: &str| {
            ui.paint
                .iter()
                .find_map(|p| match p {
                    Paint::Text(r, s, face, size, _, align) if s == label => {
                        let width = crate::drawing::measure(ui.theme.style, *face, *size, s).width;
                        assert!(width <= r.w + 0.5, "{s}: {width} > {}", r.w);
                        Some(match align {
                            Left => r.x + width / 2.,
                            Center => r.mid_x(),
                            Right => r.max_x() - width / 2.,
                        })
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        let [name, status, toggle, account] =
            ["额度页顺序", "连接状态", "显示", "账户与接入"].map(column);
        assert_eq!(toggle - status, account - toggle);
        assert!(status - name <= (toggle - status) * 1.25);
        for label in [
            "已连接  ·  Enterprise (Automation)",
            "缺少屏幕录制权限 · 上次读数",
            "待配置",
        ] {
            assert_eq!(column(label), status);
        }
        let target = |action: Action| ui.targets.iter().find(|t| t.action == action).unwrap();
        let permission = target(Action::Open("screen-access".into()));
        assert_eq!(column("读取权限"), permission.rect.mid_x());
        for id in display_order(&cfg, &snap) {
            column(aqb_providers::feed_name(&snap, &id).unwrap_or_else(|| caption_name(&id)));
            let show = target(Action::Toggle(format!("visible.{id}")));
            let manage = target(Action::Account(id.clone()));
            let drag = ui
                .targets
                .iter()
                .find(|t| matches!(&t.action, Action::Reorder(key, _) if key == &id))
                .unwrap();
            assert_eq!(drag.rect.mid_y(), show.rect.mid_y());
            assert!(ui.paint.iter().any(|p| matches!(p, Paint::Icon(r, icon, _) if icon == "line.3.horizontal" && drag.rect.encloses(*r))));
            assert_eq!(show.rect.mid_x(), toggle);
            assert_eq!(show.kind, Native::Toggle(id != "claude"));
            assert_eq!(manage.rect.mid_x(), account);
            assert_eq!(show.rect.mid_y(), manage.rect.mid_y());
        }
    }

    #[test]
    fn a_ninth_service_fits_and_ten_services_split_into_two_usable_pages() {
        let cfg = aqb_services::default_config();
        for (total, first) in [(9, 9), (10, 5), (11, 6), (18, 9), (20, 7)] {
            let snap = json!({"providers":(7..total).map(|i| json!({"id":format!("extra-{i}")})).collect::<Vec<_>>()});
            let settings = Settings {
                tab: 2,
                ..Default::default()
            };
            let c = settings.scene(Theme::new(Style::Forest, false), &cfg, &snap, 0);
            let rows = c
                .targets
                .iter()
                .filter(|t| matches!(t.action, Action::Reorder(..)))
                .collect::<Vec<_>>();
            assert_eq!(rows.len(), first);
            assert!(rows.iter().all(|t| t.rect.h >= 42.));
            let last = Settings {
                page: 20,
                ..settings
            }
            .scene(Theme::new(Style::Forest, false), &cfg, &snap, 0);
            assert_eq!(last.page_after(1), None);
            assert_eq!(
                last.page_after(-1),
                (total as usize).div_ceil(PAGE).checked_sub(2)
            );
            assert_eq!(
                c.targets
                    .iter()
                    .any(|t| t.enabled && t.action == Action::Page(1)),
                total > 9
            );
        }
    }

    #[test]
    fn following_the_moved_row_in_both_directions_does_not_change_other_slots() {
        let cfg = aqb_services::default_config();
        let snap = json!({"providers":(0..4).map(|i|json!({"id":format!("extra-{i}")})).collect::<Vec<_>>()});
        let ids = display_order(&cfg, &snap);
        assert_eq!(ids.len(), 11);
        let moved = &ids[6];
        let up = reorder(&cfg, &snap, moved, -1, false).unwrap();
        assert_eq!(page_for_service(&up, moved), Some(0));
        assert_eq!(up["providerOrder"][5], moved.as_str());
        let down = reorder(&up, &snap, moved, 1, false).unwrap();
        assert_eq!(page_for_service(&down, moved), Some(1));
        assert_eq!(down["providerOrder"], json!(ids));
        assert_eq!(page_for_service(&down, "absent"), None);
    }

    #[test]
    fn hidden_providers_stay_in_their_slots() {
        let c = json!({"providerOrder":["codex","deepseek","claude","workbuddy"],"hiddenProviders":["deepseek"]});
        let s = json!({"providers":[{"id":"claude"},{"id":"codex"},{"id":"deepseek"},{"id":"workbuddy"}]});
        let out = reorder(&c, &s, "codex", 999, true).unwrap();
        assert_eq!(
            &items(&out["providerOrder"])[0..4],
            &[
                json!("claude"),
                json!("deepseek"),
                json!("workbuddy"),
                json!("codex")
            ]
        );
        assert!(reorder(&c, &s, "deepseek", -1, true).is_none());
        assert!(reorder(&c, &s, "nobody", 1, false).is_none());
    }
    #[test]
    fn login_item_offers_one_action_for_the_observed_state() {
        assert_eq!(TABS[AUTOMATION_TAB].0, "自动化");
        let scene = |login| {
            Settings {
                tab: AUTOMATION_TAB,
                login,
                ..Default::default()
            }
            .scene(
                Theme::new(Style::Forest, false),
                &aqb_services::default_config(),
                &Value::Null,
                0,
            )
        };
        let controls = |login| {
            scene(login)
                .targets
                .into_iter()
                .filter(|target| {
                    target.enabled
                        && (target.action == Action::LoginItem
                            || target.action == Action::Open("login-items".into()))
                })
                .map(|target| (target.kind, target.action))
                .collect::<Vec<_>>()
        };
        for (status, enabled) in [("enabled", true), ("notRegistered", false)] {
            assert_eq!(
                controls(json!({"status":status,"enabled":enabled})),
                [(Native::Toggle(enabled), Action::LoginItem)]
            );
        }
        for login in [
            json!({"status":"requiresApproval","enabled":false,"requiresApproval":true}),
            json!({"status":"requiresApproval","enabled":false}),
            json!({"status":"notFound","enabled":false}),
            json!({"status":"notRegistered","enabled":false,"requiresApproval":true}),
            json!({"status":"unknown"}),
            json!({"status":"enabled","enabled":false}),
            json!({"status":"notRegistered","enabled":true}),
            Value::Null,
        ] {
            assert_eq!(
                controls(login),
                [(Native::Button, Action::Open("login-items".into()))]
            );
        }
        assert!(controls(json!({"status":"updating"})).is_empty());
    }
    #[test]
    fn thresholds_use_legal_ranges_and_unconfigured_checkin_is_disabled() {
        let cfg = aqb_services::default_config();
        let theme = Theme::new(Style::Forest, false);
        let scene = Settings {
            tab: 1,
            ..Default::default()
        }
        .scene(theme, &cfg, &Value::Null, 1);
        let ranges = scene
            .targets
            .iter()
            .filter_map(|t| {
                if let Native::Slider { min, max, .. } = t.kind {
                    Some((min, max))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(ranges, vec![(2., 99.), (1., theme.warning - 1.)]);
        let scene = Settings {
            tab: 3,
            ..Default::default()
        }
        .scene(theme, &cfg, &Value::Null, 1);
        assert!(scene
            .targets
            .iter()
            .any(|t| matches!(t.action, Action::Checkin) && !t.enabled));
    }
    #[test]
    fn old_claim_preferences_never_add_a_doubao_toggle_or_hide_the_reminder() {
        let mut cfg = aqb_services::default_config();
        cfg["checkin"]["doubao"] = json!({"enabled":true,"start":"2020-01-01"});
        let settings = Settings {
            tab: AUTOMATION_TAB,
            reminder: Some(9),
            ..Default::default()
        };
        for style in Style::ALL {
            for dark in [false, true] {
                let ui = settings.scene(Theme::new(style, dark), &cfg, &Value::Null, 1);
                let actions =
                    |action: Action| ui.targets.iter().filter(|t| t.action == action).count();
                assert_eq!(actions(Action::Toggle("checkin.auto".into())), 1);
                assert_eq!(actions(Action::Toggle("checkin.doubao.enabled".into())), 0);
                assert_eq!(actions(Action::Open("doubao".into())), 1);
                assert!(ui
                    .targets
                    .iter()
                    .any(|t| matches!(&t.action,Action::Choice(key,_) if key=="reminder")));
            }
        }
    }
    #[test]
    fn account_connection_and_settings_explain_the_same_failure() {
        let settings = Settings {
            tab: 2,
            ..Default::default()
        };
        let cfg = aqb_services::default_config();
        for (code, status, expected) in [
            ("HTTP 401", "error", "登录已失效"),
            ("HTTP 403", "error", "访问受限"),
            ("timeout", "error", "连接超时"),
            ("", "ok", "未返回额度"),
            ("", "unconfigured", "待配置"),
        ] {
            let snapshot = json!({"providers":[{"id":"opencode","status":status,"error":format!("{code} fixture-secret"),"metrics":[]}]});
            let ui = settings.scene(Theme::new(Style::Forest, false), &cfg, &snapshot, 1);
            let shown = format!("{ui:?}");
            assert!(
                shown.contains(&format!("OpenCode，{expected}")),
                "{expected}"
            );
            assert!(!shown.contains("fixture-secret"));
        }
    }
    #[test]
    fn no_control_overlaps() {
        for style in Style::ALL {
            for tab in 0..TABS.len() {
                let mut cfg = aqb_services::default_config();
                cfg["menuBarMode"] = json!("fixed");
                let s = Settings {
                    tab,
                    screen: Some(false),
                    custom_proxy: true,
                    ..Default::default()
                }
                .scene(Theme::new(style, false), &cfg, &Value::Null, 1);
                for (i, b) in s.targets.iter().enumerate() {
                    assert!(
                        b.rect.x >= 0.
                            && b.rect.y >= 0.
                            && b.rect.max_x() <= s.width
                            && b.rect.max_y() <= s.height,
                        "{}",
                        b.label
                    );
                    for next in &s.targets[i + 1..] {
                        let (a, d) = (b.rect, next.rect);
                        assert!(
                            a.max_x() <= d.x + 0.1
                                || a.x >= d.max_x() - 0.1
                                || a.max_y() <= d.y + 0.1
                                || a.y >= d.max_y() - 0.1,
                            "{} / {}",
                            b.label,
                            next.label
                        );
                    }
                }
            }
        }
    }
}
