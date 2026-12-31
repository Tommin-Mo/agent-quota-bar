use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct RefreshScheduler {
    full: i64,
    balance: i64,
    offline_retry: Option<i64>,
}
impl RefreshScheduler {
    pub fn record_request(&mut self, cfg: &Value, now: i64, only: &[String]) {
        // A single-service refresh or check-in cannot postpone another wallet.
        if only.is_empty() || only.iter().any(|id| id == "deepseek") {
            self.record(cfg, now, only.is_empty());
        }
    }
    pub fn record(&mut self, cfg: &Value, now: i64, full: bool) {
        let interval = integer(&cfg["refreshSeconds"], 300).max(30);
        if full {
            self.full = now.saturating_add(interval)
        }
        self.balance = if cfg["providers"]["deepseek"]["enabled"] == false {
            i64::MAX
        } else {
            now.saturating_add(interval.min(60))
        };
        if self.offline_retry.is_some() {
            self.offline_retry = Some(now.saturating_add(30))
        }
    }
    pub fn set_offline(&mut self, offline: bool, now: i64) {
        if self.offline_retry.is_some() != offline {
            self.offline_retry = offline.then(|| now.saturating_add(30));
        }
    }
    pub fn next(&self) -> i64 {
        self.offline_retry.unwrap_or(self.full.min(self.balance))
    }
    pub fn full_due(&self, now: i64) -> bool {
        self.offline_retry.is_some() || now >= self.full
    }
    pub fn on_open(&self, now: i64, has_snapshot: bool, has_error: bool, in_flight: bool) -> bool {
        !in_flight
            && self.offline_retry.is_none()
            && (now >= self.full || !has_snapshot || has_error)
    }
}
/// None = idle. Some(empty) = pending full refresh. Full always takes priority.
#[derive(Default)]
pub struct RefreshQueue(Option<BTreeSet<String>>);
impl RefreshQueue {
    pub fn enqueue(&mut self, only: &[String]) {
        if let Some(pending) = &mut self.0 {
            if only.is_empty() {
                pending.clear()
            } else if !pending.is_empty() {
                pending.extend(only.iter().cloned())
            }
        } else {
            self.0 = Some(only.iter().cloned().collect())
        }
    }
    pub fn take(&mut self) -> Option<Vec<String>> {
        self.0.take().map(|s| s.into_iter().collect())
    }
}
fn valid_cookie(cookie: &Value) -> bool {
    let s = string(cookie);
    if s.chars().any(char::is_control) {
        return false;
    }
    let s = s
        .split_once(':')
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("cookie"))
        .map(|(_, v)| v)
        .unwrap_or(s);
    !s.trim().is_empty()
}
pub fn needs_doubao_reader(cfg: &Value) -> bool {
    cfg["providers"]["doubao"]["enabled"] != false
        && !list(&cfg["hiddenProviders"]).iter().any(|v| v == "doubao")
        && !valid_cookie(&cfg["providers"]["doubao"]["cookie"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrelated_refresh_preserves_the_balance_deadline() {
        let cfg = json!({"refreshSeconds": 300});
        let mut scheduler = RefreshScheduler::default();
        scheduler.record_request(&cfg, 1000, &[]);
        scheduler.record_request(&cfg, 1059, &["trae".into(), "workbuddy".into()]);
        assert_eq!(scheduler.next(), 1060);
        scheduler.record_request(&cfg, 1060, &["deepseek".into(), "codex".into()]);
        assert_eq!(scheduler.next(), 1120);
        assert!(!scheduler.full_due(1299));
        assert!(scheduler.full_due(1300));
    }
}
