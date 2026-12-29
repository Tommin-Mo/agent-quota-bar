use super::*;
use crate::view::{Align::*, Face::*};

const W: f64 = 580.;
const M: f64 = 24.;
const RIGHT: f64 = W - M;
const INNER: f64 = W - M * 2.;
pub(super) const PAGE: usize = 5;
fn visible_alias(row: &Value) -> &str {
    match alias(row) {
        "" => "未命名账户",
        name => name,
    }
}
fn card_name(rows: &[Value], index: usize) -> String {
    let name = visible_alias(&rows[index]);
    // Count across the entire list, never just the current page. A prefix
    // remains visible even when the user's display name is truncated.
    let same = |a: &&Value| visible_alias(a) == name;
    if rows.iter().filter(same).take(2).count() == 2 {
        let number = rows[..=index].iter().filter(same).count();
        format!("{number} · {name}")
    } else {
        name.to_owned()
    }
}
fn link(c: &mut Scene, r: Rect, title: &str, symbol: &str, action: Action) {
    let t = c.theme;
    c.icon(rect(r.x + 4., r.mid_y() - 7., 14., 14.), symbol, t.accent);
    c.text(
        r.inset(0., 0.).with_x(r.x + 23.),
        title,
        Medium,
        13.,
        t.accent,
        Left,
    );
    c.hit(r, title, action);
}
fn heading(c: &mut Scene, id: &str, title: &str, mode: &str) {
    let t = c.theme;
    if aqb_services::PROVIDERS.contains(&id) {
        c.mark(rect(M, 19., 32., 32.), id, t.accent);
    } else {
        c.icon(rect(M, 21., 28., 28.), "square.stack.3d.up", t.accent);
    }
    c.text(
        rect(M + 43., 16., if id == "codex" { 230. } else { 365. }, 38.),
        title,
        Title,
        20.,
        t.ink,
        Left,
    );
    if let Some(url) = official(id, mode) {
        link(
            c,
            rect(RIGHT - 85., 20., 85., 30.),
            "官方页面",
            "arrow.up.right",
            Action::Open(url.into()),
        )
    }
}
fn copy_login_link(c: &mut Scene) {
    link(
        c,
        rect(RIGHT - 247., 20., 150., 30.),
        "复制 codex login",
        "doc.on.doc",
        Action::AccountOp("copy-codex-login".into()),
    );
}
fn toggle(c: &mut Scene, x: f64, y: f64, label: &str, enabled: bool, op: &str) {
    let t = c.theme;
    let r = rect(x, y, 36., 21.);
    c.fill(r, if enabled { t.accent } else { t.line }, 10.5);
    c.fill(
        rect(x + if enabled { 17. } else { 2. }, y + 2., 17., 17.),
        if enabled {
            t.accent.contrast()
        } else {
            t.surface
        },
        8.5,
    );
    let b = c.hit(r.inset(-4., -4.), label, Action::AccountOp(op.to_owned()));
    b.kind = Native::Toggle(enabled);
}
fn field_row(c: &mut Scene, y: f64, f: &Field, value: &Value, saved: bool) {
    let t = c.theme;
    let private = f.key != "label" && f.key != "authPath" && f.key != "codexHome";
    let mut r = rect(M + 126., y, INNER - 126., 32.);
    if f.key == "authPath" {
        r.w -= 106.;
        c.button(
            rect(RIGHT - 96., y, 96., 32.),
            "选取文件…",
            Action::AccountOp("choose-codex-file".into()),
            false,
        );
    }
    c.label(rect(M + 2., y, 115., 32.), f.label);
    c.fill(r, t.surface, 6.);
    c.outline(r, t.line.mix(t.accent, 0.26), 6., 0.85);
    let unsaved = private && present(value);
    let placeholder = if unsaved {
        "尚未保存，重新输入可替换"
    } else if saved && f.key == "account" {
        "留空保留，列表不显示标识"
    } else if saved {
        "留空保留已保存的内容"
    } else {
        f.placeholder
    };
    let b = c.hit(r, f.label, Action::None);
    if unsaved {
        b.label.push_str("，尚未保存");
    }
    b.kind = Native::Edit {
        key: f.key.to_owned(),
        text: if private {
            String::new()
        } else {
            text(value).into()
        },
        placeholder: placeholder.to_owned(),
        secret: private,
        numeric: false,
    };
}
fn segment(c: &mut Scene, id: &str, mode: &str, y: f64) {
    let t = c.theme;
    let label = match id {
        "trae" => "版本",
        "opencode" => "额度来源",
        _ => "连接方式",
    };
    c.label(rect(M + 2., y, 115., 32.), label);
    let r = rect(M + 126., y, INNER - 126., 32.);
    c.fill(r, t.wash, 7.);
    let options = choices(id);
    let width = (r.w - 4.) / options.len() as f64;
    for (i, (k, title)) in options.iter().enumerate() {
        let sel = mode == *k;
        let box_ = rect(r.x + 2. + i as f64 * width, r.y + 2., width, r.h - 4.);
        if sel {
            c.fill(box_, t.accent, 5.)
        }
        c.text(
            box_,
            *title,
            if sel { Strong } else { Medium },
            12.5,
            if sel { t.accent.contrast() } else { t.accent },
            Center,
        );
        let b = c.hit(
            box_,
            format!("{label} {title}{}", if sel { "，已选中" } else { "" }),
            Action::AccountOp(k.to_string()),
        );
        b.enabled = !sel;
    }
}
fn note(c: &mut Scene, r: Rect, account: &Accounts) {
    let t = c.theme;
    if !account.notice.is_empty() {
        c.text(
            r,
            &account.notice,
            Medium,
            12.5,
            if account.problem { t.red } else { t.accent },
            Left,
        );
        c.note(r, &account.notice);
    }
}
fn about(id: &str, mode: &str) -> &'static str {
    match (id, mode) {
        ("claude", _) => "使用 Claude Code 授权令牌连接。",
        ("codex", "local") => "验证时读取本机 Codex CLI 的 ~/.codex/auth.json。",
        ("codex", _) => "使用 ChatGPT 登录的 Codex 账户查看周期额度。",
        ("opencode", "zen") => "通过 Console 查询 Zen 余额与工作区额度。",
        ("opencode", _) => "使用 Go 订阅密钥或 Zen 工作区凭据查看额度。",
        ("deepseek", _) => "使用开放平台密钥查询 API 余额。",
        ("workbuddy", "cookie") => "Cookie 可查询积分，自动签到需要访问令牌。",
        ("workbuddy", _) => "使用访问令牌查询积分并支持签到。",
        ("trae", _) => "请使用与所选版本对应的凭据。",
        ("doubao", _) => "更新登录凭据后，需要重新开启自动签到。",
        _ => "",
    }
}
fn source_title(id: &str, cv: &Value) -> &'static str {
    match (id, source(id, cv)) {
        ("codex", "local") => "Codex CLI",
        ("codex", "authPath") => "指定登录文件",
        ("codex", "codexHome") => "指定登录目录",
        ("claude", _) => "Claude Code",
        ("deepseek", _) => "API Key",
        ("opencode", "zen") => "Zen 工作区",
        ("opencode", _) => "Go 订阅",
        ("workbuddy", "cookie") => "Cookie",
        ("trae", edition) => choices(id)
            .iter()
            .find(|p| p.0 == edition)
            .map(|p| p.1)
            .unwrap_or("Trae"),
        _ => "访问令牌",
    }
}
fn row_status<'a>(id: &str, snapshot: &'a Value) -> &'a Value {
    list(&snapshot["providers"])
        .iter()
        .find(|p| p["id"] == id)
        .unwrap_or(&Value::Null)
}
fn active_status(cfg: &Value, row: &Value, source: &str) -> String {
    let prefix = match connection_state(row) {
        Connection::Other("") => return source.to_owned(),
        Connection::Other(state) => return format!("{source} · {state}"),
        Connection::Live => source.to_owned(),
        Connection::Cached(None) => "上次读数".to_owned(),
        Connection::Cached(Some(cause)) => format!("{cause} · 上次读数"),
    };
    let info = aqb_services::provider_presentation(cfg, row);
    format!("{prefix} · {}", text(&info["riskDescription"]))
}
impl Accounts {
    pub fn scene(&self, t: Theme, cfg: &Value, snapshot: &Value) -> Scene {
        let mut c = Scene::new(W, 0., t);
        if let Some((key, _)) = &self.deleting {
            self.confirm(&mut c, cfg, key);
        } else if let Some(form) = &self.draft {
            self.form(&mut c, form, cfg);
        } else if self.id == "doubao" {
            self.doubao(&mut c, cfg, snapshot);
        } else if aqb_services::PROVIDERS.contains(&self.id.as_str()) {
            self.list(&mut c, cfg, snapshot);
        } else {
            self.catalog(&mut c, snapshot);
        }
        if self.pending.is_some() {
            for b in &mut c.targets {
                b.enabled = matches!(b.action, Action::CancelAccount)
                    && !matches!(self.pending, Some(Pending::Write(_)))
            }
        }
        c
    }
    fn confirm(&self, c: &mut Scene, cfg: &Value, key: &str) {
        let id = self.id.as_str();
        let t = c.theme;
        let db = id == "doubao";
        heading(
            c,
            id,
            if db {
                "移除豆包登录凭据"
            } else {
                "移除本机账户"
            },
            "",
        );
        let title = if db {
            "移除后将停止自动签到".to_owned()
        } else {
            let stored = aqb_services::accounts(cfg, id);
            let rows = list(&stored);
            rows.iter()
                .position(|a| a["id"] == key)
                .map(|i| format!("确认移除「{}」？", card_name(rows, i)))
                .unwrap_or_else(|| "账户已变更，请取消后重试".to_owned())
        };
        c.text(rect(M, 78., INNER, 28.), &title, Strong, 16., t.ink, Left);
        c.note(rect(M, 78., INNER, 28.), title);
        c.caption(
            rect(M, 109., INNER, 22.),
            if db {
                "可继续使用客户端读取额度。历史记录保留。"
            } else {
                "将从此应用删除保存的凭据。历史记录和服务端账户保留。"
            },
        );
        c.line(M, 151., INNER);
        note(c, rect(M, 168., 315., 32.), self);
        c.button(
            rect(RIGHT - 182., 168., 82., 32.),
            "取消",
            Action::CancelAccount,
            false,
        );
        let r = rect(RIGHT - 92., 168., 92., 32.);
        c.fill(r, t.red, 7.);
        c.text(r, "确认移除", Strong, 13., t.red.contrast(), Center);
        c.hit(r, "确认移除", Action::AccountOp("delete".into()));
        c.height = 220.;
    }
    fn list(&self, c: &mut Scene, cfg: &Value, snapshot: &Value) {
        let id = self.id.as_str();
        let t = c.theme;
        let stored = aqb_services::accounts(cfg, id);
        let all = list(&stored);
        let active = aqb_services::active_account(cfg, id);
        let matches = aqb_services::account_mirror_matches(id, &cfg["providers"][id]);
        let status = row_status(id, snapshot);
        let source = source(id, &active["credentials"]);
        heading(c, id, &format!("{} 账户", caption_name(id)), source);
        if id == "codex" {
            copy_login_link(c);
        }
        let mut y = 71.;
        if all.is_empty() {
            let client = aqb_services::may_connect_client(id, &cfg["providers"][id]);
            let installed = aqb_services::installed_client(id, &cfg["providers"][id]);
            c.card(rect(M, y, INNER, 88.));
            c.text(
                rect(M + 18., y + 16., 352., 25.),
                if installed {
                    "本机客户端"
                } else {
                    "尚未添加账户"
                },
                Strong,
                15.,
                t.ink,
                Left,
            );
            let intro = if installed {
                match connection_state(status) {
                    Connection::Live => "已连接 · 通过本机客户端读取积分",
                    Connection::Cached(cause) => cause.unwrap_or("上次读数"),
                    Connection::Other("连接失败" | "待配置") => {
                        "连接未确认，请检查客户端登录状态"
                    }
                    Connection::Other("") => "将使用本机客户端查询积分",
                    Connection::Other(reason) => reason,
                }
            } else if id == "codex" {
                "可使用本机登录、登录文件或访问令牌。"
            } else {
                about(id, source)
            };
            c.caption(rect(M + 18., y + 43., 352., 23.), intro);
            c.button(
                rect(RIGHT - 122., y + 28., 104., 32.),
                "添加账户",
                Action::Add,
                true,
            );
            y += 98.;
            if client {
                c.label(rect(M + 2., y, 335., 30.), "使用本机客户端");
                toggle(
                    c,
                    RIGHT - 38.,
                    y + 4.5,
                    "使用本机客户端",
                    installed,
                    "client",
                );
                y += 39.;
            }
        } else {
            let max = (all.len() - 1) / PAGE;
            let index = self.page.index(all, &active);
            let rows = all.iter().skip(index * PAGE).take(PAGE).collect::<Vec<_>>();
            let row_height = if rows.len() == 1 { 76. } else { 65. };
            let card = rect(M, y, INNER, row_height * rows.len() as f64);
            c.card(card);
            for (i, a) in rows.iter().enumerate() {
                let name = card_name(all, index * PAGE + i);
                let start = c.targets.len();
                let key = text(&a["id"]);
                let selected = active["id"] == key;
                if i > 0 {
                    c.line(M + 17., y, INNER - 34.)
                }
                let switching = matches!(&self.pending,Some(Pending::Switch(p)) if p.key() == key);
                if selected && matches && all.len() > 1 {
                    c.fill(
                        rect(M + 4., y + 3., INNER - 8., row_height - 6.),
                        t.surface.mix(t.wash, 0.65),
                        7.,
                    );
                }
                let mid = y + row_height / 2.;
                let top = rect(M + 17., mid - 22., 280., 23.);
                c.text(top, &name, Strong, 14., t.ink, Left);
                c.note(top, &name);
                let mut meta = source_title(id, &a["credentials"]).to_owned();
                if selected && matches {
                    meta = active_status(cfg, status, &meta);
                    c.icon(rect(348., mid - 7., 14., 14.), "checkmark", t.accent);
                    c.text(
                        rect(366., mid - 14., 57., 28.),
                        "使用中",
                        Medium,
                        12.5,
                        t.accent,
                        Left,
                    );
                } else if switching {
                    meta.push_str(" · 正在连接…");
                    c.button(
                        rect(344., mid - 14., 68., 28.),
                        "取消",
                        Action::CancelAccount,
                        false,
                    );
                } else {
                    if selected {
                        meta.push_str(" · 凭据不一致");
                    }
                    c.button(
                        rect(344., mid - 14., 68., 28.),
                        if selected { "重新选择" } else { "切换" },
                        Action::Activate(key.to_owned()),
                        false,
                    );
                }
                let desc = rect(M + 17., mid + 1., 294., 21.);
                c.note(desc, &meta);
                c.caption(desc, meta);
                c.button(
                    rect(420., mid - 14., 68., 28.),
                    "编辑",
                    Action::Edit(key.to_owned()),
                    false,
                );
                c.tool(
                    rect(499., mid - 16., 38., 32.),
                    if selected && all.len() > 1 {
                        "移除前请先切换至其他账户"
                    } else {
                        "移除账户"
                    },
                    "trash",
                    Action::Remove(key.to_owned()),
                    true,
                );
                if name != alias(a) {
                    for target in &mut c.targets[start..] {
                        target.label = format!("{} {name}", target.label);
                    }
                }
                y += row_height
            }
            y += 10.;
            if max > 0 {
                c.tool(
                    rect(M, y, 30., 29.),
                    "上一页",
                    "chevron.left",
                    Action::Page(-1),
                    index > 0,
                );
                c.text(
                    rect(M + 32., y, 92., 29.),
                    format!("{} / {}", index + 1, max + 1),
                    Digit,
                    12.,
                    t.muted,
                    Center,
                );
                c.tool(
                    rect(M + 126., y, 30., 29.),
                    "下一页",
                    "chevron.right",
                    Action::Page(1),
                    index < max,
                );
                y += 32.;
            }
        }
        if id == "opencode" {
            c.label(rect(M + 2., y, 340., 30.), "统计本机成本");
            toggle(
                c,
                RIGHT - 38.,
                y + 4.5,
                "统计本机成本",
                cfg["providers"][id]["costEnabled"] != false,
                "cost",
            );
            y += 41.;
        }
        y += 3.;
        link(
            c,
            rect(M, y, 103., 32.),
            "接入目录",
            "square.grid.2x2",
            Action::Account("catalog".into()),
        );
        note(c, rect(M + 109., y, 205., 32.), self);
        if !all.is_empty() {
            c.button(
                rect(RIGHT - 198., y, 104., 32.),
                "添加账户",
                Action::Add,
                false,
            )
        }
        c.button(
            rect(RIGHT - 84., y, 84., 32.),
            "完成",
            Action::Close,
            !all.is_empty(),
        );
        c.height = y + 53.;
    }
    fn form(&self, c: &mut Scene, draft: &Draft, cfg: &Value) {
        let id = self.id.as_str();
        let db = id == "doubao";
        let verb = if draft.key.is_some() {
            "编辑"
        } else {
            "添加"
        };
        let title = if db {
            "配置豆包".to_owned()
        } else {
            format!("{verb} {} 账户", caption_name(id))
        };
        heading(c, id, &title, &draft.mode);
        if id == "codex" && draft.mode != "manual" {
            copy_login_link(c);
        }
        let mut y = 72.;
        let old = draft.prior(id, cfg);
        if !db {
            field_row(
                c,
                y,
                &field("label", "账户名称", "用于区分账户，例如工作账户", true),
                &draft.values["label"],
                false,
            );
            y += 44.;
            let has_account = draft
                .key
                .as_deref()
                .and_then(|k| account(cfg, id, k))
                .is_some_and(|a| present(&a["account"]));
            field_row(
                c,
                y,
                &field("account", "账户标识", "选填，列表不显示此标识", false),
                &draft.values["account"],
                has_account,
            );
            y += 44.;
        }
        if !choices(id).is_empty() {
            segment(c, id, &draft.mode, y);
            y += 44.;
        }
        for f in fields(id, &draft.mode) {
            field_row(c, y, f, &draft.values[f.key], present(&old[f.key]));
            y += 44.;
        }
        if matches!(
            (id, draft.mode.as_str()),
            ("codex", "local") | ("workbuddy", "cookie") | ("doubao", _)
        ) {
            c.caption(
                rect(M + 126., y - 4., INNER - 126., 24.),
                about(id, &draft.mode),
            );
            y += 28.;
        }
        if !db && draft.key.is_none() && !list(&aqb_services::accounts(cfg, id)).is_empty() {
            c.label(rect(M + 2., y, 295., 28.), "保存后切换到此账户");
            toggle(
                c,
                RIGHT - 38.,
                y + 3.5,
                "保存后切换到此账户",
                draft.activate,
                "activate",
            );
            y += 36.;
        }
        c.line(M, y + 4., INNER);
        y += 21.;
        link(
            c,
            rect(M, y, 103., 32.),
            "测试连接",
            "network",
            Action::TestConn,
        );
        note(c, rect(M + 109., y, 205., 32.), self);
        c.button(
            rect(RIGHT - 208., y, 84., 32.),
            "取消",
            Action::CancelAccount,
            false,
        );
        c.button(
            rect(RIGHT - 114., y, 114., 32.),
            "验证并保存",
            Action::SaveAccount,
            true,
        );
        c.height = y + 53.;
    }
    fn doubao(&self, c: &mut Scene, cfg: &Value, snapshot: &Value) {
        let stored = present(&cfg["providers"]["doubao"]["cookie"]);
        let connected = row_status("doubao", snapshot);
        let t = c.theme;
        heading(c, "doubao", "豆包工作", "cookie");
        c.card(rect(M, 71., INNER, 156.));
        for (i, (title, description)) in [
            (
                "网页登录",
                if stored {
                    "更新凭据需重新开启签到"
                } else {
                    "支持查看额度与自动签到"
                },
            ),
            ("客户端读取", "只读取可见窗口内的额度，不支持签到"),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 71. + i as f64 * 78.;
            if i == 1 {
                c.line(M + 18., y, INNER - 36.)
            }
            c.icon(
                rect(M + 17., y + 28., 22., 22.),
                if i == 0 { "globe" } else { "macwindow" },
                t.accent,
            );
            c.text(
                rect(M + 53., y + 13., 90., 25.),
                title,
                Strong,
                14.,
                t.ink,
                Left,
            );
            if stored == (i == 0) {
                let state = match connection_state(connected) {
                    Connection::Live => "使用中",
                    Connection::Cached(cause) => cause.unwrap_or("上次读数"),
                    Connection::Other("") if stored => "已配置",
                    Connection::Other("") => "默认方式",
                    Connection::Other(reason) => reason,
                };
                c.text(
                    rect(M + 148., y + 13., 194., 25.),
                    state,
                    Medium,
                    12.,
                    t.accent,
                    Left,
                );
            }
            c.caption(rect(M + 53., y + 39., 320., 23.), description);
            if i == 0 {
                if stored {
                    c.tool(
                        rect(RIGHT - 163., y + 23., 32., 32.),
                        "移除登录凭据",
                        "trash",
                        Action::Remove("default".into()),
                        true,
                    )
                }
                c.button(
                    rect(RIGHT - 122., y + 24., 104., 30.),
                    if stored {
                        "更新凭据"
                    } else {
                        "配置凭据"
                    },
                    Action::Add,
                    !stored,
                )
            } else {
                c.button(
                    rect(RIGHT - 122., y + 24., 104., 30.),
                    "屏幕权限",
                    Action::Open("screen-access".into()),
                    false,
                )
            }
        }
        if self.notice.is_empty() && stored {
            c.caption(
                rect(M, 243., 392., 32.),
                "移除网页登录凭据后，恢复客户端读取。",
            )
        } else {
            note(c, rect(M, 243., 380., 32.), self)
        }
        c.button(
            rect(RIGHT - 84., 243., 84., 32.),
            "完成",
            Action::Close,
            stored,
        );
        c.height = 295.;
    }
    fn catalog(&self, c: &mut Scene, snapshot: &Value) {
        let t = c.theme;
        let directory = matches!(self.id.as_str(), "" | "catalog");
        let title = if directory {
            "接入目录"
        } else {
            aqb_providers::feed_name(snapshot, &self.id).unwrap_or("自定义服务")
        };
        heading(c, "", title, "");
        let mut y = 66.;
        if directory {
            c.card(rect(M, y, INNER, 7. * 44.));
            for (i, (id, desc)) in [
                ("codex", "本机登录或访问令牌"),
                ("claude", "Claude Code 授权令牌"),
                ("opencode", "Go 订阅或 Zen 工作区"),
                ("deepseek", "开放平台 API Key"),
                ("workbuddy", "访问令牌或 Cookie"),
                ("trae", "访问令牌与已注册设备"),
                ("doubao", "网页登录或客户端读取"),
            ]
            .into_iter()
            .enumerate()
            {
                if i != 0 {
                    c.line(M + 53., y, INNER - 70.)
                }
                c.mark(rect(M + 16., y + 11., 22., 22.), id, t.accent);
                c.text(
                    rect(M + 53., y, 150., 44.),
                    caption_name(id),
                    Strong,
                    13.,
                    t.ink,
                    Left,
                );
                c.caption(rect(M + 215., y, 255., 44.), desc);
                c.icon(
                    rect(RIGHT - 32., y + 15., 14., 14.),
                    "chevron.right",
                    t.muted,
                );
                c.hit(
                    rect(M, y, INNER, 44.),
                    format!("连接 {}", caption_name(id)),
                    Action::Account(id.into()),
                );
                y += 44.;
            }
            y += 19.;
            c.text(
                rect(M, y, 130., 29.),
                "其他 Agent",
                Strong,
                14.,
                t.ink,
                Left,
            );
            note(c, rect(M + 138., y, INNER - 138., 29.), self);
            y += 35.;
        } else {
            c.card(rect(M, y, INNER, 76.));
            let label = if aqb_providers::valid_feed_id(&self.id) {
                format!("agents/{}.json", self.id)
            } else {
                "agents/".to_owned()
            };
            c.text(
                rect(M + 16., y + 12., INNER - 32., 24.),
                label,
                Medium,
                14.,
                t.ink,
                Left,
            );
            let status = rect(M + 16., y + 37., INNER - 32., 21.);
            if self.notice.is_empty() {
                c.caption(
                    status,
                    "更新此文件后刷新额度。只读取数据，不运行文件中的命令。",
                );
            } else {
                note(c, status, self);
            }
            y += 95.;
        }
        let specific = !directory && aqb_providers::valid_feed_id(&self.id);
        c.button(
            rect(M, y, 112., 32.),
            if specific {
                "查看文件"
            } else {
                "打开目录"
            },
            Action::Reveal(if specific {
                format!("feed:{}", self.id)
            } else {
                "agents".into()
            }),
            false,
        );
        c.button(
            rect(M + 122., y, 112., 32.),
            "复制模板",
            Action::CopyAgentTemplate,
            false,
        );
        c.button(
            rect(M + 244., y, 112., 32.),
            "导入文件",
            Action::ImportAgent,
            false,
        );
        c.button(rect(RIGHT - 84., y, 84., 32.), "完成", Action::Close, true);
        c.height = y + 53.;
    }
}

