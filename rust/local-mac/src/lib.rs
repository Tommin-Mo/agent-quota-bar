//! On-demand macOS helpers. Nothing runs when the crate is linked.
mod activity;
mod network;
pub use activity::{frontmost_provider, latest_codex_ms, latest_opencode_ms, provider_for_bundle};
pub use network::{monitor_network, network_online, NetworkMonitor};
pub const DOUBAO_BUNDLE: &str = "com.bot.neotix.doubao";
mod doubao;
pub use doubao::{amount, doubao_quota, screen_access};
#[cfg(test)]
mod tests {
    // Verify native linkage without calling TCC, Vision, NSWorkspace or Network APIs.
    #[test]
    fn resolves_system_entrypoints_without_invocation() {
        std::hint::black_box(super::doubao_quota as fn() -> String);
        std::hint::black_box(super::frontmost_provider as fn() -> Option<String>);
        std::hint::black_box(super::network_online as fn() -> Option<bool>);
    }
}
