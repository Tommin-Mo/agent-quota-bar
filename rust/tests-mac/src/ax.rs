//! The AX graph starts at one verified PID. Never create a system-wide element,
//! post HID events, activate a process, or request accessibility authorization.
use crate::{memory::Target, policy, Result};
use std::{
    ffi::{c_char, c_void},
    ptr, thread,
    time::{Duration, Instant},
};

type Raw = *const c_void;
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> Raw;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementGetPid(element: Raw, pid: *mut i32) -> i32;
    fn AXUIElementSetMessagingTimeout(element: Raw, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: Raw, key: Raw, result: *mut Raw) -> i32;
    fn AXUIElementPerformAction(element: Raw, action: Raw) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(item: Raw);
    fn CFRetain(item: Raw) -> Raw;
    fn CFGetTypeID(item: Raw) -> usize;
    fn CFArrayGetTypeID() -> usize;
    fn CFArrayGetCount(array: Raw) -> isize;
    fn CFArrayGetValueAtIndex(array: Raw, i: isize) -> Raw;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithBytes(
        allocator: Raw,
        bytes: *const u8,
        count: isize,
        encoding: u32,
        external: u8,
    ) -> Raw;
    fn CFStringGetLength(s: Raw) -> isize;
    fn CFStringGetCString(s: Raw, buf: *mut c_char, len: isize, encoding: u32) -> u8;
}
const UTF8: u32 = 0x0800_0100;
const ERR_OWNER: &str = "refused: AX owner does not match the selected PID";
const ERR_AX: &str = "AX query failed or timed out";
/// Non-null owning ref from a Create, Copy or Retain call.
struct Object(Raw);
impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: this instance represents exactly one retain.
        unsafe { CFRelease(self.0) }
    }
}
impl Object {
    fn take(raw: Raw) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            Some(Self(raw))
        }
    }
    fn word(s: &'static str) -> Result<Self> {
        // SAFETY: Core Foundation copies the passed UTF-8 slice.
        Self::take(unsafe {
            CFStringCreateWithBytes(ptr::null(), s.as_ptr(), s.len() as isize, UTF8, 0)
        })
        .ok_or(ERR_AX)
    }
    fn element(&self, pid: i32) -> Result<()> {
        let mut owner = 0;
        // SAFETY: check the type before using an AX-specific API.
        unsafe {
            if CFGetTypeID(self.0) != AXUIElementGetTypeID()
                || AXUIElementGetPid(self.0, &mut owner) != 0
                || owner != pid
            {
                return Err(ERR_OWNER);
            }
        }
        Ok(())
    }
    fn string(&self) -> Option<String> {
        // SAFETY: enforce CF type and bounded conversion including null terminator.
        unsafe {
            if CFGetTypeID(self.0) != CFStringGetTypeID() || CFStringGetLength(self.0) > 1024 {
                return None;
            }
            let mut bytes = [0u8; 4097];
            if CFStringGetCString(
                self.0,
                bytes.as_mut_ptr().cast(),
                bytes.len() as isize,
                UTF8,
            ) == 0
            {
                return None;
            }
            let n = bytes.iter().position(|b| *b == 0)?;
            let s = std::str::from_utf8(&bytes[..n]).ok()?;
            (s.encode_utf16().count() == CFStringGetLength(self.0) as usize).then(|| s.to_owned())
        }
    }
    fn get(&self, pid: i32, key: &'static str) -> Result<Option<Self>> {
        self.element(pid)?;
        let k = Self::word(key)?;
        let mut result = ptr::null();
        // SAFETY: self is a live AX object whose PID was checked above.
        match unsafe { AXUIElementCopyAttributeValue(self.0, k.0, &mut result) } {
            0 => Ok(Self::take(result)),
            -25202 | -25204 => Err(STALE_READ), // invalid element or transient IPC error
            -25205 | -25212 => Ok(None),        // attribute unsupported or missing
            _ => Err(ERR_AX),
        }
    }
    fn attr(&self, pid: i32, key: &'static str) -> Result<String> {
        Ok(self
            .get(pid, key)?
            .and_then(|v| v.string())
            .unwrap_or_default())
    }
    fn children(&self, pid: i32, key: &'static str) -> Result<Vec<Self>> {
        let Some(children) = self.get(pid, key)? else {
            return Ok(vec![]);
        };
        // SAFETY: array retains every referenced element until our own retain.
        unsafe {
            if CFGetTypeID(children.0) != CFArrayGetTypeID() {
                return Err(ERR_AX);
            }
            let n = CFArrayGetCount(children.0);
            if !(0..=512).contains(&n) {
                return Err("unexpected AX tree size");
            }
            let mut ret = Vec::with_capacity(n as usize);
            for i in 0..n {
                let raw = CFArrayGetValueAtIndex(children.0, i);
                if raw.is_null() {
                    return Err(ERR_AX);
                }
                let elem = Self(CFRetain(raw));
                elem.element(pid)?;
                ret.push(elem)
            }
            Ok(ret)
        }
    }
    fn press(&self, target: Target) -> Result<Instant> {
        let key = Self::word("AXPress")?;
        target.verify()?;
        self.element(target.pid)?;
        // Exclude the graph lookup and ownership checks from action timing.
        let start = Instant::now();
        // SAFETY: the action is constant and only sent to the re-validated AX object.
        let code = unsafe { AXUIElementPerformAction(self.0, key.0) };
        if code == 0 {
            Ok(start)
        } else {
            Err("AXPress failed; action not repeated")
        }
    }
}