#[cfg(test)]
mod recovery {
    use super::*;

    #[test]
    fn account_mismatch_replaces_active_badge_and_can_be_repaired() {
        let cfg = json!({"providers":{"claude":{"activeAccount":"x","token":"fixture-private-old",
            "accounts":[{"id":"x","label":"Main","credentials":{"token":"fixture-private-new"}}]}}});
        let stale = json!({"providers":[{"id":"claude","status":"ok"}]});
        let mut page = Accounts::new("claude");
        let action = Action::Activate("x".to_owned());
        for style in Style::ALL {
            for dark in [false, true] {
                let scene = page.scene(Theme::new(style, dark), &cfg, &stale);
                assert!(scene
                    .targets
                    .iter()
                    .any(|b| b.action == action && b.enabled && b.label == "重新选择"));
                let display = format!("{scene:?}");
                assert!(display.contains("凭据不一致"));
                for stale in ["使用中", "已连接", "fixture-private"] {
                    assert!(!display.contains(stale));
                }
            }
        }
        let Effect::Verify(probe) = page.handle(&action, &Value::Null, &cfg, Path::new("fixture"))
        else {
            panic!()
        };
        assert_eq!(probe["providers"]["claude"]["token"], "fixture-private-new");
        assert!(matches!(page.verified(true, ""), Effect::Switch(_)));
        let repaired = aqb_services::account_candidate(
            &cfg,
            &json!({"op":"activate","id":"x","provider":"claude"}),
        )
        .unwrap();
        assert!(aqb_services::account_mirror_matches(
            "claude",
            &repaired["providers"]["claude"]
        ));
        page.written(true, "");
        let scene = page.scene(Theme::new(Style::Forest, false), &repaired, &Value::Null);
        assert!(!scene.targets.iter().any(|b| b.action == action));
        assert!(format!("{scene:?}").contains("使用中"));
    }
    #[test]
    fn failed_test_keeps_a_clear_unsaved_prompt_without_echoing_credentials() {
        let cfg = aqb_services::default_config();
        let mut page = Accounts::new("claude");
        let path = Path::new("fixture");
        page.handle(&Action::Add, &Value::Null, &cfg, path);
        let inputs = json!({"label":"Work","token":"fixture-private-new"});
        let Effect::Verify(_) = page.handle(&Action::TestConn, &inputs, &cfg, path) else {
            panic!()
        };
        page.verified(false, "fixture-private-error");
        let scene = page.scene(Theme::new(Style::Forest, false), &cfg, &Value::Null);
        assert!(!format!("{scene:?}").contains("fixture-private"));
        assert!(scene.targets.iter().any(|target|matches!(&target.kind,
            Native::Edit{key,text,placeholder,secret:true,..} if key=="token" && text.is_empty() && placeholder.contains("未保存"))));
    }
}
