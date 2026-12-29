//! Whole-process readings only. No task port, debugger attachment or privilege request.
use crate::{installed, policy::BUNDLE, Result};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use std::{
    io::{self, Write},
    mem::MaybeUninit,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type Info = libc::rusage_info_v0;
fn resources(pid: i32) -> Result<Info> {
    let mut out = MaybeUninit::<Info>::uninit();
    // SAFETY: RUSAGE_INFO_V0 writes exactly one rusage_info_v0 into the aligned output.
    let status =
        unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, out.as_mut_ptr().cast()) };
    if status != 0 {
        return Err("process memory counters unavailable");
    }
    // SAFETY: the syscall populated all fields on success.
    Ok(unsafe { out.assume_init() })
}

fn matches_bundle(bundle: &str, production: bool) -> bool {
    bundle
        == if production {
            installed::BUNDLE
        } else {
            BUNDLE
        }
}
fn verify_bundle(pid: i32, production: bool) -> Result<()> {
    let allowed = autoreleasepool(|_| {
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid).is_some_and(|app| {
            app.processIdentifier() == pid
                && !app.isTerminated()
                && app
                    .bundleIdentifier()
                    .is_some_and(|id| matches_bundle(&id.to_string(), production))
        })
    });
    if !allowed {
        return Err("refused: unexpected bundle or target mode");
    }
    if production {
        installed::check_path(pid)?
    }
    Ok(())
}
#[derive(Clone, Copy)]
pub struct Target {
    pub pid: i32,
    pub production: bool,
    start: u64,
    image: [u8; 16],
}
impl Target {
    pub fn connect(pid: i32, production: bool) -> Result<Self> {
        if pid <= 1 {
            return Err("explicit positive PID required");
        }
        verify_bundle(pid, production)?;
        let r = resources(pid)?;
        if r.ri_proc_start_abstime == 0 || r.ri_proc_exit_abstime != 0 {
            return Err("no live process");
        }
        if production {
            installed::check_signature(pid)?;
        }
        let target = Self {
            pid,
            production,
            start: r.ri_proc_start_abstime,
            image: r.ri_uuid,
        };
        target.verify()?;
        Ok(target)
    }
    pub fn verify(self) -> Result<()> {
        verify_bundle(self.pid, self.production)?;
        self.read().map(|_| ())
    }
    fn read(self) -> Result<Info> {
        let r = resources(self.pid)?;
        if r.ri_proc_exit_abstime != 0
            || r.ri_proc_start_abstime != self.start
            || r.ri_uuid != self.image
        {
            return Err("target process changed; stopping");
        }
        Ok(r)
    }
}
#[derive(Clone, Copy)]
pub struct Trace {
    pub target: Target,
    pub origin: Instant,
}
impl Trace {
    pub fn begin(target: Target) -> Self {
        println!("unix_ms\telapsed_us\titeration\tphase\tphys_footprint_bytes\trss_bytes");
        Self {
            target,
            origin: Instant::now(),
        }
    }
    pub fn point(self, iteration: u32, phase: &str) -> Result<()> {
        let r = self.target.read()?;
        let elapsed = self.origin.elapsed().as_micros();
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "invalid clock")?
            .as_millis();
        writeln!(
            io::stdout().lock(),
            "{wall}\t{elapsed}\t{iteration}\t{phase}\t{}\t{}",
            r.ri_phys_footprint,
            r.ri_resident_size
        )
        .map_err(|_| "trace output closed")
    }
    pub fn sample(self, seconds: u64, interval_ms: u64) -> Result<()> {
        let interval = Duration::from_millis(interval_ms);
        let duration = Duration::from_secs(seconds);
        let mut due = self.origin;
        loop {
            self.point(0, "sample")?;
            if self.origin.elapsed() >= duration {
                break;
            }
            due += interval;
            if due < Instant::now() {
                due = Instant::now() + interval;
            }
            thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn production_not_allowed() {
        use super::*;
        for s in [
            "",
            "com.tommin.agentquotabar",
            "com.tommin.agentquotabar.rustqa.extra",
            "COM.TOMMIN.AGENTQUOTABAR.RUSTQA",
        ] {
            assert!(!matches_bundle(s, false))
        }
        assert!(matches_bundle("com.tommin.agentquotabar.rustqa", false));
        assert!(!matches_bundle("com.tommin.agentquotabar.rustqa", true));
        assert!(matches_bundle("com.tommin.agentquotabar", true));
        assert!(Target::connect(0, true).is_err());
        assert!(Target::connect(-1, false).is_err());
    }
}
