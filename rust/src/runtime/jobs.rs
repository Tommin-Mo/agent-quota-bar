//! One scheduled wake-up, one collection at a time. Never wait for network,
//! account, Vision or usage-log I/O in a responder or drawing callback.
use super::*;
use aqb_runtime_core as core;

type Output = Result<Value, String>;
pub(super) fn work(
    paths: Paths,
    job: impl FnOnce(&Paths) -> Output + Send + 'static,
    done: impl FnOnce(&mut App, Output) + Send + 'static,
) {
    let callback = std::sync::Arc::new(std::sync::Mutex::new(Some(done)));
    let worker = callback.clone();
    let result = std::thread::Builder::new()
        .name("quota-worker".into())
        .spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                autoreleasepool(|_| job(&paths))
            }))
            .unwrap_or_else(|_| Err("任务中断，已保留原有数据".into()));
            if let Some(f) = worker.lock().ok().and_then(|mut cb| cb.take()) {
                post(move |a| f(a, r))
            }
        });
    if result.is_err() {
        if let Some(f) = callback.lock().ok().and_then(|mut cb| cb.take()) {
            post(move |a| f(a, Err("系统资源不足，暂时无法启动任务".into())));
        }
    }
}
#[derive(Default)]
pub(super) struct Supervisor {
    ready: bool,
    sleeping: bool,
    network: Option<aqb_local_mac::NetworkMonitor>,
    scheduled: Option<Retained<NSTimer>>,
    scheduler: services::RefreshScheduler,
    queue: services::RefreshQueue,
    check_at: i64,
    read_at: i64,
    minute: i64,
    calendar: Option<(chrono::NaiveDate, i32)>,
    last_scan: Option<i64>,
    history_dirty: bool,
    needs_live: bool,
    offline: bool,
    observer_busy: bool,
    reading_doubao: bool,
    last_open_attempt: Option<Instant>,
    local_cache: Value,
    registered: bool,
    release_ticket: u64,
}
impl Supervisor {
    // An up-to-date local scan also loads the quota ledger. When one is due,
    // avoid preparing a second copy that would be discarded on completion.
    fn open_history_read(
        &self,
        ledger: &history::Ledger,
        allow_live: bool,
        at: i64,
    ) -> Option<bool> {
        if !self.ready {
            return None;
        }
        let due = allow_live && !self.sleeping && scan_deadline(self.last_scan, at, true) <= at;
        if ledger.loading {
            // A concurrent invalidation already requests one follow-up. Upgrade
            // that read to a live scan only if the deadline has also arrived.
            return (due && self.history_dirty && !self.needs_live).then_some(true);
        }
        if ledger.days.is_null() {
            // Put the compact archive on screen before a potentially slow scan.
            return Some(false);
        }
        (due || self.history_dirty).then_some(due)
    }
}
impl Drop for Supervisor {
    fn drop(&mut self) {
        if let Some(t) = self.scheduled.take() {
            t.invalidate()
        }
    }
}
fn prepare_days(mut data: Value, cfg: &Value) -> Value {
    let history = data["history"].take();
    data["days"] = aqb_data::into_history_days(history, &data["local"], cfg);
    data
}
fn take_local(data: &mut Value) -> Value {
    Value::Object(serde_json::Map::from_iter([
        ("local".into(), data["local"].take()),
        ("localKey".into(), data["localKey"].take()),
    ]))
}

