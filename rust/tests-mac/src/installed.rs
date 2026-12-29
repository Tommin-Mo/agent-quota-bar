//! Explicit, read-only production mode. Verify the running guest, then its
//! sealed bundle. Inspect only signed metadata, never the app's user files.
use crate::Result;
use std::{ffi::c_void, path::Path, ptr};

pub const BUNDLE: &str = "com.tommin.agentquotabar";
const EXE: &str = "/Applications/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar";
const ERR: &str =
    "refused: expected the signed production Rust build 81 installed in /Applications";
const EXPECTED: [(&str, &str); 5] = [
    ("CFBundleIdentifier", BUNDLE),
    ("CFBundleExecutable", "AgentQuotaBar"),
    ("AQBRuntime", "rust"),
    ("AQBBuildFlavor", "production"),
    ("CFBundleVersion", "81"),
];

type Raw = *const c_void;
#[link(name = "Security", kind = "framework")]
extern "C" {
    static kSecGuestAttributePid: Raw;
    static kSecCodeInfoIdentifier: Raw;
    static kSecCodeInfoPList: Raw;
    fn SecCodeCopyGuestWithAttributes(host: Raw, attrs: Raw, flags: u32, out: *mut Raw) -> i32;
    fn SecCodeCheckValidity(code: Raw, flags: u32, requirement: Raw) -> i32;
    fn SecCodeCopyStaticCode(code: Raw, flags: u32, out: *mut Raw) -> i32;
    fn SecStaticCodeCheckValidity(code: Raw, flags: u32, requirement: Raw) -> i32;
    fn SecCodeCopySigningInformation(code: Raw, flags: u32, out: *mut Raw) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFNumberCreate(alloc: Raw, kind: isize, value: Raw) -> Raw;
    fn CFStringCreateWithBytes(
        alloc: Raw,
        bytes: *const u8,
        count: isize,
        enc: u32,
        external: u8,
    ) -> Raw;
    fn CFDictionaryCreate(
        alloc: Raw,
        keys: *const Raw,
        values: *const Raw,
        count: isize,
        key_callbacks: Raw,
        value_callbacks: Raw,
    ) -> Raw;
    fn CFDictionaryGetValue(dict: Raw, key: Raw) -> Raw;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFGetTypeID(obj: Raw) -> usize;
    fn CFEqual(a: Raw, b: Raw) -> u8;
    fn CFRelease(obj: Raw);
    // Only the addresses are passed to Core Foundation. Never load the structs.
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
}
struct Owned(Raw);
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: only non-null Create/Copy results are wrapped here.
        unsafe { CFRelease(self.0) }
    }
}
impl Owned {
    fn take(obj: Raw) -> Result<Self> {
        if obj.is_null() {
            Err(ERR)
        } else {
            Ok(Self(obj))
        }
    }
    fn copy(f: impl FnOnce(*mut Raw) -> i32) -> Result<Self> {
        let mut obj = ptr::null();
        if f(&mut obj) != 0 {
            return Err(ERR);
        }
        Self::take(obj)
    }
    fn word(s: &str) -> Result<Self> {
        // SAFETY: the bytes live for the call and are copied.
        Self::take(unsafe {
            CFStringCreateWithBytes(ptr::null(), s.as_ptr(), s.len() as isize, 0x0800_0100, 0)
        })
    }
}

pub fn check_path(pid: i32) -> Result<()> {
    let mut buf = [0u8; 4096];
    // SAFETY: writable buffer of PROC_PIDPATHINFO_MAXSIZE, with checked length.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0
        || buf.get(..n as usize) != Some(EXE.as_bytes())
        || !Path::new(EXE)
            .canonicalize()
            .is_ok_and(|p| p == Path::new(EXE))
    {
        return Err(ERR);
    }
    Ok(())
}

pub fn check_signature(pid: i32) -> Result<()> {
    // SAFETY: use only a PID-scoped SecCode, owned CF Create/Copy outputs and
    // borrowed values whose containing dictionary lives until the checks end.
    unsafe {
        let nil = ptr::null();
        let number = Owned::take(CFNumberCreate(nil, 3, ptr::addr_of!(pid).cast()))?; // kCFNumberSInt32Type
        let attrs = Owned::take(CFDictionaryCreate(
            nil,
            &kSecGuestAttributePid,
            &number.0,
            1,
            ptr::addr_of!(kCFTypeDictionaryKeyCallBacks).cast(),
            ptr::addr_of!(kCFTypeDictionaryValueCallBacks).cast(),
        ))?;
        let guest = Owned::copy(|out| SecCodeCopyGuestWithAttributes(nil, attrs.0, 0, out))?;
        if SecCodeCheckValidity(guest.0, 0, nil) != 0 {
            return Err(ERR);
        }
        let file = Owned::copy(|out| SecCodeCopyStaticCode(guest.0, 1, out))?;
        // All architectures, recursive nested code and strict validation.
        if SecStaticCodeCheckValidity(file.0, 1 | 8 | 16, nil) != 0 {
            return Err(ERR);
        }
        let info = Owned::copy(|out| SecCodeCopySigningInformation(file.0, 0, out))?;
        let identifier = CFDictionaryGetValue(info.0, kSecCodeInfoIdentifier);
        let plist = CFDictionaryGetValue(info.0, kSecCodeInfoPList);
        if identifier.is_null()
            || CFEqual(identifier, Owned::word(BUNDLE)?.0) == 0
            || plist.is_null()
            || CFGetTypeID(plist) != CFDictionaryGetTypeID()
        {
            return Err(ERR);
        }
        for (k, v) in EXPECTED {
            let value = CFDictionaryGetValue(plist, Owned::word(k)?.0);
            if value.is_null() || CFEqual(value, Owned::word(v)?.0) == 0 {
                return Err(ERR);
            }
        }
    }
    Ok(())
}