const STATUS_ABSENT: &str = "AXExtrasMenuBar unavailable";
const STALE_READ: &str = "AX reference expired during a read";
const STATUS_EMPTY: &str = "AXExtrasMenuBar has no children";
const LOOKUP_LIMIT: usize = 11;

// Re-query a missing or stale status item only before any action. No retry on wrong PID,
// ambiguous target, missing authorization, or a failed action.
fn find_status<T>(mut read: impl FnMut(usize) -> Result<T>, mut pause: impl FnMut()) -> Result<T> {
    for attempt in 0..LOOKUP_LIMIT {
        match read(attempt) {
            Err(STATUS_ABSENT | STATUS_EMPTY | STALE_READ) if attempt + 1 < LOOKUP_LIMIT => pause(),
            result => return result,
        }
    }
    unreachable!()
}

fn window_transition(read: Result<bool>, expected: bool) -> Result<bool> {
    // A closing window may disappear between AXWindows and AXTitle.
    // Poll the next tree within wait's existing deadline. Do not re-press.
    match read {
        Err(STALE_READ) => Ok(false),
        other => other.map(|value| value == expected),
    }
}

struct Hit {
    control: Object,
    role: &'static str,
    label: String,
}
struct Window {
    element: Object,
    title: String,
}
pub struct App {
    app: Object,
    target: Target,
}
impl App {
    pub fn connect(target: Target) -> Result<Self> {
        target.verify()?;
        // SAFETY: AXIsProcessTrusted is the non-prompting process query.
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Err("no existing Accessibility authorization; no prompt requested");
        }
        // SAFETY: create a retained per-app object, never a global AX object.
        let app =
            Object::take(unsafe { AXUIElementCreateApplication(target.pid) }).ok_or(ERR_AX)?;
        app.element(target.pid)?;
        // SAFETY: timeout applies to the target object only.
        unsafe {
            AXUIElementSetMessagingTimeout(app.0, 1.0);
        }
        Ok(Self { app, target })
    }
    fn windows(&self) -> Result<Vec<Window>> {
        let pid = self.target.pid;
        let mut windows = vec![];
        for element in self.app.children(pid, "AXWindows")? {
            if element.attr(pid, "AXRole")? != "AXWindow" {
                continue;
            }
            let mut title = element.attr(pid, "AXTitle")?;
            // A borderless NSWindow may omit its title. Only the quota panel
            // contains both of these named toolbar controls.
            if title.is_empty() {
                let items = self.controls(&element, Some(policy::QUOTA))?;
                if items.iter().any(|t| t.label == "设置")
                    && items.iter().any(|t| t.label == "用量历史")
                {
                    title = policy::QUOTA.into();
                }
            }
            if policy::valid_window(&title)
                && (!self.target.production || policy::readonly_window(&title))
            {
                windows.push(Window { element, title })
            }
        }
        Ok(windows)
    }
    fn status(&self) -> Result<Object> {
        let start = Instant::now();
        find_status(
            |attempt| {
                // Use a new application AX reference after a transiently missing
                // extras bar. This is still bound to the original process identity.
                let probe;
                let app = if attempt == 0 {
                    self
                } else {
                    probe = Self::connect(self.target)?;
                    &probe
                };
                let result = app.read_status();
                if attempt > 0 && (result.is_ok() || attempt + 1 == LOOKUP_LIMIT) {
                    eprintln!(
                        "status_lookups={} lookup_ms={:.2}",
                        attempt + 1,
                        start.elapsed().as_secs_f64() * 1000.
                    );
                }
                result
            },
            || thread::sleep(Duration::from_millis(40)),
        )
    }
    fn read_status(&self) -> Result<Object> {
        let pid = self.target.pid;
        let extras = self.app.get(pid, "AXExtrasMenuBar")?.ok_or(STATUS_ABSENT)?;
        let mut items = extras.children(pid, "AXChildren")?;
        if items.is_empty() {
            return Err(STATUS_EMPTY);
        }
        if items.len() != 1 {
            return Err("expected exactly one RustQA status item");
        }
        let item = items.pop().unwrap();
        if !matches!(
            item.attr(pid, "AXRole")?.as_str(),
            "AXMenuBarItem" | "AXButton"
        ) {
            return Err("unexpected status item role");
        }
        Ok(item)
    }
    fn controls(&self, root: &Object, title: Option<&str>) -> Result<Vec<Hit>> {
        let menu = title.is_none();
        // Never inspect account buttons in the real app. The window's close
        // button is reached directly, without walking its fields or labels.
        if self.target.production && title == Some("账户管理") {
            return Ok(vec![]);
        }
        let pid = self.target.pid;
        let mut hits = vec![];
        let mut queue = root
            .children(pid, "AXChildren")?
            .into_iter()
            .map(|x| (x, 1u8))
            .collect::<Vec<_>>();
        let mut visited = 0;
        while let Some((item, depth)) = queue.pop() {
            visited += 1;
            if depth > 14 || visited > 900 || queue.len() > 900 {
                return Err("unexpected AX tree size");
            }
            let role = item.attr(pid, "AXRole")?;
            let name = match role.as_str() {
                "AXMenuItem" if menu => "AXMenuItem",
                "AXButton" if !menu => "AXButton",
                "AXRadioButton" if !menu => "AXRadioButton",
                "AXTab" if !menu => "AXTab",
                "AXMenu" if menu => {
                    queue.extend(
                        item.children(pid, "AXChildren")?
                            .into_iter()
                            .map(|x| (x, depth + 1)),
                    );
                    continue;
                }
                "AXGroup" | "AXTabGroup" | "AXScrollArea" | "AXSplitGroup" | "AXUnknown"
                    if !menu =>
                {
                    queue.extend(
                        item.children(pid, "AXChildren")?
                            .into_iter()
                            .map(|x| (x, depth + 1)),
                    );
                    continue;
                }
                _ => continue, // includes all inputs, sliders, checkboxes and static text
            };
            // Only action metadata is consulted. Do not request any control value or help string.
            for key in ["AXDescription", "AXTitle"] {
                let raw = item.attr(pid, key)?;
                let matched = if menu {
                    policy::status_item(&raw).map(String::from)
                } else {
                    policy::button(&raw)
                };
                let matched = if self.target.production {
                    if title == Some(policy::QUOTA) && raw == "刷新额度" {
                        Some(raw)
                    } else {
                        matched.filter(|s| match title {
                            Some(window) => policy::readonly_button(window, s),
                            None => policy::readonly_menu(s),
                        })
                    }
                } else {
                    matched
                };
                if let Some(label) = matched {
                    hits.push(Hit {
                        control: item,
                        role: name,
                        label,
                    });
                    break;
                }
            }
        }
        Ok(hits)
    }
    fn buttons(&self, requested: &str) -> Result<Vec<Hit>> {
        let mut hits = vec![];
        for w in self.windows()? {
            if self.target.production && !policy::readonly_button(&w.title, requested) {
                continue;
            }
            hits.extend(self.controls(&w.element, Some(&w.title))?)
        }
        Ok(hits)
    }
    pub fn dump(&self) -> Result<()> {
        if let Ok(status) = self.read_status() {
            println!(
                "AXMenuBarItem\t{}",
                if self.target.production {
                    "AgentQuotaBar"
                } else {
                    policy::STATUS
                }
            );
            for item in self.controls(&status, None)? {
                println!("{}\t{}", item.role, item.label);
            }
        }
        for w in self.windows()? {
            println!("AXWindow\t{}", w.title);
            for item in self.controls(&w.element, Some(&w.title))? {
                println!("{}\t{}", item.role, item.label);
            }
        }
        Ok(())
    }
    pub fn menu(&self) -> Result<Instant> {
        self.status()?.press(self.target)
    }
    pub fn toggle_quota(&self, was_open: bool) -> Result<Instant> {
        let button = self.status()?;
        // An unrelated user action can dismiss the panel during a lookup.
        // Never toggle in the wrong direction after the lookup settles.
        if self.present(policy::QUOTA)? != was_open {
            return Err("quota visibility changed before status action");
        }
        button.press(self.target)
    }
    pub fn menu_item(&self, label: &str) -> Result<()> {
        let hits = self.controls(&self.status()?, None)?;
        policy::choose(&hits, |h| &h.label, label, false)?
            .control
            .press(self.target)
            .map(|_| ())
    }
    pub fn press(&self, label: &str, prefix: bool) -> Result<Instant> {
        let hits = self.buttons(label)?;
        policy::choose(&hits, |h| &h.label, label, prefix)?
            .control
            .press(self.target)
    }
    pub fn present(&self, title: &str) -> Result<bool> {
        let n = self.windows()?.iter().filter(|w| w.title == title).count();
        if n > 1 {
            return Err("ambiguous window");
        }
        Ok(n == 1)
    }
    pub fn close(&self, title: &str) -> Result<Instant> {
        let windows = self.windows()?;
        let window = policy::choose(&windows, |w| &w.title, title, false)?;
        if title == policy::QUOTA {
            return self.toggle_quota(true);
        }
        window
            .element
            .get(self.target.pid, "AXCloseButton")?
            .ok_or("window has no close button")?
            .press(self.target)
    }
    pub fn wait(&self, title: &str, present: bool) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if window_transition(self.present(title), present)? {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(8))
        }
        Err("expected window transition not observed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_window_reference_is_neither_an_open_nor_a_closed_window() {
        for expected in [false, true] {
            assert_eq!(window_transition(Err(STALE_READ), expected), Ok(false));
            assert_eq!(window_transition(Ok(!expected), expected), Ok(false));
            assert_eq!(window_transition(Ok(expected), expected), Ok(true));
            for error in [ERR_OWNER, ERR_AX, "ambiguous window"] {
                assert_eq!(window_transition(Err(error), expected), Err(error));
            }
        }
    }
    #[test]
    fn missing_extras_during_repeated_toggles_do_not_repeat_actions() {
        let mut reads = 0;
        let mut pauses = 0;
        let mut presses = 0;
        for _ in 0..12 {
            let handle = find_status(
                |_| {
                    reads += 1;
                    match reads {
                        5 | 6 => Err(STATUS_ABSENT),
                        7 => Err(STATUS_EMPTY),
                        9 => Err(STALE_READ),
                        _ => Ok("one QA status item"),
                    }
                },
                || pauses += 1,
            )
            .unwrap();
            assert_eq!(handle, "one QA status item");
            presses += 1;
        }
        assert_eq!((reads, pauses, presses), (16, 4, 12));
    }
    #[test]
    fn stop_at_missing_status_budget_and_never_retry_authorization_or_ambiguity() {
        for err in [
            STATUS_ABSENT,
            STATUS_EMPTY,
            STALE_READ,
            ERR_OWNER,
            ERR_AX,
            "ambiguous",
        ] {
            let mut count = 0;
            let result: Result<()> = find_status(
                |_| {
                    count += 1;
                    Err(err)
                },
                || (),
            );
            assert_eq!(result, Err(err));
            assert_eq!(
                count,
                if matches!(err, STATUS_ABSENT | STATUS_EMPTY | STALE_READ) {
                    LOOKUP_LIMIT
                } else {
                    1
                }
            );
        }
    }
}
