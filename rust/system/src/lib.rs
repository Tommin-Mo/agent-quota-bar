//! macOS system integration. No work is scheduled on library initialization.
//! Run blocking system calls on a worker thread, except for init_notifications().
mod agents;
mod diagnostics;
mod login;
mod notifications;
pub use agents::*;
pub use diagnostics::*;
pub use login::*;
pub use notifications::*;

use objc2_foundation::{NSBundle, NSString};
use serde_json::{json, Value};
use std::path::Path;

pub type SystemResult = Result<Value, String>;
const APP_ID: &str = "com.tommin.agentquotabar";
const INSTALL_PATH: &str = "/Applications/AgentQuotaBar.app";
fn bundle_id() -> String {
    NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|s| s.to_string())
        .unwrap_or_default()
}
fn bundle_path() -> String {
    NSBundle::mainBundle().bundlePath().to_string()
}
fn bundle_string(key: &str) -> String {
    NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&NSString::from_str(key))
        .and_then(|v| v.downcast::<NSString>().ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}
fn production(id: &str, runtime: &str, flavor: &str, isolated: bool) -> bool {
    id == APP_ID && runtime == "rust" && flavor == "production" && !isolated
}
fn preview_flag(arg: &std::ffi::OsStr) -> bool {
    let key = arg.as_encoded_bytes().split(|b| *b == b'=').next();
    matches!(key, Some(b"--preview" | b"--render"))
}
fn packaged() -> bool {
    let isolated = std::env::var_os("AGENT_QUOTA_CONFIG").is_some()
        || std::env::args_os().skip(1).any(|arg| preview_flag(&arg));
    production(
        &bundle_id(),
        &bundle_string("AQBRuntime"),
        &bundle_string("AQBBuildFlavor"),
        isolated,
    ) && bundle_path().ends_with(".app")
}
fn installed() -> bool {
    packaged() && bundle_path() == INSTALL_PATH
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qa_metadata_and_isolated_arguments_independently_forbid_live_actions() {
        assert!(production(APP_ID, "rust", "production", false));
        for arg in ["--preview", "--preview=/tmp/fixture", "--render"] {
            assert!(!production(
                APP_ID,
                "rust",
                "production",
                preview_flag(arg.as_ref())
            ));
        }
        assert!(!production(
            "com.tommin.agentquotabar.rustqa",
            "rust",
            "production",
            false
        ));
        assert!(!production(APP_ID, "rust", "qa", false));
        assert!(!production(APP_ID, "", "production", false));
        assert!(!production(APP_ID, "rust", "", false));
        assert!(!preview_flag("--checkin-background".as_ref()));
    }
}
