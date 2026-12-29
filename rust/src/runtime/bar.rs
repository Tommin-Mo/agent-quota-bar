//! Keep one small template and an independently colored progress line.
//! AppKit resolves the template's contrast per display and menu-bar wallpaper.
use super::*;
use crate::drawing::{bitmap, fill, frame, measure, ns};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};
use std::cell::Cell;

pub struct LineData {
    bar: Cell<Option<(Rect, Color)>>,
}
define_class!(
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[ivars=LineData]
    struct Progress;
    unsafe impl NSObjectProtocol for Progress{}
    impl Progress{
        #[unsafe(method(hitTest:))]
        fn hit(&self,_:NSPoint)->*mut NSView{std::ptr::null_mut()}
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            let Some((r,color))=self.ivars().bar.get() else{return};
            // SAFETY: the progress view is inserted only inside the status button.
            let Some(button)=unsafe{self.superview()}.and_then(|s|s.downcast::<NSStatusBarButton>().ok()) else{return};
            let Some(cell)=button.cell()else{return};
            let actual=self.convertRect_fromView(cell.imageRectForBounds(button.bounds()),Some(&button));
            let Some(img)=button.image()else{return};
            let dims=img.size();
            let (sx,sy)=(actual.size.width/dims.width.max(1.),actual.size.height/dims.height.max(1.));
            fill(rect(actual.origin.x+r.x*sx,actual.origin.y+r.y*sy,r.w*sx,r.h*sy),color,1.);
        }
    }
);
pub(super) struct Bar {
    item: Retained<NSStatusItem>,
    pub(super) button: Retained<NSStatusBarButton>,
    line: Retained<Progress>,
    key: (String, String, u64, bool),
    pub(super) anchor: Option<NSPoint>,
    pub(super) selected: String,
    pub(super) menu_request: u64,
}
impl Bar {
    pub(super) fn create(d: &Delegate) -> Option<Self> {
        let mtm = d.mtm();
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let button = item.button(mtm)?;
        // SAFETY: the delegate outlives the button, selector attached to Delegate.
        unsafe {
            button.setTarget(Some(d));
            button.setAction(Some(sel!(status:)));
        }
        button.sendActionOn(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown);
        button.setImagePosition(NSCellImagePosition::ImageOnly);
        let p = Progress::alloc(mtm).set_ivars(LineData {
            bar: Cell::default(),
        });
        let line: Retained<Progress> = unsafe { msg_send![super(p),initWithFrame:button.bounds()] };
        line.setAccessibilityElement(false);
        line.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        button.addSubview(&line);
        Some(Self {
            item,
            button,
            line,
            key: Default::default(),
            anchor: None,
            selected: String::new(),
            menu_request: 0,
        })
    }
    pub(super) fn apply(&mut self, p: &Value, t: Theme, cfg: &Value, preview: bool) {
        let id = text(&p["providerID"]);
        self.selected = id.into();
        let n = p["remaining"].as_f64().filter(|v| v.is_finite());
        let value = if n.is_some() {
            format!("{}%", text(&p["value"]))
        } else {
            text(&p["value"]).into()
        };
        let scale = aqb_services::effective_menu_scale(cfg).clamp(0.3, 2.2);
        let label = if preview {
            "AgentQuotaBar 原生预览"
        } else {
            "AgentQuotaBar"
        };
        let hint = format!("{label}　{}", text(&p["tooltip"]));
        self.button.setToolTip(Some(&ns(&hint)));
        self.button.setAccessibilityLabel(Some(&ns(label)));
        self.button.setAccessibilityHelp(Some(&ns(&hint)));
        let key = (id.to_owned(), value.clone(), scale.to_bits(), n.is_some());
        let logo = 12. * scale;
        let h = (15.4 * scale + 2.).ceil();
        let s = if n.is_some() { 8.5 } else { 9.5 } * scale;
        let pad = if n.is_some() { 0. } else { 2. * scale };
        let width = measure(Style::Forest, Face::Digit, s, &value).width;
        let width = if n.is_some() {
            width.max(measure(Style::Forest, Face::Digit, s, "88%").width)
        } else {
            width
        };
        let x = pad + logo + 2.5 * scale;
        let track = rect(x, 1.5 * scale, width, (1.25 * scale).max(1.));
        let size = NSSize::new((x + width + pad).ceil(), h);
        if self.key != key {
            let img = bitmap(size, false, || {
                let area = rect(pad, (h - logo) / 2., logo, logo);
                if id == "quota" || id.is_empty() {
                    crate::drawing::Art::default().icon(
                        area,
                        "gauge.with.dots.needle.50percent",
                        Color(0),
                        false,
                    );
                } else {
                    crate::drawing::Art::default().icon(area, id, Color(0), true);
                }
                if n.is_some() {
                    NSColor::blackColor()
                        .colorWithAlphaComponent(0.22)
                        .setFill();
                    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame(track), 1., 1.)
                        .fill();
                }
                let area = rect(x, if n.is_some() { scale } else { 0. }, width, h);
                crate::drawing::write(
                    area,
                    Style::Forest,
                    &value,
                    Face::Digit,
                    s,
                    Color(0),
                    Align::Center,
                );
            });
            img.setTemplate(true);
            self.button.setImage(Some(&img));
            self.key = key;
        }
        let color = match text(&p["severity"]) {
            "critical" => t.red,
            "tight" => t.amber,
            "healthy" => t.healthy,
            _ => t.muted,
        };
        let line = n.filter(|p| *p > 0.).map(|left| {
            (
                rect(
                    track.x,
                    track.y,
                    (track.w * left.min(100.) / 100.).max(track.h),
                    track.h,
                ),
                color,
            )
        });
        if self.line.ivars().bar.replace(line) != line {
            self.line.setNeedsDisplay(true)
        }
    }
    pub(super) fn location(&self) -> NSPoint {
        self.anchor
            .or_else(|| {
                self.button.window().map(|w| {
                    let b = w.frame();
                    NSPoint::new(b.origin.x + b.size.width * 0.5, b.origin.y)
                })
            })
            .unwrap_or_else(NSEvent::mouseLocation)
    }
}
impl Drop for Bar {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

// Bind the actual action, including the provider ID, to the item. A refresh
// posted while AppKit tracks a menu must not retarget the user's selection.
define_class!(
    #[unsafe(super=NSObject)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Action]
    struct AQBMenuCommand;
);
pub(super) fn command(item: &NSMenuItem) -> Option<Action> {
    if !item.isEnabled() {
        return None;
    }
    let payload = item
        .representedObject()?
        .downcast::<AQBMenuCommand>()
        .ok()?;
    Some(payload.ivars().clone())
}

struct Row {
    title: String,
    action: Action,
    checked: bool,
}
impl Row {
    fn new(title: &str, action: Action) -> Self {
        Self {
            title: title.into(),
            action,
            checked: false,
        }
    }
    fn key(&self) -> &'static str {
        match self.action {
            Action::Show(Pane::History) => "h",
            Action::Show(Pane::Settings) => ",",
            Action::Refresh(None) => "r",
            _ => "",
        }
    }
    fn add(self, menu: &NSMenu, delegate: &Delegate) {
        let mtm = delegate.mtm();
        // SAFETY: NSMenuItem retains the NSObject payload. The app delegate
        // implements -command: and outlives this synchronous menu.
        unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &ns(&self.title),
                Some(sel!(command:)),
                &ns(self.key()),
            );
            item.setEnabled(self.action != Action::None);
            item.setState(self.checked as isize);
            let payload = AQBMenuCommand::alloc(mtm).set_ivars(self.action);
            let payload: Retained<AQBMenuCommand> = msg_send![super(payload), init];
            item.setRepresentedObject(Some(&payload));
            item.setTarget(Some(delegate));
            menu.addItem(&item);
        }
    }
}
fn display_choices(cfg: &Value, snapshot: &Value) -> Vec<Row> {
    let mode = cfg["menuBarMode"].as_str().unwrap_or("auto");
    let mut rows = Vec::new();
    for (title, key) in [("最近使用", "auto"), ("额度优先", "merged")] {
        rows.push(Row {
            title: title.into(),
            action: Action::set("menuBarMode", key),
            checked: mode == key,
        });
    }
    for id in services::display_order(cfg, snapshot) {
        if settings::is_hidden(cfg, &id) || cfg["providers"][&id]["enabled"] == false {
            continue;
        }
        rows.push(Row {
            title: aqb_providers::feed_name(snapshot, &id)
                .unwrap_or_else(|| caption_name(&id))
                .into(),
            action: Action::Patch(json!({"menuBarMode":"fixed","menuBarProvider":id})),
            checked: mode == "fixed" && cfg["menuBarProvider"] == id,
        });
    }
    rows
}
fn refresh_selected(choices: &[Row], id: &str) -> Action {
    if choices
        .iter()
        .any(|row| matches!(&row.action, Action::Patch(v) if v["menuBarProvider"] == id))
    {
        Action::single(id)
    } else {
        Action::None
    }
}
fn login_row(login: &Value, pending: bool, preview: bool) -> Row {
    if preview {
        return Row::new("登录时启动", Action::None);
    }
    if pending {
        return Row::new("正在更新登录项…", Action::None);
    }
    if let Some(checked) = settings::login_enabled(login) {
        Row {
            title: "登录时启动".into(),
            action: Action::LoginItem,
            checked,
        }
    } else {
        let title = if login["status"] == "requiresApproval" || login["requiresApproval"] == true {
            "允许登录时启动…"
        } else {
            "查看登录项设置…"
        };
        Row::new(title, Action::Open("login-items".into()))
    }
}
fn checkin_row(status: &Value, panel: &overview::Panel, live: bool) -> Row {
    if panel.checking {
        return Row::new("正在签到…", Action::None);
    }
    if status["canClaim"] != true || status["completed"] == true || !live {
        return Row::new(
            if status["completed"] == true {
                "今日签到记录…"
            } else {
                "签到设置…"
            },
            Action::Settings(3),
        );
    }
    if panel.offline || panel.refreshing {
        return Row::new("立即签到", Action::None);
    }
    Row::new("立即签到", Action::Checkin)
}
impl App {
    pub(super) fn context_menu(&mut self) {
        if self.paths.preview || self.system_changes.pending() {
            self.popup_menu();
            return;
        }
        // Settings may never have opened. Read ServiceManagement on a worker,
        // and ignore late callbacks after another mouse-down or a system write.
        let ticket = self.bar.menu_request;
        let base = self.raw["checkin"].clone();
        let revision = self.system_changes.revision;
        jobs::work(
            self.paths.clone(),
            |p| {
                Ok(
                    json!({"login":aqb_system::login_status(),"disk":services::read_config(&p.config).ok()}),
                )
            },
            move |app, status| {
                if ticket != app.bar.menu_request || app.exiting {
                    return;
                }
                if revision == app.system_changes.revision {
                    let mut status = status.unwrap_or_default();
                    app.settings.login = status["login"].take();
                    app.accept_receipts(&base, &status["disk"]);
                }
                app.popup_menu();
            },
        );
    }
    fn checkin_choice(&self) -> Row {
        checkin_row(
            &services::checkin_status(&self.cfg, now()),
            &self.panel,
            !self.paths.preview && self.supervisor_ready(),
        )
    }
    pub(super) fn menu_action(&mut self, action: Action) {
        // Recheck mutable conditions after AppKit's nested tracking loop.
        let action = match action {
            Action::Checkin => self.checkin_choice().action,
            Action::LoginItem => {
                login_row(
                    &self.settings.login,
                    self.system_changes.pending(),
                    self.paths.preview,
                )
                .action
            }
            _ => action,
        };
        if action != Action::None {
            self.perform(Pane::Quota, action);
        }
    }
    fn popup_menu(&self) {
        let mtm = self.mtm;
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns("AgentQuotaBar"));
        menu.setAutoenablesItems(false);
        let add = |row: Row| row.add(&menu, &self.delegate);
        add(Row::new("额度概览", Action::Show(Pane::Quota)));
        add(Row::new("用量历史", Action::Show(Pane::History)));
        add(Row::new("设置…", Action::Show(Pane::Settings)));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(Row::new("刷新额度", Action::Refresh(None)));
        let choices = display_choices(&self.cfg, &self.snapshot);
        add(Row::new(
            "刷新当前服务",
            refresh_selected(&choices, &self.bar.selected),
        ));
        let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns("菜单栏显示"));
        sub.setAutoenablesItems(false);
        for (index, row) in choices.into_iter().enumerate() {
            if index == 2 {
                sub.addItem(&NSMenuItem::separatorItem(mtm));
            }
            row.add(&sub, &self.delegate);
        }
        // SAFETY: the submenu header has no selector.
        unsafe {
            menu.addItemWithTitle_action_keyEquivalent(&ns("菜单栏显示"), None, &ns(""))
                .setSubmenu(Some(&sub));
        }
        add(Row::new("服务与账户", Action::Settings(2)));
        add(self.checkin_choice());
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(login_row(
            &self.settings.login,
            self.system_changes.pending(),
            self.paths.preview,
        ));
        add(Row::new("退出 Agent 额度", Action::Quit));
        self.bar.item.setMenu(Some(&menu));
        // SAFETY: the menu, delegate and status button are retained through tracking.
        unsafe { self.bar.button.performClick(None) };
        self.bar.item.setMenu(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_choices_follow_display_order_and_apply_an_atomic_patch() {
        let mut cfg = services::default_config();
        cfg["providerOrder"] = json!(["workbuddy", "demo", "trae", "codex"]);
        cfg["providers"]["trae"]["enabled"] = json!(false);
        cfg["hiddenProviders"] = json!(["codex"]);
        let snap = json!({"providers":[{"id":"demo"},{"id":"demo"},{"id":"bad/path"}]});
        let rows = display_choices(&cfg, &snap);
        assert_eq!(rows[0].action, Action::set("menuBarMode", "auto"));
        assert!(rows[0].checked);
        assert_eq!(rows[1].action, Action::set("menuBarMode", "merged"));
        assert_eq!(rows[2].title, "WorkBuddy");
        assert_eq!(rows[3].title, "demo");
        assert_eq!(rows.iter().filter(|r| r.title == "demo").count(), 1);
        assert_eq!(refresh_selected(&rows, "demo"), Action::single("demo"));
        for id in ["codex", "trae", "quota", "", "bad/path"] {
            assert_eq!(refresh_selected(&rows, id), Action::None);
        }
        let Action::Patch(patch) = &rows[3].action else {
            panic!("expected atomic choice")
        };
        let mut updated = services::validate_settings(&cfg, patch).unwrap();
        assert_eq!(updated["menuBarMode"], "fixed");
        assert_eq!(updated["menuBarProvider"], "demo");
        let selected = |cfg: &Value| {
            display_choices(cfg, &snap)
                .into_iter()
                .filter(|r| r.checked)
                .map(|r| r.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(selected(&updated), ["demo"]);
        updated["menuBarProvider"] = json!("codex");
        assert!(selected(&updated).is_empty());
        updated["menuBarMode"] = json!("merged");
        assert_eq!(selected(&updated), ["额度优先"]);
    }

    #[test]
    fn menu_uses_only_valid_custom_titles() {
        let cfg = services::default_config();
        let titles = |name: &str| {
            let snap = json!({"providers":[{"id":"team-quota","name":name},{"id":"codex","name":"other"}]});
            let rows = display_choices(&cfg, &snap);
            assert!(rows.iter().any(|r| r.title == "Codex"));
            rows.into_iter().find(|r| matches!(&r.action,Action::Patch(p) if p["menuBarProvider"] == "team-quota")).unwrap().title
        };
        assert_eq!(titles(" 研发额度 "), "研发额度");
        for unsafe_name in [
            "",
            "CODEX",
            "豆包",
            "A\nB",
            "A\u{202e}1",
            "https://example.invalid",
            &"A".repeat(33),
        ] {
            assert_eq!(titles(unsafe_name), "team-quota");
        }
    }
    #[test]
    fn login_toggle_requires_a_confirmed_system_state() {
        for (status, enabled) in [("notRegistered", false), ("enabled", true)] {
            let value = json!({"status":status,"enabled":enabled});
            let row = login_row(&value, false, false);
            assert_eq!(row.action, Action::LoginItem);
            assert_eq!(row.checked, enabled);
            assert_eq!(login_row(&value, true, false).action, Action::None);
            assert_eq!(login_row(&value, false, true).action, Action::None);
        }
        for bad in [
            Value::Null,
            json!({"status":"enabled","enabled":false}),
            json!({"status":"unknown"}),
        ] {
            assert_eq!(
                login_row(&bad, false, false).action,
                Action::Open("login-items".into())
            );
        }
        let waiting = json!({"status":"requiresApproval","enabled":false});
        assert_eq!(
            login_row(&waiting, false, false).action,
            Action::Open("login-items".into())
        );
    }

    #[test]
    fn a_settled_day_is_not_a_reward_receipt() {
        let status = json!({"completed":true,"canClaim":false,"results":{"trae":"无签到","workbuddy":"无签到"}});
        let row = checkin_row(&status, &overview::Panel::default(), true);
        assert_eq!(row.title, "今日签到记录…");
        assert_eq!(row.action, Action::Settings(3));
    }

    #[test]
    fn only_ready_and_online_manual_claims_are_actionable() {
        let t = 1_767_225_600;
        let mut cfg = services::default_config();
        let panel = overview::Panel::default();
        let action =
            |cfg: &Value| checkin_row(&services::checkin_status(cfg, t), &panel, true).action;
        assert_eq!(action(&cfg), Action::Settings(3));
        cfg["providers"]["workbuddy"]["clientMode"] = json!("installed");
        cfg["checkin"]["auto"] = json!(false);
        let ready = services::checkin_status(&cfg, t);
        assert_eq!(checkin_row(&ready, &panel, true).action, Action::Checkin);
        cfg["providers"]["workbuddy"]["enabled"] = json!(false);
        assert_eq!(action(&cfg), Action::Settings(3));
        cfg["providers"]["workbuddy"]["enabled"] = json!(true);
        cfg["checkin"]["claimDates"]["workbuddy"] = json!("2099-01-01");
        assert_eq!(action(&cfg), Action::Settings(3));
        assert_eq!(
            checkin_row(&ready, &panel, false).action,
            Action::Settings(3)
        );
        for disabled in [
            json!({}),
            json!({"canClaim":"true"}),
            json!({"canClaim":false}),
            json!({"canClaim":true,"completed":true}),
        ] {
            assert_eq!(
                checkin_row(&disabled, &panel, true).action,
                Action::Settings(3)
            );
        }
        for (offline, refreshing, checking) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let panel = overview::Panel {
                offline,
                refreshing,
                checking,
                ..Default::default()
            };
            assert_eq!(checkin_row(&ready, &panel, true).action, Action::None);
        }
    }

    #[test]
    fn quit_requires_explicit_selection() {
        assert_eq!(Row::new("退出", Action::Quit).key(), "");
        assert_eq!(Row::new("刷新", Action::Refresh(None)).key(), "r");
    }
}