/// A partial refresh advances the envelope but only its own observation.
/// A missing, invalid or future provider timestamp requires a real refresh.
fn freshness(cfg: &Value, snapshot: &Value, at: i64) -> Option<(i64, Option<i64>)> {
    let rows = list(&snapshot["providers"]);
    if rows.is_empty() || snapshot["isOffline"] == true {
        return None;
    }
    let interval = cfg["refreshSeconds"]
        .as_i64()
        .unwrap_or(300)
        .clamp(30, 86400);
    let mut oldest = at;
    let mut balance = None;
    for id in services::PROVIDERS {
        if cfg["providers"][id]["enabled"] == false
            || (id == "doubao" && aqb_providers::hidden_doubao_without_web(cfg))
        {
            continue;
        }
        let row = rows.iter().find(|r| r["id"] == id)?;
        if row["status"] == "disabled"
            || (!settings::is_hidden(cfg, id)
                && (row["status"] == "error"
                    || row["status"] == "offline"
                    || services::cached_failure(row).is_some()))
        {
            return None;
        }
        let sampled = chrono::DateTime::parse_from_rfc3339(text(&row["sampledAt"]))
            .ok()?
            .timestamp();
        if !(0..interval).contains(&at.saturating_sub(sampled)) {
            return None;
        }
        oldest = oldest.min(sampled);
        if id == "deepseek" {
            balance = Some(sampled)
        }
    }
    Some((oldest, balance))
}
// Date clicks use only the prepared ledger. Background archive reads are
// deliberately independent of the much faster quota-refresh interval.
fn scan_deadline(previous: Option<i64>, now: i64, visible: bool) -> i64 {
    previous
        .filter(|&p| p <= now)
        .map_or(now, |p| p.saturating_add(if visible { 300 } else { 1800 }))
}
fn calendar_key() -> (chrono::NaiveDate, i32) {
    let t = Local::now();
    (t.date_naive(), t.offset().local_minus_utc())
}
fn follows_service(cfg: &Value, id: &str) -> bool {
    cfg["menuBarMode"] == "auto"
        && cfg["providers"][id]["enabled"] != false
        && !settings::is_hidden(cfg, id)
}
fn configured(cfg: &Value) -> bool {
    cfg["checkin"]["auto"] == true
}
fn due(cfg: &Value, time: i64) -> bool {
    services::checkin_status(cfg, time)["due"] == true
}
pub(super) fn warning(data: &Value) -> Option<String> {
    list(&data["warnings"]).first()?.as_str().map(String::from)
}
// Spending maps are keyed only by service. Move a value only with the row
// it describes, including on late callbacks and interrupted account switches.
fn matching_spending(
    snapshot: &Value,
    previous: &Value,
    old: &Value,
    incoming: &Value,
    spent: &Value,
) -> Value {
    let mut result = json!({});
    for row in list(&snapshot["providers"]) {
        let id = text(&row["id"]);
        if !matches!(id, "workbuddy" | "trae" | "deepseek") {
            continue;
        }
        let belongs = |source: &Value| {
            list(&source["providers"]).iter().any(|p| {
                ["id", "selectionRevision", "localAccountID", "account"]
                    .iter()
                    .all(|&k| p[k] == row[k])
                    && (p["sampledAt"] == row["sampledAt"]
                        || (p["sampledAt"].is_null()
                            && (source["updatedAt"] == row["sampledAt"]
                                || source["sampledAt"] == row["sampledAt"])))
            })
        };
        let source = if spent.is_object() && belongs(incoming) {
            spent
        } else if belongs(previous) {
            old
        } else {
            continue;
        };
        if source[id].is_number() {
            result[id] = source[id].clone();
            if source["overnight"][id].is_number() {
                result["overnight"][id] = source["overnight"][id].clone();
            }
        }
    }
    result
}
impl App {
    pub(super) fn accept_observations(&mut self, out: &mut Value) {
        if self.paths.preview {
            self.snapshot = out["snapshot"].take();
            if out["spending"].is_object() {
                self.panel.spent = out["spending"].take()
            }
            return;
        }
        let mut next = core::latest_snapshot(&self.raw, &self.snapshot, &out["snapshot"]);
        self.panel.spent = matching_spending(
            &next,
            &self.snapshot,
            &self.panel.spent,
            &out["snapshot"],
            &out["spending"],
        );
        if next.is_object() {
            next["isOffline"] = json!(self.supervisor.offline);
        }
        self.snapshot = next;
    }
    pub(super) fn supervisor_ready(&self) -> bool {
        self.supervisor.ready
    }
    pub(super) fn launch(&mut self) {
        self.publish();
        if !self.paths.preview {
            let _ = aqb_system::init_notifications();
            self.supervisor.network = Some(aqb_local_mac::monitor_network(|online| {
                post(move |a| a.connectivity(online));
            }));
        }
        let paths = self.paths.clone();
        work(
            paths,
            move |p| {
                if p.preview {
                    let mut v = p.read_preview()?;
                    let initial = json!({"config":v["config"],"snapshot":v["snapshot"]});
                    post(move |a| a.first_sample(initial));
                    v["history"] = aqb_data::load_history(p.dir()).map_err(|_| "预览历史不可读")?;
                    v["local"] = aqb_data::load_local(p.dir(), &v["config"])
                        .map_err(|_| "预览用量不可读")?;
                    v["spending"] =
                        aqb_data::spending(p.dir(), &v["snapshot"]).unwrap_or(json!({}));
                    let cfg = services::effective_config(&v["config"]);
                    return Ok(prepare_days(v, &cfg));
                }
                if let Ok(v) = core::fast_startup(&p.home, &p.config) {
                    post(move |a| a.first_sample(v));
                }
                let mut out = core::startup(&p.home, &p.config)?;
                let cfg = services::effective_config(&out["config"]);
                let opencode = follows_service(&cfg, "opencode")
                    .then(|| aqb_local_mac::latest_opencode_ms(&p.home))
                    .flatten();
                out["activity"] = services::prepare_activity(&out["history"], opencode, now());
                if follows_service(&cfg, "codex") {
                    out["activity"]["codex"] =
                        json!(aqb_local_mac::latest_codex_ms(&p.home).map(|ms| ms / 1000));
                }
                out["registered"] = json!(p.installed());
                if p.installed() && aqb_system::install_agents(&p.home, &p.config).is_err() {
                    out["agentError"] = json!(true);
                    out["registered"] = json!(false);
                }
                Ok(prepare_days(out, &cfg))
            },
            |a, r| a.ready(r),
        );
    }
    fn first_sample(&mut self, mut out: Value) {
        if self.revision == 0 {
            self.adopt(out["config"].take());
        }
        self.accept_observations(&mut out);
        self.publish();
        self.redraw(Pane::Quota, Motion::None);
    }
    fn ready(&mut self, result: Output) {
        let Ok(mut v) = result else {
            self.panel.message = Some("无法读取配置，已停止自动任务".into());
            self.settings.message = "无法读取配置，未启动采集或签到".into();
            self.settings.error = true;
            self.redraw(Pane::Quota, Motion::None);
            if self.paths.preview {
                self.show(Pane::Quota);
            }
            return;
        };
        if self.revision == 0 {
            self.adopt(v["config"].take());
        }
        self.accept_observations(&mut v);
        if self.revision == 0 || self.paths.preview {
            self.ledger.days = v["days"].take();
        } else {
            self.supervisor.history_dirty = true;
        }
        self.supervisor.local_cache = take_local(&mut v);
        if self.supervisor.offline {
            self.snapshot["isOffline"] = json!(true);
        }
        self.ledger.loading = false;
        self.supervisor.registered = v["registered"] == true;
        self.supervisor.ready = true;
        if self.supervisor.history_dirty && self.has(Pane::History) {
            self.history(false)
        }
        let now = now();
        self.supervisor.read_at = if self.has(Pane::History) {
            now + 1
        } else {
            now + 12
        };
        self.supervisor.check_at = if due(&self.cfg, now) {
            now + 1
        } else {
            services::next_check(&self.cfg, now)
        };
        self.supervisor.minute = now / 60;
        self.supervisor.calendar = Some(calendar_key());
        if self.paths.preview {
            self.publish();
        } else {
            self.selector.set_frontmost(self.frontmost_service());
            let menu = self
                .selector
                .select_startup(&self.cfg, &self.snapshot, &v["activity"], now);
            self.apply_menu(menu);
        }
        self.visible_changed(Motion::None);
        if v["agentError"] == true {
            self.signal("后台任务未正确注册，请检查安装", true)
        } else if let Some(s) = warning(&v) {
            self.signal(&s, true);
        }
        if self.paths.preview {
            self.show(Pane::Quota);
            return;
        }
        if self.supervisor.offline {
            self.reschedule();
            return;
        }
        if let Some((t, balance)) = freshness(&self.cfg, &self.snapshot, now) {
            self.supervisor.scheduler.record(&self.cfg, t, true);
            if let Some(time) = balance {
                self.supervisor.scheduler.record(&self.cfg, time, false);
            }
            self.reschedule()
        } else {
            self.refresh(Vec::new())
        }
    }
    pub(super) fn adopt(&mut self, raw: Value) {
        if !raw.is_object() {
            return;
        }
        self.cfg = services::effective_config(&raw);
        self.raw = raw;
    }
    fn frontmost_service(&self) -> Option<String> {
        if self.paths.preview || self.cfg["menuBarMode"] != "auto" {
            return None;
        }
        aqb_local_mac::frontmost_provider().filter(|id| follows_service(&self.cfg, id))
    }
    pub(super) fn foreground_changed(&mut self) {
        if self.exiting || self.supervisor.sleeping || !self.supervisor.ready {
            return;
        }
        // Ignore unrelated apps, including our own panels. Recheck the
        // frontmost bundle on the main queue in case notifications raced.
        if let Some(id) = self.frontmost_service() {
            self.publish_for(Some(id));
        }
    }
    pub(super) fn publish(&mut self) {
        self.publish_for(self.frontmost_service());
    }
    fn publish_for(&mut self, frontmost: Option<String>) {
        self.selector.set_frontmost(frontmost);
        let p = self.selector.select(&self.cfg, &self.snapshot, now());
        self.apply_menu(p)
    }
    fn apply_menu(&mut self, p: Value) {
        self.bar
            .apply(&p, self.theme(), &self.cfg, self.paths.preview);
        if self.supervisor.ready
            && !self.paths.preview
            && p["changes"].as_object().is_some_and(|m| !m.is_empty())
        {
            self.save(p["changes"].clone());
        }
    }
    pub(super) fn appearance_changed(&mut self) {
        let dark = system_dark(self.mtm);
        let distinguish =
            NSWorkspace::sharedWorkspace().accessibilityDisplayShouldDifferentiateWithoutColor();
        if dark != self.appearance || self.ledger.distinguish != distinguish {
            self.appearance = dark;
            self.ledger.distinguish = distinguish;
            self.publish();
            self.visible_changed(Motion::None);
            self.redraw(Pane::Accounts, Motion::None);
        }
    }
    fn has_error(&self) -> bool {
        self.snapshot["isOffline"] == true
            || list(&self.snapshot["providers"]).iter().any(|r| {
                (r["status"] == "error" || services::cached_failure(r).is_some())
                    && !settings::is_hidden(&self.cfg, text(&r["id"]))
            })
    }
    fn connectivity(&mut self, online: bool) {
        if self.supervisor.offline != online {
            return;
        }
        self.supervisor.offline = !online;
        self.panel.offline = !online;
        self.supervisor.scheduler.set_offline(!online, now());
        if !online {
            self.snapshot["isOffline"] = json!(true);
            self.publish();
            self.redraw(Pane::Quota, Motion::Value);
            self.reschedule()
        } else if self.supervisor.ready {
            self.refresh(Vec::new());
        }
    }
    pub(super) fn sleeping(&mut self) {
        self.supervisor.sleeping = true;
        self.close(Pane::Quota);
        self.reschedule()
    }
    pub(super) fn calendar_changed(&mut self) {
        if self.supervisor.sleeping || self.paths.preview || !self.supervisor.ready {
            return;
        }
        let n = now();
        self.supervisor.check_at = if due(&self.cfg, n) {
            n
        } else {
            services::next_check(&self.cfg, n)
        };
        self.tick();
    }
    fn sync_day(&mut self, n: i64) {
        let key = calendar_key();
        if self.supervisor.calendar.replace(key) == Some(key) {
            return;
        }
        self.panel.spent = json!({});
        self.supervisor.history_dirty = true;
        // Invalidate the *local* rollup on a zone change or date boundary.
        // The normal scanner owns the single follow-up; never start a poll loop.
        self.supervisor.last_scan = None;
        self.supervisor.read_at = n;
        self.ledger.page = 0;
        self.redraw(Pane::History, Motion::None);
        self.redraw(Pane::Details, Motion::None);
        if self.settings.tab == 3 {
            self.redraw(Pane::Settings, Motion::None);
        }
        self.supervisor.minute = -1;
    }
    pub(super) fn awake(&mut self) {
        self.supervisor.sleeping = false;
        if !self.paths.preview && self.supervisor.ready {
            self.foreground_changed();
            let n = now();
            self.supervisor.check_at = if due(&self.cfg, n) {
                n
            } else {
                services::next_check(&self.cfg, n)
            };
            // Waking the display alone never merits a second scan of a large
            // active session. Catch up only once a scheduled read has fallen due.
            if self.supervisor.read_at <= n {
                self.supervisor.read_at = n + 4;
            }
            self.tick();
        }
    }
    pub(super) fn reschedule(&mut self) {
        let popup = self.has(Pane::Quota);
        let s = &mut self.supervisor;
        if let Some(t) = s.scheduled.take() {
            t.invalidate();
        }
        if !s.ready || s.sleeping || self.paths.preview {
            return;
        }
        let n = now();
        let mut next = n.saturating_add(300);
        if !s.offline && !self.panel.refreshing && !self.panel.checking {
            next = next.min(s.scheduler.next());
            if s.registered && configured(&self.cfg) {
                next = next.min(s.check_at);
            }
        }
        if !self.ledger.loading {
            next = next.min(s.read_at);
        }
        if popup {
            next = next.min((n.div_euclid(60) + 1) * 60);
        }
        let seconds = (next - n).clamp(1, 300) as f64;
        // SAFETY: Delegate implements -due:. Invalidate the old one before arming.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                seconds,
                &self.delegate,
                sel!(due:),
                None,
                false,
            )
        };
        timer.setTolerance((seconds * 0.05).min(2.));
        s.scheduled = Some(timer);
    }
    pub(super) fn tick(&mut self) {
        let n = now();
        if !self.supervisor.ready || self.supervisor.sleeping || self.paths.preview {
            return;
        }
        self.sync_day(n);
        if self.supervisor.minute != n / 60 {
            self.supervisor.minute = n / 60;
            self.redraw(Pane::Quota, Motion::None);
        }
        let network = !self.supervisor.offline && !self.panel.refreshing && !self.panel.checking;
        if self.supervisor.registered
            && network
            && configured(&self.cfg)
            && n >= self.supervisor.check_at
        {
            self.supervisor.check_at = services::next_check(&self.cfg, n);
            if due(&self.cfg, n) {
                self.checkin(false);
            }
        }
        if network && !self.panel.checking && n >= self.supervisor.scheduler.next() {
            self.refresh(if self.supervisor.scheduler.full_due(n) {
                Vec::new()
            } else {
                vec!["deepseek".into()]
            });
        }
        if !self.ledger.loading && n >= self.supervisor.read_at {
            if self.panel.refreshing || self.panel.checking {
                self.supervisor.read_at = n + 5
            } else {
                self.history(true);
            }
        }
        self.reschedule();
    }
    pub(super) fn open_refresh(&mut self) {
        if self.paths.preview || !self.supervisor.ready {
            return;
        }
        let n = now();
        if self
            .supervisor
            .last_open_attempt
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(30))
            && self.supervisor.scheduler.on_open(
                n,
                !list(&self.snapshot["providers"]).is_empty(),
                self.has_error(),
                self.panel.refreshing || self.panel.checking,
            )
        {
            self.refresh(vec![]);
        }
        self.reschedule();
    }
    pub(super) fn refresh(&mut self, only: Vec<String>) {
        if self.exiting || !self.supervisor.ready {
            return;
        }
        if self.supervisor.sleeping || self.supervisor.offline {
            self.signal("网络不可用，保留上次读数", true);
            return;
        }
        if self.panel.refreshing || self.panel.checking {
            self.supervisor.queue.enqueue(&only);
            return;
        }
        if only.is_empty() {
            self.supervisor.last_open_attempt = Some(Instant::now());
        }
        self.panel.refreshing = true;
        self.panel.message = None;
        self.supervisor
            .scheduler
            .record_request(&self.cfg, now(), &only);
        self.redraw(Pane::Quota, Motion::None);
        let previous = self.snapshot.clone();
        let revision = self.revision;
        work(
            self.paths.clone(),
            move |p| {
                if p.preview {
                    let v = p.read_preview()?;
                    return Ok(json!({"snapshot":v["snapshot"]}));
                }
                core::refresh_fast(&p.home, &p.config, &previous, &only)
            },
            move |a, r| a.collected(revision, false, r),
        );
        self.reschedule();
    }
    fn collected(&mut self, version: u64, reader: bool, r: Output) {
        if reader {
            self.supervisor.reading_doubao = false;
        } else {
            self.panel.refreshing = false;
        }
        match r {
            Ok(mut v) => {
                if !self.paths.preview
                    && version == self.revision
                    && !self.save_busy
                    && !self.account_writing
                {
                    self.adopt(v["config"].take());
                }
                self.accept_observations(&mut v);
                self.publish();
                if let Some(s) = warning(&v) {
                    self.signal(&s, true)
                }
                if v["pendingDoubao"] == true
                    && !self.supervisor.reading_doubao
                    && !self.supervisor.offline
                    && !self.paths.preview
                {
                    self.supervisor.reading_doubao = true;
                    let snapshot = self.snapshot.clone();
                    let version = self.revision;
                    work(
                        self.paths.clone(),
                        move |p| core::refresh_doubao(&p.home, &p.config, &snapshot),
                        move |a, r| a.collected(version, true, r),
                    );
                }
                if !self.paths.preview {
                    self.supervisor.history_dirty = true;
                    if self.has(Pane::History) {
                        self.history(false);
                    }
                }
            }
            Err(_) => {
                self.panel.message = Some("刷新失败，保留上次读数".into());
                self.signal("刷新失败，保留上次读数", true);
            }
        }
        self.redraw(Pane::Quota, Motion::None);
        if self.settings.tab == 2 || self.settings.tab == 3 {
            self.redraw(Pane::Settings, Motion::None);
        }
        if self.accounts.as_ref().is_some_and(|a| a.is_listing()) {
            self.redraw(Pane::Accounts, Motion::None);
        }
        if !reader && !self.panel.refreshing && !self.panel.checking {
            self.next_batch();
        }
        self.reschedule();
    }
    fn next_batch(&mut self) {
        if let Some(ids) = self.supervisor.queue.take() {
            self.refresh(ids)
        }
    }
    pub(super) fn checkin(&mut self, manual: bool) {
        if self.paths.preview {
            self.signal("预览模式不会提交签到", false);
            return;
        }
        if self.exiting
            || !self.supervisor.ready
            || self.panel.checking
            || (!manual && !self.supervisor.registered)
        {
            return;
        }
        if self.supervisor.offline {
            self.signal("网络不可用，未提交签到", true);
            return;
        }
        if self.panel.refreshing {
            if manual {
                self.signal("刷新完成后再签到", false);
            }
            return;
        }
        if manual && services::checkin_status(&self.cfg, now())["canClaim"] != true {
            self.signal("暂无可签到的服务", false);
            return;
        }
        self.settings.checking = true;
        self.panel.checking = true;
        let version = self.revision;
        self.redraw(Pane::Quota, Motion::Value);
        self.redraw(Pane::Settings, Motion::Value);
        work(
            self.paths.clone(),
            move |p| core::checkin(&p.home, &p.config, if manual { "manual" } else { "auto" }),
            move |a, out| {
                a.panel.checking = false;
                a.settings.checking = false;
                // The worker has finished persisting the receipt, or recorded
                // an uncertain result. Do not start a new refresh during quit.
                if a.exiting {
                    a.finish_writes(true);
                    return;
                }
                match out {
                    Ok(mut v) => {
                        if version == a.revision && !a.save_busy && !a.account_writing {
                            a.adopt(v["config"].take());
                        }
                        if v["refresh"] == true {
                            a.supervisor
                                .queue
                                .enqueue(&["workbuddy".into(), "trae".into()]);
                        }
                        if manual {
                            let state = services::checkin_status(&a.cfg, now());
                            a.signal(text(&state["statusText"]), false);
                        }
                    }
                    Err(_) => a.signal("签到结果未确认，请检查账户状态", true),
                }
                a.supervisor.check_at = services::next_check(&a.cfg, now());
                a.redraw(Pane::Quota, Motion::Value);
                a.redraw(Pane::Settings, Motion::Value);
                a.next_batch();
                a.reschedule();
            },
        );
        self.reschedule()
    }

    pub(super) fn imported_history(&mut self) {
        self.supervisor.history_dirty = true;
        if self.has(Pane::History) {
            self.history(false);
        }
    }
    pub(super) fn ensure_history(&mut self) {
        let allow_live = !self.paths.preview && !self.panel.refreshing && !self.panel.checking;
        if let Some(live) = self
            .supervisor
            .open_history_read(&self.ledger, allow_live, now())
        {
            self.history(live);
        }
    }
    pub(super) fn history_opened(&mut self) {
        if self.paths.preview || !self.supervisor.ready {
            return;
        }
        let n = now();
        self.supervisor.read_at = scan_deadline(self.supervisor.last_scan, n, true);
        self.reschedule();
    }
    pub(super) fn history_closed(&mut self) {
        self.ledger.page = 0;
        self.ledger.choose(&Action::Today);
        if !self.paths.preview && self.supervisor.ready {
            if self.supervisor.last_scan.is_some() {
                self.supervisor.read_at = scan_deadline(self.supervisor.last_scan, now(), false);
            }
            self.reschedule();
        }
    }
    pub(super) fn history(&mut self, live: bool) {
        if !self.supervisor.ready {
            return;
        }
        let live = live && !self.paths.preview;
        if self.ledger.loading {
            self.supervisor.history_dirty = true;
            self.supervisor.needs_live |= live;
            return;
        }
        if live {
            let n = now();
            self.supervisor.last_scan = Some(n);
            self.supervisor.read_at = scan_deadline(Some(n), n, self.has(Pane::History));
        }
        let cfg = self.cfg.clone();
        self.ledger.loading = true;
        let cache = std::mem::take(&mut self.supervisor.local_cache);
        self.supervisor.history_dirty = false;
        work(
            self.paths.clone(),
            move |p| {
                let v = if live {
                    core::history(&p.home, &p.config, true)
                } else {
                    core::history_with_local(&p.home, &p.config, &cache)
                };
                let v = match v {
                    Ok(value) => value,
                    Err(_) => return Ok(json!({"failed":true,"cache":cache})),
                };
                Ok(prepare_days(v, &cfg))
            },
            move |a, result| {
                a.ledger.loading = false;
                if let Ok(mut out) = result {
                    if out["failed"] == true {
                        a.supervisor.local_cache = out["cache"].take();
                        a.ledger.error = Some("读取失败，保留上次结果".into());
                    } else {
                        a.supervisor.local_cache = take_local(&mut out);
                        a.ledger.error = None;
                        if !a.supervisor.history_dirty || a.ledger.days.is_null() {
                            a.ledger.days = out["days"].take()
                        }
                    }
                } else {
                    a.ledger.error = Some("读取失败，保留上次结果".into());
                }
                let again = std::mem::take(&mut a.supervisor.needs_live);
                if again || a.supervisor.history_dirty && a.has(Pane::History) {
                    a.history(again)
                }
                a.redraw(Pane::History, Motion::None);
                a.redraw(Pane::Details, Motion::None);
                a.reschedule();
            },
        );
    }
    pub(super) fn release_unused(&mut self) {
        self.supervisor.release_ticket = self.supervisor.release_ticket.wrapping_add(1);
        let v = self.supervisor.release_ticket;
        after(4500, move |a| {
            if v == a.supervisor.release_ticket && a.windows.is_empty() {
                // Derived presentation is recreatable from compact on-disk aggregates.
                // A date click never passes through this branch.
                a.ledger.history = Value::Null;
                a.ledger.local = Value::Null;
                // Keep the last complete ledger visible during the next background
                // reload. Large local values are restored from the aggregate archive.
                if a.supervisor.local_cache["local"]
                    .as_object()
                    .is_some_and(|m| m.len() > 400)
                {
                    a.supervisor.local_cache = Value::Null;
                }
            }
        });
    }
    pub(super) fn accept_receipts(&mut self, base: &Value, disk: &Value) {
        if self.writing()
            || !disk["checkin"].is_object()
            || &self.raw["checkin"] != base
            || &disk["checkin"] == base
            || ["workbuddy", "trae", "doubao"]
                .iter()
                .any(|id| self.raw["providers"][*id] != disk["providers"][*id])
        {
            return;
        }
        self.raw["checkin"] = disk["checkin"].clone();
        self.cfg["checkin"] = services::effective_config(&self.raw)["checkin"].take();
        self.supervisor.check_at = services::next_check(&self.cfg, now());
        self.redraw(Pane::Quota, Motion::None);
        self.reschedule();
    }
    pub(super) fn settings_status(&mut self) {
        if self.paths.preview
            || self.supervisor.observer_busy
            || self.system_changes.pending()
            || !self.has(Pane::Settings)
        {
            return;
        }
        if !matches!(self.settings.tab, 1 | 2 | settings::AUTOMATION_TAB) {
            return;
        }
        let generation = self.system_changes.revision;
        let tab = self.settings.tab;
        let base = self.raw["checkin"].clone();
        self.supervisor.observer_busy = true;
        work(
            self.paths.clone(),
            move |p| {
                Ok(match tab {
                    1 => aqb_system::notification_status()
                        .unwrap_or_else(|_| json!({"statusText":"权限状态不可用"})),
                    2 => json!(aqb_local_mac::screen_access()),
                    settings::AUTOMATION_TAB => json!({
                        "login": aqb_system::login_status(),
                        "reminder": aqb_system::doubao_reminder().ok().flatten(),
                        "disk": services::read_config(&p.config).ok(),
                    }),
                    _ => Value::Null,
                })
            },
            move |a, result| {
                a.supervisor.observer_busy = false;
                if generation != a.system_changes.revision || a.settings.tab != tab {
                    a.settings_status();
                    return;
                }
                if let Ok(v) = result {
                    match tab {
                        1 => a.settings.notification = v,
                        2 => a.settings.screen = v.as_bool(),
                        settings::AUTOMATION_TAB => {
                            a.settings.login = v["login"].clone();
                            a.settings.reminder = v["reminder"].as_u64().map(|x| x as u8);
                            a.accept_receipts(&base, &v["disk"]);
                        }
                        _ => return,
                    }
                    a.redraw(Pane::Settings, Motion::None);
                }
            },
        );
    }
    pub(super) fn account_changed(&mut self) {
        self.supervisor.check_at = if due(&self.cfg, now()) {
            now() + 1
        } else {
            services::next_check(&self.cfg, now())
        };
        self.supervisor.history_dirty = true;
        if self.has(Pane::History) {
            self.history(false);
        }
        self.reschedule()
    }
    pub(super) fn changed(&mut self, patch: &Value) {
        self.publish();
        let changed = |key: &str| patch.get(key).is_some();
        let theme = changed("designTheme")
            || changed("appearance")
            || patch
                .as_object()
                .is_some_and(|m| m.keys().any(|k| k.starts_with("style.")));
        let layout = changed("hiddenProviders")
            || changed("providerOrder")
            || changed("providers.opencode.costEnabled");
        if layout {
            self.panel.page = 0;
            self.supervisor.history_dirty = true;
            if self.has(Pane::History) {
                self.history(false)
            }
        }
        if changed("refreshSeconds") {
            self.supervisor.scheduler.record(&self.cfg, now(), true);
        }
        if changed("checkin.hour") || changed("checkin.auto") {
            self.supervisor.check_at = services::next_check(&self.cfg, now());
        }
        if theme {
            self.visible_changed(Motion::Value);
            self.redraw(Pane::Accounts, Motion::None)
        } else {
            self.redraw(Pane::Quota, Motion::None);
            self.redraw(Pane::Settings, Motion::Value);
        }
        self.reschedule()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overnight_amount_matches_account_and_sample() {
        let a = json!({"providers":[{"id":"trae","localAccountID":"A","sampledAt":10}]});
        let b = json!({"providers":[{"id":"trae","localAccountID":"B","sampledAt":12}]});
        let estimate = json!({"trae":25,"overnight":{"trae":20}});
        let observed = json!({"trae":8});
        assert_eq!(
            matching_spending(&b, &a, &observed, &b, &estimate),
            estimate
        );
        assert_eq!(
            matching_spending(&b, &b, &estimate, &a, &observed),
            estimate
        );
        assert_eq!(
            matching_spending(&b, &a, &estimate, &b, &observed),
            observed
        );
        assert_eq!(
            matching_spending(&b, &a, &estimate, &a, &estimate),
            json!({})
        );
    }
    #[test]
    fn spending_only_moves_with_its_own_observation() {
        let s = |id: &str, n: i64| json!({"providers":[{"id":"trae","localAccountID":id,"sampledAt":n}]});
        let a = s("A", 10);
        let b = s("B", 12);
        let old = json!({"trae":1});
        let spent = json!({"trae":25});
        assert_eq!(matching_spending(&b, &a, &old, &b, &spent), spent);
        assert_eq!(matching_spending(&b, &b, &spent, &a, &old), spent);
        assert_eq!(matching_spending(&b, &a, &old, &a, &old), json!({}));
        assert_eq!(matching_spending(&b, &b, &spent, &s("B", 11), &old), spent);
        assert_eq!(matching_spending(&b, &b, &spent, &b, &json!({})), json!({}));
    }
    #[test]
    fn opening_history_selects_one_read_and_keeps_a_visible_ledger() {
        let mut s = Supervisor::default();
        let mut ledger = history::Ledger::default();
        assert_eq!(s.open_history_read(&ledger, true, 1300), None);
        s.ready = true;
        s.history_dirty = true;
        s.last_scan = Some(1000);
        assert_eq!(s.open_history_read(&ledger, true, 1300), Some(false));
        ledger.days = json!({"today": {}});
        assert_eq!(s.open_history_read(&ledger, true, 1299), Some(false));
        assert_eq!(s.open_history_read(&ledger, true, 1300), Some(true));
        // Previews and ongoing network requests use only cached aggregates.
        assert_eq!(s.open_history_read(&ledger, false, 1300), Some(false));
        s.history_dirty = false;
        assert_eq!(s.open_history_read(&ledger, true, 1299), None);
        assert_eq!(s.open_history_read(&ledger, false, 1300), None);
        s.offline = true;
        assert_eq!(s.open_history_read(&ledger, true, 1300), Some(true));
        ledger.loading = true;
        assert_eq!(s.open_history_read(&ledger, true, 1300), None);
        s.history_dirty = true;
        assert_eq!(s.open_history_read(&ledger, true, 1299), None);
        assert_eq!(s.open_history_read(&ledger, true, 1300), Some(true));
        s.needs_live = true;
        assert_eq!(s.open_history_read(&ledger, true, 1300), None);
    }

    #[test]
    fn closed_windows_do_not_repeatedly_read_large_sessions() {
        assert_eq!(scan_deadline(None, 128, true), 128);
        assert_eq!(scan_deadline(Some(120), 200, true), 420);
        assert_eq!(scan_deadline(Some(120), 201, false), 1920);
        assert!(scan_deadline(Some(120), 501, true) <= 501);
        assert_eq!(scan_deadline(Some(550), 501, false), 501);
    }
    #[test]
    fn hidden_doubao_only_needs_a_fresh_web_sample() {
        let mut cfg = services::default_config();
        for id in services::PROVIDERS {
            cfg["providers"][id]["enabled"] = json!(id == "doubao");
        }
        cfg["hiddenProviders"] = json!(["doubao"]);
        let mut snap = json!({"providers":[{"id":"doubao","status":"disabled"}]});
        let at = 1_700_000_000;
        assert_eq!(freshness(&cfg, &snap, at), Some((at, None)));
        cfg["providers"]["doubao"]["cookie"] = json!("fixture");
        assert_eq!(freshness(&cfg, &snap, at), None);
        snap["providers"][0] = json!({"id":"doubao","status":"ok",
            "sampledAt":"2023-11-14T22:13:10Z"});
        assert_eq!(freshness(&cfg, &snap, at), Some((at - 10, None)));
    }
    #[test]
    fn balance_refresh_cannot_mask_stale_or_missing_subscriptions() {
        let mut cfg = services::default_config();
        for id in services::PROVIDERS {
            cfg["providers"][id]["enabled"] = json!(matches!(id, "codex" | "deepseek"));
        }
        let at = chrono::DateTime::parse_from_rfc3339("2026-12-29T11:00:00Z")
            .unwrap()
            .timestamp();
        let mut snap = json!({"updatedAt":"2026-12-29T10:59:55Z","providers":[{"id":"deepseek","sampledAt":"2026-12-29T10:59:55Z","status":"ok"}]});
        assert_eq!(freshness(&cfg, &snap, at), None);
        snap["providers"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"codex","status":"ok"}));
        for stamp in [
            Value::Null,
            json!("bad"),
            json!("2026-12-29T11:01:00Z"),
            json!("2026-12-29T10:50:00Z"),
        ] {
            snap["providers"][1]["sampledAt"] = stamp;
            assert_eq!(freshness(&cfg, &snap, at), None);
        }
        snap["providers"][1]["sampledAt"] = json!("2026-12-29T10:56:00Z");
        assert_eq!(freshness(&cfg, &snap, at), Some((at - 240, Some(at - 5))));
        // load_cache marks even a recent, complete observation as cached.
        snap["providers"][1]["cached"] = json!(true);
        assert_eq!(freshness(&cfg, &snap, at), Some((at - 240, Some(at - 5))));
        snap["providers"][1]["status"] = json!("error");
        assert_eq!(freshness(&cfg, &snap, at), None);
    }
}
