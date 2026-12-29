use block2::{Block, RcBlock};
use dispatch2::{DispatchQueue, DispatchRetained};
use std::{
    ffi::c_void,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc, OnceLock,
    },
};

type Native = *mut c_void;
#[link(name = "Network", kind = "framework")]
extern "C" {
    fn nw_path_monitor_create() -> Native;
    fn nw_path_monitor_set_update_handler(monitor: Native, handler: &Block<dyn Fn(Native)>);
    fn nw_path_monitor_set_queue(monitor: Native, queue: *mut DispatchQueue);
    fn nw_path_monitor_start(monitor: Native);
    fn nw_path_monitor_cancel(monitor: Native);
    fn nw_path_get_status(path: Native) -> u32;
    fn nw_release(object: Native);
}

pub struct NetworkMonitor {
    native: Native,
    alive: Arc<AtomicBool>,
}
// Network.framework owns the serial queue and copied handler once started.
// The monitor is opaque, supports cancellation from any thread, and has one owner.
unsafe impl Send for NetworkMonitor {}
unsafe impl Sync for NetworkMonitor {}
impl Drop for NetworkMonitor {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if !self.native.is_null() {
            unsafe {
                nw_path_monitor_cancel(self.native);
                nw_release(self.native);
            }
        }
    }
}

/// Receive network route changes on a private serial queue. No probes or DNS requests.
pub fn monitor_network(callback: impl Fn(bool) + Send + Sync + 'static) -> NetworkMonitor {
    let native = unsafe { nw_path_monitor_create() };
    let alive = Arc::new(AtomicBool::new(true));
    let flag = alive.clone();
    if !native.is_null() {
        let queue = DispatchQueue::new("com.tommin.agentquotabar.network", None);
        let block = RcBlock::new(move |path: Native| {
            if !path.is_null() && flag.load(Ordering::Acquire) {
                let online = unsafe { nw_path_get_status(path) } == 1;
                let _ = catch_unwind(AssertUnwindSafe(|| callback(online)));
            }
        });
        unsafe {
            nw_path_monitor_set_queue(native, DispatchRetained::as_ptr(&queue).as_ptr());
            nw_path_monitor_set_update_handler(native, &block);
            nw_path_monitor_start(native);
        }
    }
    NetworkMonitor { native, alive }
}

/// Lazy polling alternative to monitor_network. None until the first status arrives.
pub fn network_online() -> Option<bool> {
    static MONITOR: OnceLock<NetworkMonitor> = OnceLock::new();
    static ONLINE: AtomicU8 = AtomicU8::new(0);
    MONITOR.get_or_init(|| {
        monitor_network(|value| ONLINE.store(if value { 1 } else { 2 }, Ordering::Release))
    });
    match ONLINE.load(Ordering::Acquire) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}
