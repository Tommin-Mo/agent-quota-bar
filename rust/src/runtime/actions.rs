//! Actions are routed by their owning window. Account fields are never copied
//! into snapshots, settings status labels, diagnostic reports or log messages.
use super::*;
use accounts::Effect;
use aqb_services::verified_account_reading as verified;
use jobs::work;
fn changed_key(patch: &Value, key: &str) -> bool {
    patch.get(key).is_some()
}
fn read<'a>(cfg: &'a Value, key: &str) -> &'a Value {
    key.split('.').fold(cfg, |v, k| &v[k])
}
fn with_selected(cfg: &Value, snap: &Value, key: &str, val: &Value) -> Value {
    let mut patch = json!({(key):val});
    if key == "menuBarMode" && val == "fixed" {
        let seq = services::display_order(cfg, snap);
        let visible =
            |s: &str| !settings::is_hidden(cfg, s) && cfg["providers"][s]["enabled"] != false;
        let current = text(&cfg["menuBarProvider"]);
        if !seq.iter().any(|id| id == current && visible(id)) {
            if let Some(id) = seq.iter().find(|id| visible(id)) {
                patch["menuBarProvider"] = json!(id);
            }
        }
    }
    patch
}
// A completed write replaces the persisted baseline, but later user changes
// are already visible. Replay those edits in order, never into the baseline.
fn replay_pending(cfg: &mut Value, pending: &VecDeque<Value>) {
    for patch in pending {
        if let Ok(next) = services::validate_settings(cfg, patch) {
            *cfg = next;
        }
    }
}
fn validate_queued_settings(
    cfg: &Value,
    patch: &Value,
    account_writing: bool,
) -> Result<Value, String> {
    // Enabling an automatic claim binds it to the current credential revision.
    // Replaying that permission against a different account would be unsafe.
    if account_writing && patch["checkin.doubao.enabled"] == true {
        return Err("正在保存账户，请稍后再开启豆包自动签到".into());
    }
    services::validate_settings(cfg, patch)
}
#[derive(Default)]
pub(super) struct SystemChanges {
    queue: VecDeque<SystemChange>,
    writing: bool,
    pub(super) revision: u64,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum SystemChange {
    Login(bool),
    Notification(bool),
    Reminder(Option<u8>),
    TestNotification,
}
impl SystemChanges {
    pub(super) fn pending(&self) -> bool {
        self.writing || !self.queue.is_empty()
    }
    fn enqueue(&mut self, change: SystemChange) {
        // Only supersede changes that have not started. Preserve the order
        // between permission requests and the changes that depend on them.
        if let Some(last) = self.queue.back_mut().filter(|last| {
            matches!(
                (**last, change),
                (SystemChange::Login(_), SystemChange::Login(_))
                    | (SystemChange::Reminder(_), SystemChange::Reminder(_))
            )
        }) {
            *last = change;
        } else {
            self.queue.push_back(change);
        }
        self.revision = self.revision.wrapping_add(1);
    }
}
impl App {
    pub(super) fn writing(&self) -> bool {
        // A claim can already be reserved on disk while the provider's
        // confirmation and its receipt are still in flight.
        self.panel.checking
            || self.account_writing
            || self.save_busy
            || !self.pending_settings.is_empty()
            || self.system_changes.pending()
    }
    pub(super) fn request_quit(&self) {
        // NSApplication may run a nested loop. Let go of the App borrow first.
        DispatchQueue::main().exec_async(|| {
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).terminate(None);
            }
        });
    }
    pub(super) fn finish_writes(&mut self, ok: bool) {
        if !self.exiting || (ok && self.writing()) {
            return;
        }
        self.exiting = false;
        if ok {
            self.request_quit();
        } else {
            if !self.has(Pane::Settings) {
                self.show(Pane::Settings);
            }
            self.signal("更改未能保存，已取消退出，请检查设置", true);
        }
    }
    pub(super) fn perform(&mut self, pane: Pane, action: Action) {
        if pane == Pane::Accounts {
            if !self.has(pane) {
                return;
            }
            if !matches!(
                action,
                Action::Show(_)
                    | Action::Open(_)
                    | Action::Reveal(_)
                    | Action::Account(_)
                    | Action::Escape
                    | Action::Close
                    | Action::Quit
                    | Action::ImportAgent
                    | Action::CopyAgentTemplate
            ) {
                self.account_action(action);
                return;
            }
        }
        match action {
            Action::Show(pane) => self.show(pane),
            Action::Escape if pane == Pane::Quota && self.panel.expanded.take().is_some() => {
                self.redraw(Pane::Quota, Motion::Expand);
            }
            Action::Escape | Action::Close => self.close(pane),
            Action::Quit => self.request_quit(),
            Action::Refresh(id) => self.refresh(id.into_iter().collect()),
            Action::Checkin => self.checkin(true),
            Action::Appearance => {
                self.save(json!({"appearance":if self.theme().dark{"light"}else{"dark"}}))
            }
            Action::Expand(id) => {
                if self.panel.expanded.as_deref() == Some(&id) {
                    self.panel.expanded = None
                } else {
                    self.panel.expanded = Some(id);
                }
                self.redraw(Pane::Quota, Motion::Expand);
            }
            Action::Settings(tab) if tab < settings::TABS.len() => {
                self.end_palette();
                self.settings.tab = tab;
                self.settings.page = 0;
                self.settings.message.clear();
                self.settings.error = false;
                self.settings.custom_proxy = false;
                if self.has(Pane::Settings) {
                    self.close(Pane::Quota);
                    self.redraw(Pane::Settings, Motion::Page);
                    self.windows[&Pane::Settings].activate();
                    self.settings_status();
                } else {
                    self.show(Pane::Settings);
                }
            }
            Action::Page(delta) => {
                let value = match pane {
                    Pane::Quota => &mut self.panel.page,
                    Pane::History => &mut self.ledger.page,
                    Pane::Settings if self.settings.tab == 2 => &mut self.settings.page,
                    _ => return,
                };
                // A resize, refresh or collapse may have clamped the displayed
                // page. Apply both arrows and wheel events to that visible page.
                if let Some(page) = self
                    .windows
                    .get(&pane)
                    .and_then(|s| s.canvas.page_after(delta))
                {
                    *value = page;
                    self.redraw(pane, Motion::Page);
                }
            }
            Action::ShowDay(_) | Action::ShiftDay(_) | Action::ShiftMonth(_) | Action::Today => {
                let month = self.ledger.day().format("%Y-%m").to_string();
                if self.ledger.choose(&action) {
                    self.close(Pane::Details);
                    let moved = self.ledger.day().format("%Y-%m").to_string() != month;
                    self.redraw(
                        Pane::History,
                        if moved {
                            Motion::Month
                        } else {
                            Motion::Day(self.ledger.day())
                        },
                    );
                }
            }
            Action::Info => self.show_details("#levels".to_string()),
            Action::Details(id) => self.show_details(id),
            Action::Account(id) => {
                if self.has(Pane::Accounts)
                    && self
                        .accounts
                        .as_ref()
                        .is_some_and(|a| !a.is_listing() || a.id == id)
                {
                    self.show(Pane::Accounts);
                    return;
                }
                self.close(Pane::Accounts);
                self.accounts = Some(Accounts::new(&id));
                self.show(Pane::Accounts)
            }
            Action::Reorder(id, by) => {
                if let Some(patch) =
                    settings::reorder(&self.cfg, &self.snapshot, &id, by, pane == Pane::Quota)
                {
                    if pane == Pane::Settings {
                        if let Some(page) = settings::page_for_service(&patch, &id) {
                            self.settings.page = page;
                        }
                    }
                    self.save(patch);
                }
            }
            Action::Color(key) => self.palette(key),
            Action::Toggle(key) => self.toggle(&key),
            Action::Set(key, val) => self.set(&key, val),
            Action::Patch(patch) => self.save(patch),
            Action::LoginItem => self.login_item(),
            Action::Notify => self.notifications(false),
            Action::TestNotification => {
                if !self.local_only() {
                    self.queue_system(SystemChange::TestNotification)
                }
            }
            Action::Open(address) => {
                if !self.local_only() && !io::open(&address) {
                    self.signal("打开失败，请检查系统设置或应用安装", true);
                }
            }
            Action::Reveal(k) => {
                if !self.local_only() && !io::reveal(&self.paths, &k) {
                    if pane == Pane::Accounts {
                        self.account_notice("文件或目录不可用，请检查接入目录", true);
                    } else {
                        self.signal("目标暂时不存在", true);
                    }
                }
            }
            Action::TestConn | Action::Diagnostics => {
                self.diagnostic(matches!(action, Action::TestConn))
            }
            Action::CopyAgentTemplate => {
                if !self.local_only() {
                    if io::template() {
                        self.account_notice("已复制模板", false);
                    } else {
                        self.account_notice("未能写入剪贴板", true);
                    }
                }
            }
            Action::ImportAgent => self.import_file(),
            _ => {}
        }
    }
    fn show_details(&mut self, id: String) {
        self.ledger.detail = id;
        self.redraw(Pane::Details, Motion::Page);
        self.show(Pane::Details);
    }
    fn local_only(&mut self) -> bool {
        if !self.paths.preview {
            return false;
        }
        if self.has(Pane::Accounts) {
            self.account_notice("预览中不会操作真实账户或系统设置", false)
        } else {
            self.signal("预览中不会修改系统设置或访问网络", false)
        }
        true
    }
    fn toggle(&mut self, key: &str) {
        if let Some(id) = key.strip_prefix("visible.") {
            let mut patch = settings::toggle_hidden(&self.cfg, id);
            if self.cfg["providers"][id]["enabled"] == false {
                patch[format!("providers.{id}.enabled")] = json!(true);
                patch["hiddenProviders"] = json!(list(&self.cfg["hiddenProviders"])
                    .iter()
                    .filter(|v| **v != id)
                    .collect::<Vec<_>>());
            }
            if self.cfg["menuBarMode"] == "fixed"
                && self.cfg["menuBarProvider"] == id
                && list(&patch["hiddenProviders"]).iter().any(|v| v == id)
            {
                patch["menuBarMode"] = json!("auto");
            }
            self.save(patch);
            return;
        }
        let value = read(&self.cfg, key) != true;
        if value && key == "notifications.enabled" && self.settings.notification["enabled"] != true
        {
            self.notifications(true);
            return;
        }
        if value && key == "checkin.doubao.enabled" && !self.paths.installed() {
            self.signal("只有正式安装的应用可以启用豆包后台签到", true);
            return;
        }
        self.save(json!({(key):value}))
    }
    fn set(&mut self, key: &str, val: Value) {
        if key == "reminder" {
            self.reminder(&val);
            return;
        }
        if key == "proxy" && val == "custom" {
            self.settings.custom_proxy = true;
            self.redraw(Pane::Settings, Motion::Page);
            return;
        }
        if key == "proxy.input" {
            let Some(s) = self.windows.get(&Pane::Settings) else {
                return;
            };
            let data = s.canvas.inputs();
            let value = text(&data["proxy"]).trim();
            if !services::valid_proxy(value) || value.is_empty() {
                self.signal("请输入完整的代理地址和端口", true);
                return;
            }
            self.settings.custom_proxy = false;
            self.save(json!({"proxy":value}));
            return;
        }
        if key == "proxy" {
            self.settings.custom_proxy = false;
        }
        if key == "designTheme" {
            self.end_palette();
        }
        self.save(with_selected(&self.cfg, &self.snapshot, key, &val))
    }
    pub(super) fn save(&mut self, patch: Value) {
        if !self.supervisor_ready() {
            self.signal("正在读取配置，请稍后再试", true);
            return;
        }
        match validate_queued_settings(&self.cfg, &patch, self.account_writing) {
            Ok(candidate) => {
                self.revision = self.revision.wrapping_add(1);
                if self.paths.preview {
                    if let Ok(raw) = services::validate_settings(&self.raw, &patch) {
                        self.adopt(raw);
                    }
                    self.cfg = candidate;
                    self.changed(&patch);
                    return;
                }
                self.cfg = candidate;
                self.pending_settings.push_back(patch.clone());
                self.changed(&patch);
                self.flush();
            }
            Err(s) => {
                self.signal(&s, true);
                self.redraw(Pane::Settings, Motion::None);
            }
        }
    }
    fn adopt_write(&mut self, raw: Value) {
        self.adopt(raw);
        replay_pending(&mut self.cfg, &self.pending_settings);
    }
    fn update_widget(&mut self) {
        if self.paths.preview {
            return;
        }
        work(
            self.paths.clone(),
            |p| aqb_runtime_core::update_widget(&p.home, &p.config),
            |app, result| {
                if !result.as_ref().is_ok_and(|v| jobs::warning(v).is_none()) {
                    app.signal("小组件未能更新，稍后刷新", true)
                }
            },
        );
    }
    fn flush(&mut self) {
        if self.save_busy || self.account_writing {
            return;
        }
        let Some(patch) = self.pending_settings.front().cloned() else {
            return;
        };
        self.save_busy = true;
        let base = self.raw.clone();
        work(
            self.paths.clone(),
            move |p| services::save_config(&p.config, &base, &patch),
            |a, result| {
                a.save_busy = false;
                let patch = a.pending_settings.pop_front().unwrap_or_default();
                let meta = changed_key(&patch, "lastActiveAt");
                let ok = result.is_ok();
                match result {
                    Ok(raw) => {
                        a.adopt_write(raw);
                        if !meta && a.pending_settings.is_empty() && a.has(Pane::Settings) {
                            a.signal("已保存", false);
                        }
                        if changed_key(&patch, "hiddenProviders")
                            || changed_key(&patch, "providerOrder")
                        {
                            a.update_widget();
                        }
                        if changed_key(&patch, "hiddenProviders") || changed_key(&patch, "proxy") {
                            a.refresh(vec![])
                        }
                    }
                    Err(s) => {
                        a.cfg = services::effective_config(&a.raw);
                        a.pending_settings.clear();
                        a.changed(&patch);
                        a.signal(&s, true)
                    }
                }
                a.flush();
                a.finish_writes(ok);
            },
        )
    }
    fn palette(&mut self, key: String) {
        let t = self.theme();
        let val = match key.as_str() {
            "healthyColor" => t.healthy,
            "warningColor" => t.amber,
            "dangerColor" => t.red,
            _ => return,
        };
        self.color_key = Some(key);
        let p = NSColorPanel::sharedColorPanel(self.mtm);
        p.setShowsAlpha(false);
        p.setContinuous(false);
        // SAFETY: the retained delegate outlives the color panel's action target.
        unsafe {
            p.setAction(None);
            p.setColor(&crate::drawing::tint(val));
            p.setTarget(Some(&self.delegate));
            p.setAction(Some(sel!(pickedColor:)));
        }
        p.makeKeyAndOrderFront(None);
    }
    pub(super) fn end_palette(&mut self) {
        if self.color_key.take().is_some() {
            let p = NSColorPanel::sharedColorPanel(self.mtm);
            unsafe {
                p.setTarget(None);
                p.setAction(None);
            }
            p.orderOut(None);
        }
    }
    pub(super) fn picked(&mut self, val: String) {
        if let Some(k) = &self.color_key {
            self.save(json!({(format!("style.{k}")):val,(format!("style.customColors.{k}")):true}));
        }
    }

    fn login_item(&mut self) {
        if self.local_only() {
            return;
        }
        // A queued click may arrive after the system status has changed.
        if let Some(enabled) = settings::login_enabled(&self.settings.login) {
            self.settings.login = json!({"status":"updating"});
            self.queue_system(SystemChange::Login(!enabled));
        }
    }
    fn notifications(&mut self, enable: bool) {
        if self.local_only() {
            return;
        }
        if matches!(
            text(&self.settings.notification["status"]),
            "denied" | "authorized" | "provisional" | "ephemeral"
        ) {
            io::open("notifications");
            return;
        }
        self.queue_system(SystemChange::Notification(enable))
    }
    fn reminder(&mut self, v: &Value) {
        if self.local_only() {
            return;
        }
        if !v.is_null() && v.as_u64().is_none_or(|h| h > 23) {
            self.signal("选择的时间无效", true);
            return;
        }
        let h = v.as_u64().map(|h| h as u8);
        self.settings.reminder = h;
        self.queue_system(SystemChange::Reminder(h))
    }
    fn queue_system(&mut self, change: SystemChange) {
        self.system_changes.enqueue(change);
        self.redraw(Pane::Settings, Motion::Value);
        self.flush_system()
    }
    fn flush_system(&mut self) {
        if self.system_changes.writing {
            return;
        }
        let Some(change) = self.system_changes.queue.pop_front() else {
            return;
        };
        self.system_changes.writing = true;
        work(
            self.paths.clone(),
            move |_| match change {
                SystemChange::Login(v) => aqb_system::set_login(v),
                SystemChange::Notification(_) => aqb_system::request_notifications(),
                SystemChange::Reminder(hour) => {
                    if hour.is_some() && aqb_system::request_notifications()?["enabled"] != true {
                        return Err("未获得通知权限".into());
                    }
                    aqb_system::set_doubao_reminder(hour)?;
                    Ok(Value::Null)
                }
                SystemChange::TestNotification => {
                    aqb_system::send_notification(
                        "Agent 额度",
                        "通知可用。余额低于你设置的阈值时，会在这里提醒你。",
                    )?;
                    Ok(Value::Null)
                }
            },
            move |a, result| {
                let ok = result.is_ok();
                a.system_changes.writing = false;
                if !ok && matches!(change, SystemChange::Login(_)) {
                    a.settings.login = Value::Null;
                }
                match result {
                    Err(_) => a.signal(
                        match change {
                            SystemChange::Login(_) => "无法修改登录项，请检查应用的安装位置",
                            SystemChange::Notification(_) => "通知权限未确认，请在系统设置中检查",
                            SystemChange::Reminder(_) => "未能设置签到提醒，请检查通知权限",
                            SystemChange::TestNotification => "测试通知未能送达，请检查系统权限",
                        },
                        true,
                    ),
                    Ok(value) => match change {
                        SystemChange::Login(_)
                            if !a
                                .system_changes
                                .queue
                                .iter()
                                .any(|v| matches!(v, SystemChange::Login(_))) =>
                        {
                            a.settings.login = value
                        }
                        SystemChange::Notification(enable) => {
                            a.settings.notification = value;
                            if enable && a.settings.notification["enabled"] == true {
                                a.save(json!({"notifications.enabled":true}));
                            }
                        }
                        SystemChange::TestNotification => a.signal("系统已接收测试通知", false),
                        _ => {}
                    },
                }
                a.flush_system();
                if !a.system_changes.pending() && !a.exiting {
                    a.settings_status()
                }
                a.redraw(Pane::Settings, Motion::Value);
                a.finish_writes(ok);
            },
        );
    }
    fn diagnostic(&mut self, probe: bool) {
        if self.local_only() {
            return;
        }
        let item = if probe {
            &mut self.settings.probes
        } else {
            &mut self.settings.diagnostics
        };
        if *item == "busy" {
            return;
        }
        *item = json!("busy");
        self.redraw(Pane::Settings, Motion::None);
        let Some(s) = self.windows.get(&Pane::Settings) else {
            return;
        };
        let token = s.serial;
        work(
            self.paths.clone(),
            move |p| {
                Ok(if probe {
                    aqb_system::probe_endpoints()
                } else {
                    aqb_system::inspect_install(&p.home, &p.config)
                })
            },
            move |a, out| {
                if !a.is_window(Pane::Settings, token) {
                    return;
                }
                let ok = out.is_ok();
                if probe {
                    a.settings.probes = out.unwrap_or_default()
                } else {
                    a.settings.diagnostics = out.unwrap_or_default()
                }
                if !ok {
                    a.signal("操作未完成，请重新检查", true);
                    return;
                }
                a.redraw(Pane::Settings, Motion::Value);
                if a.settings.tab == 4 {
                    a.redraw(Pane::About, Motion::Page);
                    a.show(Pane::About);
                }
            },
        );
    }
    fn import_file(&mut self) {
        if self.local_only() {
            return;
        }
        let Some(path) = io::choose_file(self.mtm) else {
            return;
        };
        let Some(s) = self.windows.get(&Pane::Accounts) else {
            return;
        };
        let token = s.serial;
        work(
            self.paths.clone(),
            move |p| io::import(&p.config, &path),
            move |a, result| {
                let status = result.and_then(|out| {
                    let row = &out["row"];
                    if !services::merge_import(&mut a.snapshot, row) {
                        return Err("已导入文件，保留较新的读数".into());
                    }
                    a.publish();
                    a.redraw(Pane::Quota, Motion::None);
                    a.redraw(Pane::Settings, Motion::None);
                    if row["status"] == "ok" && row["cached"] != true {
                        a.imported_history();
                    }
                    if let Some(warning) = jobs::warning(&out) {
                        return Err(warning);
                    }
                    if row["status"] == "disabled" {
                        Ok("文件已导入，该服务已停用")
                    } else if settings::is_hidden(&a.cfg, text(&row["id"])) {
                        Ok("文件已导入，该服务已隐藏")
                    } else if row["cached"] == true {
                        Ok("文件已导入，采样已超过 15 分钟")
                    } else {
                        Ok("已导入额度快照")
                    }
                });
                if a.is_window(Pane::Accounts, token) {
                    match status {
                        Ok(message) => a.account_notice(message, false),
                        Err(s) => a.account_notice(&s, true),
                    }
                }
            },
        )
    }
    fn account_notice(&mut self, msg: &str, error: bool) {
        if let Some(acc) = self.accounts.as_mut() {
            acc.notice(msg, error);
        }
        self.redraw(Pane::Accounts, Motion::Value)
    }
    fn account_action(&mut self, action: Action) {
        let Some(shell) = self.windows.get(&Pane::Accounts) else {
            return;
        };
        let Some(page) = self.accounts.as_mut() else {
            return;
        };
        let token = shell.serial;
        if !self.account_writing && matches!(action, Action::CancelAccount) {
            self.request.invalidate();
        }
        let effect = page.handle(
            &action,
            &shell.canvas.inputs(),
            &self.raw,
            &self.paths.config,
        );
        self.account_effect(effect, token, self.raw.clone(), None);
    }
    fn account_effect(&mut self, effect: Effect, serial: u64, base: Value, reading: Option<Value>) {
        let Some(page) = self.accounts.as_ref() else {
            return;
        };
        let id = page.id.clone();
        match effect {
            Effect::Close => self.close(Pane::Accounts),
            Effect::Redraw => self.redraw(Pane::Accounts, Motion::Page),
            Effect::CopyCodexLogin => {
                if self.local_only() {
                    return;
                }
                let board = NSPasteboard::generalPasteboard();
                board.clearContents();
                // SAFETY: only a fixed, plain-text command. Never include a path or account.
                let copied =
                    unsafe { board.setString_forType(&ns("codex login"), NSPasteboardTypeString) };
                self.account_notice(
                    if copied {
                        "已复制，请在终端运行"
                    } else {
                        "复制失败，请重试"
                    },
                    !copied,
                );
            }
            Effect::ChooseCodexFile => {
                if self.local_only() {
                    return;
                }
                let Some(shell) = self.windows.get(&Pane::Accounts) else {
                    return;
                };
                if shell.window.attachedSheet().is_some() {
                    return;
                }
                let ticket = self.request.issue(serial, &id);
                let panel = NSOpenPanel::openPanel(self.mtm);
                panel.setCanChooseFiles(true);
                panel.setCanChooseDirectories(false);
                panel.setAllowsMultipleSelection(false);
                panel.setResolvesAliases(false);
                panel.setShowsHiddenFiles(true);
                panel.setMessage(Some(&ns("选择 Codex 登录文件。仅填写路径，验证时读取。")));
                let weak = objc2::rc::Weak::new(&*panel);
                let done = block2::RcBlock::new(move |response: NSModalResponse| {
                    if response == NSModalResponseCancel {
                        return;
                    }
                    let path = weak
                        .load()
                        .filter(|_| response == NSModalResponseOK)
                        .and_then(|panel| panel.URL())
                        .filter(|url| url.isFileURL())
                        .and_then(|url| url.path())
                        .map(|path| path.to_string());
                    let ticket = ticket.clone();
                    post(move |a| {
                        if !a.is_window(Pane::Accounts, serial) || !a.request.accepts(&ticket) {
                            return;
                        }
                        if let Some(page) = a.accounts.as_mut().filter(|p| p.id == "codex") {
                            page.select_codex_file(path.as_deref().unwrap_or_default());
                            a.redraw(Pane::Accounts, Motion::Value);
                        }
                    });
                });
                panel.beginSheetModalForWindow_completionHandler(&shell.window, &done);
            }
            Effect::Verify(candidate) => {
                self.redraw(Pane::Accounts, Motion::None);
                let ticket = self.request.issue(serial, &id);
                if self.paths.preview {
                    if let Some(p) = self.accounts.as_mut() {
                        p.verified(false, "");
                        self.account_notice("预览模式不会发送凭据或保存账户", false);
                    }
                    return;
                }
                let check_id = id.clone();
                work(
                    self.paths.clone(),
                    move |p| {
                        aqb_runtime_core::verify_provider(&p.home, &p.config, &candidate, &check_id)
                    },
                    move |a, result| {
                        if !a.is_window(Pane::Accounts, serial) || !a.request.accepts(&ticket) {
                            return;
                        }
                        let same = a.raw["providers"][&id] == base["providers"][&id];
                        if let Some(page) = a.accounts.as_mut().filter(|p| p.id == id) {
                            let ok = same && result.as_ref().is_ok_and(|row| verified(row, &id));
                            let error = match &result {
                                Ok(row) if row["id"] == id => text(&row["error"]),
                                Ok(_) => "",
                                Err(message) => message.as_str(),
                            };
                            let effect = page.verified(ok, error);
                            let reading = result.ok().filter(|_| ok);
                            a.account_effect(effect, serial, base, reading);
                            if !same {
                                a.account_notice("账户刚刚更新，请重新验证", true)
                            }
                        }
                    },
                );
            }
            Effect::Write(_) | Effect::Switch(_) => {
                self.redraw(Pane::Accounts, Motion::None);
                let saved_id = id.clone();
                let ticket = self.request.issue(serial, &id);
                if self.paths.preview {
                    if let Some(page) = self.accounts.as_mut() {
                        page.written(false, "");
                        self.account_notice("预览模式不会保存账户", false);
                    }
                    return;
                }
                if self.save_busy || self.account_writing {
                    if let Some(p) = self.accounts.as_mut() {
                        p.written(false, "");
                    }
                    self.account_notice("正在写入其他设置，请稍后再试", true);
                    return;
                }
                self.account_writing = true;
                let previous = self.snapshot.clone();
                work(
                    self.paths.clone(),
                    move |p| match effect {
                        Effect::Switch(s) if s.provider() == saved_id => {
                            aqb_runtime_core::publish_switch(
                                &p.home,
                                &p.config,
                                &previous,
                                *s,
                                reading.ok_or("缺少连接结果")?,
                            )
                        }
                        Effect::Write(op) if op["provider"] == saved_id => {
                            let cfg = if op["op"] == "patch" {
                                services::save_config(&p.config, &base, &op["changes"])
                            } else {
                                services::update_account(&p.config, &base, &op)
                            }?;
                            Ok(json!({"config":cfg}))
                        }
                        _ => Err("服务不匹配".into()),
                    },
                    move |a, result| {
                        a.account_writing = false;
                        let ok = result.is_ok();
                        if let Ok(mut result) = result {
                            a.revision = a.revision.wrapping_add(1);
                            a.adopt_write(result["config"].take());
                            let published = result["snapshot"].is_object();
                            a.accept_observations(&mut result);
                            a.account_changed();
                            a.publish();
                            a.redraw(Pane::Settings, Motion::Value);
                            a.redraw(Pane::Quota, Motion::None);
                            if !published {
                                a.update_widget();
                                a.refresh(vec![id.clone()]);
                            }
                            if let Some(message) = jobs::warning(&result) {
                                a.signal(&message, true)
                            }
                        }
                        if a.is_window(Pane::Accounts, serial) && a.request.accepts(&ticket) {
                            if let Some(page) = a.accounts.as_mut().filter(|p| p.id == id) {
                                page.written(ok, "");
                            }
                            a.redraw(Pane::Accounts, Motion::Page);
                        }
                        a.flush();
                        a.finish_writes(ok);
                    },
                );
            }
        }
    }
}
#[derive(Default)]
pub(super) struct Requests {
    current: Option<(u64, u64, String)>,
    next: u64,
}
impl Requests {
    fn invalidate(&mut self) {
        self.current = None;
    }
    fn issue(&mut self, serial: u64, id: &str) -> (u64, u64, String) {
        self.next = self.next.wrapping_add(1);
        let ticket = (serial, self.next, id.to_owned());
        self.current = Some(ticket.clone());
        ticket
    }
    fn accepts(&self, ticket: &(u64, u64, String)) -> bool {
        self.current.as_ref() == Some(ticket)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_account_result_never_authorizes_later_write() {
        let mut requests = Requests::default();
        let a = requests.issue(1, "claude");
        requests.invalidate();
        assert!(!requests.accepts(&a));
        let b = requests.issue(1, "claude");
        assert!(!requests.accepts(&a));
        assert!(requests.accepts(&b));
        let c = requests.issue(2, "codex");
        assert!(!requests.accepts(&b));
        assert!(requests.accepts(&c));
    }
    #[test]
    fn account_verification_separates_real_balances_from_placeholders() {
        let mut row = json!({"status":"warn","id":"deepseek","sampledAt":chrono::Utc::now().to_rfc3339(),
            "metrics":[{"kind":"text","label":"余额","value":"未返回总额"}]});
        assert!(!verified(&row, "deepseek"));
        row["metrics"][0] = json!({"kind":"credit","label":"余额","value":-0.01,"currency":"CNY"});
        assert!(verified(&row, "deepseek"));
        row["id"] = json!("codex");
        for (value, accepted) in [("无限", true), ("8", true), ("未知", false)] {
            row["metrics"][0] = json!({"kind":"text","label":"积分余额","value":value});
            assert_eq!(verified(&row, "codex"), accepted);
        }
    }
    #[test]
    fn reject_cached_failed_or_unrelated_results() {
        let row = json!({"status":"ok","id":"codex","sampledAt":chrono::Utc::now().to_rfc3339(),
            "metrics":[{"kind":"percent","label":"本周","remainingPercent":0}]});
        assert!(verified(&row, "codex"));
        assert!(!verified(&row, "claude"));
        for (k, v) in [
            ("metrics", json!([])),
            (
                "metrics",
                json!([{"kind":"text","label":"积分","value":"未返回积分"}]),
            ),
            (
                "metrics",
                json!([{"kind":"percent","label":"本周","remainingPercent":-1}]),
            ),
            ("sampledAt", json!("2000-01-01T00:00:00Z")),
            ("cached", json!(true)),
            ("error", json!("error")),
            ("status", json!("unconfigured")),
        ] {
            let mut r = row.clone();
            r[k] = v;
            assert!(!verified(&r, "codex"));
        }
    }
}

#[cfg(test)]
mod queue_tests {
    use super::*;
    #[test]
    fn account_write_keeps_later_settings_visible_until_flushed() {
        let mut written = services::default_config();
        written["providers"]["codex"]["selectionRevision"] = json!("new-selection");
        let pending = VecDeque::from([
            json!({"menuBarMode":"merged"}),
            json!({"menuBarMode":"fixed","menuBarProvider":"codex"}),
            json!({"appearance":"dark", "hiddenProviders":["trae"]}),
        ]);
        let mut displayed = services::effective_config(&written);
        replay_pending(&mut displayed, &pending);
        assert_eq!(displayed["menuBarMode"], "fixed");
        assert_eq!(displayed["menuBarProvider"], "codex");
        assert_eq!(displayed["appearance"], "dark");
        assert_eq!(displayed["hiddenProviders"], json!(["trae"]));
        assert_eq!(
            displayed["providers"]["codex"]["selectionRevision"],
            "new-selection"
        );
        assert_eq!(written["menuBarMode"], "auto");
        assert_eq!(pending.len(), 3);
        let mut drained = written;
        let mut tail = pending;
        while let Some(patch) = tail.pop_front() {
            drained = services::validate_settings(&drained, &patch).unwrap();
            let mut next = services::effective_config(&drained);
            replay_pending(&mut next, &tail);
            assert_eq!(next, displayed);
        }
    }
    #[test]
    fn do_not_rebind_auto_claim_permission_while_saving_an_account() {
        let cfg = services::default_config();
        let enable = json!({"checkin.doubao.enabled":true});
        let disable = json!({"checkin.doubao.enabled":false});
        assert!(validate_queued_settings(&cfg, &enable, true)
            .unwrap_err()
            .contains("正在保存账户"));
        assert_eq!(
            validate_queued_settings(&cfg, &enable, false),
            services::validate_settings(&cfg, &enable)
        );
        assert!(validate_queued_settings(&cfg, &disable, true).is_ok());
        assert!(validate_queued_settings(&cfg, &json!({"appearance":"light"}), true).is_ok());
        assert!(validate_queued_settings(&cfg, &json!({"appearance":"invalid"}), true).is_err());
    }
    #[test]
    fn slider_and_permission_changes_cannot_reorder_each_other() {
        use SystemChange::*;
        let mut s = SystemChanges::default();
        for item in [
            Login(true),
            Login(false),
            Notification(true),
            Reminder(Some(12)),
            Reminder(None),
        ] {
            s.enqueue(item)
        }
        assert_eq!(s.queue, [Login(false), Notification(true), Reminder(None)]);
        assert!(s.pending());
        assert_eq!(s.revision, 5);
        s.queue.clear();
        s.writing = true;
        assert!(s.pending());
        s.writing = false;
        assert!(!s.pending())
    }
}
