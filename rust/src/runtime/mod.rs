//! AppKit owns the run loop. Worker closures return values, never NSObjects. A
//! queued delivery cannot re-enter an App mutation from a nested AppKit run loop.
mod actions;
mod bar;
mod io;
mod jobs;
mod windows;
use crate::{
    accounts::{self, Accounts},
    drawing::ns,
    entry::Paths,
    history, overview, settings,
    view::*,
};
use aqb_services as services;
use bar::Bar;
use chrono::Local;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::{
    define_class, msg_send,
    rc::{autoreleasepool, Retained},
    runtime::ProtocolObject,
    sel, DefinedClass, MainThreadOnly, Message,
};
use objc2_app_kit::*;
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol, NSPoint,
    NSSize, NSTimer,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};
use windows::{Motion, Shell};
fn now() -> i64 {
    Local::now().timestamp()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
type Work = Box<dyn FnOnce(&mut App)>;
thread_local! {
    static APP:RefCell<Option<App>>=const{RefCell::new(None)};
    static AFTER:RefCell<VecDeque<Work>>=const{RefCell::new(VecDeque::new())};
}
fn dispatch(f: Work) {
    APP.with(|slot| {
        let Ok(mut guard) = slot.try_borrow_mut() else {
            AFTER.with(|v| v.borrow_mut().push_back(f));
            return;
        };
        if let Some(a) = guard.as_mut() {
            f(a);
            while let Some(next) = AFTER.with(|v| v.borrow_mut().pop_front()) {
                next(a)
            }
        }
    });
}
fn post(f: impl FnOnce(&mut App) + Send + 'static) {
    DispatchQueue::main().exec_async(move || autoreleasepool(|_| dispatch(Box::new(f))));
}
fn after(ms: u64, f: impl FnOnce(&mut App) + Send + 'static) {
    if let Ok(t) = DispatchTime::try_from(Duration::from_millis(ms)) {
        let _ = DispatchQueue::main().after(t, move || autoreleasepool(|_| dispatch(Box::new(f))));
    }
}
pub fn emit(pane: Pane, action: Action) {
    post(move |a| a.perform(pane, action))
}

struct App {
    mtm: MainThreadMarker,
    delegate: Retained<Delegate>,
    paths: Paths,
    bar: Bar,
    selector: services::MenuSelector,
    windows: BTreeMap<Pane, Shell>,
    serial: u64,
    panel: overview::Panel,
    ledger: history::Ledger,
    settings: settings::Settings,
    accounts: Option<Accounts>,
    raw: Value,
    cfg: Value,
    snapshot: Value,
    supervisor: jobs::Supervisor,
    color_key: Option<String>,
    pending_settings: VecDeque<Value>,
    system_changes: actions::SystemChanges,
    exiting: bool,
    save_busy: bool,
    account_writing: bool,
    request: actions::Requests,
    revision: u64,
    last_notification: u64,
    appearance: bool,
    history_size: NSSize,
    show_time: Option<Instant>,
}
impl App {
    fn new(mtm: MainThreadMarker, d: &Delegate, paths: Paths, bar: Bar) -> Self {
        let prefs = settings::Settings {
            isolated: paths.preview,
            ..Default::default()
        };
        let defaults = services::default_config();
        let (w, h) = history::SIZE;
        Self {
            mtm,
            delegate: d.retain(),
            paths,
            bar,
            selector: Default::default(),
            windows: Default::default(),
            serial: 0,
            panel: Default::default(),
            ledger: Default::default(),
            settings: prefs,
            accounts: None,
            raw: defaults.clone(),
            cfg: defaults,
            snapshot: Value::Null,
            supervisor: Default::default(),
            color_key: None,
            pending_settings: Default::default(),
            system_changes: Default::default(),
            exiting: false,
            save_busy: false,
            account_writing: false,
            request: Default::default(),
            revision: 0,
            last_notification: 0,
            appearance: system_dark(mtm),
            history_size: NSSize::new(w, h),
            show_time: None,
        }
    }
    fn theme(&self) -> Theme {
        Theme::from_config(&self.cfg, self.appearance)
    }
    fn has(&self, pane: Pane) -> bool {
        self.windows.contains_key(&pane)
    }
    fn is_window(&self, pane: Pane, serial: u64) -> bool {
        self.windows.get(&pane).is_some_and(|w| w.serial == serial)
    }
    fn scene(&self, pane: Pane) -> Scene {
        let t = self.theme();
        match pane {
            Pane::Quota => self.panel.scene(
                t,
                &self.cfg,
                &self.snapshot,
                now(),
                windows::visible(self.mtm, self.bar.location()).size.height - 12.,
            ),
            Pane::History => {
                self.ledger
                    .scene(t, self.history_size.width, self.history_size.height)
            }
            Pane::Details => self.ledger.details(t),
            Pane::Settings => self.settings.scene(t, &self.cfg, &self.snapshot, now()),
            Pane::Accounts => {
                self.accounts
                    .as_ref()
                    .expect("open account")
                    .scene(t, &self.cfg, &self.snapshot)
            }
            Pane::About => self.settings.report(t),
        }
    }
    fn show(&mut self, pane: Pane) {
        if pane != Pane::Quota {
            self.close(Pane::Quota);
        }
        if pane == Pane::Accounts && self.accounts.is_none() {
            self.accounts = Some(Accounts::new("catalog"));
        }
        if let Some(shell) = self.windows.get(&pane) {
            shell.activate();
            return;
        }
        self.appearance = system_dark(self.mtm);
        if pane == Pane::History {
            self.ledger.distinguish = NSWorkspace::sharedWorkspace()
                .accessibilityDisplayShouldDifferentiateWithoutColor();
            self.ensure_history();
        }
        if pane == Pane::Quota {
            self.panel.page = 0;
            self.panel.expanded = None;
            self.show_time = Some(Instant::now());
        }
        self.serial = self.serial.wrapping_add(1);
        let scene = self.scene(pane);
        let shell = Shell::create(self.mtm, pane, self.serial, scene, self.bar.location());
        if pane == Pane::Details {
            if let Some(history) = self.windows.get(&Pane::History) {
                shell.center_over(&history.window);
            }
        }
        self.windows.insert(pane, shell);
        self.windows[&pane].activate();
        match pane {
            Pane::Quota => self.open_refresh(),
            Pane::Settings => self.settings_status(),
            Pane::History => self.history_opened(),
            _ => {}
        }
    }
    fn resize_history(&mut self) {
        let Some(s) = self.windows.get(&Pane::History) else {
            return;
        };
        let size = s.window.contentRectForFrameRect(s.window.frame()).size;
        if (self.history_size.width - size.width).abs() < 0.5
            && (self.history_size.height - size.height).abs() < 0.5
        {
            return;
        }
        self.history_size = size;
        self.redraw(Pane::History, Motion::None);
    }
    fn redraw(&mut self, pane: Pane, motion: Motion) {
        if !self.has(pane) {
            return;
        }
        if pane == Pane::Accounts && self.windows[&pane].canvas.theme() != self.theme() {
            if let Some(accounts) = self.accounts.as_mut() {
                accounts.preserve_draft(&self.windows[&pane].canvas.inputs());
            }
        }
        let scene = self.scene(pane);
        let anchor = self.bar.location();
        if let Some(shell) = self.windows.get_mut(&pane) {
            if let Some(ticket) = shell.replace(scene, anchor, motion) {
                let id = shell.serial;
                after(215, move |a| {
                    if let Some(s) = a.windows.get_mut(&pane).filter(|s| s.serial == id) {
                        s.finish_motion(ticket);
                    }
                });
            }
        }
    }
    fn visible_changed(&mut self, motion: Motion) {
        for p in [
            Pane::Quota,
            Pane::History,
            Pane::Settings,
            Pane::Details,
            Pane::About,
        ] {
            self.redraw(p, motion);
        }
    }
    fn close(&mut self, pane: Pane) {
        if let Some(s) = self.windows.get(&pane) {
            let id = s.serial;
            s.window.setDelegate(None);
            s.window.close();
            self.dismissed(pane, id)
        }
    }
    fn dismissed(&mut self, pane: Pane, serial: u64) {
        if !self.is_window(pane, serial) {
            return;
        }
        self.windows.remove(&pane);
        match pane {
            Pane::Accounts => self.accounts = None,
            Pane::Details => self.ledger.detail.clear(),
            Pane::Settings => {
                // Accounts is also a top-level window opened from the menu.
                // Closing preferences must not discard an independent draft.
                self.close(Pane::About);
                self.end_palette();
                self.settings.custom_proxy = false;
                self.settings.message.clear();
                self.settings.probes = Value::Null;
                self.settings.diagnostics = Value::Null;
            }
            Pane::History => {
                self.close(Pane::Details);
                self.history_closed();
            }
            Pane::Quota => {
                self.panel.expanded = None;
                self.panel.message = None;
                self.show_time = None;
                self.bar.anchor = None;
                self.reschedule();
            }
            _ => {}
        }
        if self.windows.is_empty() {
            self.release_unused();
        }
    }
    fn signal(&mut self, message: &str, error: bool) {
        self.settings.message = message.into();
        self.settings.error = error;
        self.last_notification = self.last_notification.wrapping_add(1);
        let serial = self.last_notification;
        if self.has(Pane::Quota) {
            self.panel.message = Some(message.to_string());
            self.redraw(Pane::Quota, Motion::Value);
        }
        self.redraw(Pane::Settings, Motion::Value);
        if !error {
            after(2900, move |a| {
                if a.last_notification == serial {
                    a.settings.message.clear();
                    a.panel.message = None;
                    a.redraw(Pane::Settings, Motion::None);
                    a.redraw(Pane::Quota, Motion::None);
                }
            });
        }
    }
    fn status(&mut self, menu: bool, pt: Option<NSPoint>) {
        self.bar.menu_request = self.bar.menu_request.wrapping_add(1);
        if menu {
            self.close(Pane::Quota);
            self.context_menu();
            return;
        }
        if self.has(Pane::Quota) {
            self.close(Pane::Quota);
            return;
        }
        self.bar.anchor = pt;
        self.show(Pane::Quota)
    }
}
fn system_dark(mtm: MainThreadMarker) -> bool {
    NSApplication::sharedApplication(mtm)
        .effectiveAppearance()
        .name()
        .to_string()
        .contains("Dark")
}
pub struct Starting {
    paths: Paths,
}
define_class!(
    #[unsafe(super=NSObject)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Starting]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate{}
    unsafe impl NSApplicationDelegate for Delegate{
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self,_:&NSNotification){
            let m=self.mtm();let paths=self.ivars().paths.clone();
            let Some(bar)=Bar::create(self)else{NSApplication::sharedApplication(m).terminate(None);return};
            let app=App::new(m,self,paths,bar);
            APP.with(|slot|*slot.borrow_mut()=Some(app));
            self.observe();
            io::edit_menu(m);
            post(App::launch);
        }
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self,_:&NSApplication,visible:bool)->bool{
            if !visible{post(|a|a.show(Pane::Quota))}true
        }
        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn screen_changed(&self,_:&NSNotification){post(|a|{a.close(Pane::Quota);a.appearance_changed()});}
        #[unsafe(method(applicationDidBecomeActive:))]
        fn active(&self,_:&NSNotification){post(|a|{a.appearance_changed();if a.has(Pane::Settings){a.settings_status();}});}
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_quit(&self,_:&NSApplication)->NSApplicationTerminateReply {
            APP.with(|slot|{
                let Ok(mut app)=slot.try_borrow_mut() else {
                    // A nested event cannot take the controller. Defer the request
                    // until this dispatch has returned to the run loop.
                    post(|a|a.request_quit());
                    return NSApplicationTerminateReply::TerminateCancel;
                };
                if let Some(a)=app.as_mut().filter(|a|a.writing()) {
                    // Returning TerminateLater from a main-queue action enters
                    // a modal loop that can starve our own completion callback.
                    // Cancel this attempt and retry once the last write finishes.
                    a.exiting=true;
                    return NSApplicationTerminateReply::TerminateCancel;
                }
                NSApplicationTerminateReply::TerminateNow
            })
        }
        #[unsafe(method(applicationWillTerminate:))]
        fn terminate(&self,_:&NSNotification){
            // SAFETY: remove only observations registered by this exact delegate.
            unsafe{
                NSWorkspace::sharedWorkspace().notificationCenter().removeObserver(self);
                NSNotificationCenter::defaultCenter().removeObserver(self);
            }
        }
    }
    impl Delegate{
        #[unsafe(method(status:))]
        fn clicked(&self,_:&NSStatusBarButton){
            let app=NSApplication::sharedApplication(self.mtm());let event=app.currentEvent();
            let menu=event.as_ref().is_some_and(|e|e.r#type()==NSEventType::RightMouseDown || e.modifierFlags().contains(NSEventModifierFlags::Control));
            let pt=event.and_then(|e|e.window(self.mtm()).map(|w|{let r=w.frame();NSPoint::new(r.origin.x+r.size.width*0.5,r.origin.y)}));
            post(move|a|a.status(menu,pt));
        }
        #[unsafe(method(command:))]
        fn command(&self,item:&NSMenuItem){
            if let Some(action)=bar::command(item){
                post(move|a|a.menu_action(action));
            }
        }
        #[unsafe(method(pickedColor:))]
        fn color(&self,p:&NSColorPanel){
            if let Some(c)=p.color().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()){
                let channel=|x:f64|(x.clamp(0.,1.)*255.).round()as u8;
                let val=format!("#{:02X}{:02X}{:02X}",channel(c.redComponent()),channel(c.greenComponent()),channel(c.blueComponent()));
                post(move|a|a.picked(val));
            }
        }
        #[unsafe(method(due:))]
        fn due(&self,_:&NSTimer){post(App::tick);}
        #[unsafe(method(sleeping:))]
        fn sleeping(&self,_:&NSNotification){post(App::sleeping);}
        #[unsafe(method(awake:))]
        fn awake(&self,_:&NSNotification){post(App::awake);}
        #[unsafe(method(frontChanged:))]
        fn front_changed(&self,_:&NSNotification){post(App::foreground_changed);}
        #[unsafe(method(calendarChanged:))]
        fn calendar_changed(&self,_:&NSNotification){post(App::calendar_changed);}
        #[unsafe(method(displayChanged:))]
        fn display(&self,_:&NSNotification){post(App::appearance_changed);}
    }
);
impl Delegate {
    fn observe(&self) {
        // SAFETY: all names and selectors below have NSNotification object signatures.
        unsafe {
            let nc = NSWorkspace::sharedWorkspace().notificationCenter();
            for (name, sel) in [
                (
                    NSWorkspaceDidActivateApplicationNotification,
                    sel!(frontChanged:),
                ),
                (NSWorkspaceDidWakeNotification, sel!(awake:)),
                (NSWorkspaceWillSleepNotification, sel!(sleeping:)),
                (
                    NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
                    sel!(displayChanged:),
                ),
            ] {
                nc.addObserver_selector_name_object(self, sel, Some(name), None);
            }
            for name in [
                objc2_foundation::NSCalendarDayChangedNotification,
                objc2_foundation::NSSystemTimeZoneDidChangeNotification,
                objc2_foundation::NSSystemClockDidChangeNotification,
            ] {
                NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                    self,
                    sel!(calendarChanged:),
                    Some(name),
                    None,
                );
            }
        }
    }
}
pub fn run(mtm: MainThreadMarker, paths: Paths) -> Result<i32, &'static str> {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let d = Delegate::alloc(mtm).set_ivars(Starting { paths });
    // SAFETY: NSObject init does not consume any arguments or require a custom initializer.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(d), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
    app.setDelegate(None);
    APP.with(|slot| {
        slot.borrow_mut().take();
    });
    Ok(0)
}
