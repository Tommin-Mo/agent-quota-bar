//! Read-only helper for the --read-doubao-quota subprocess. No client launch,
//! desktop control, capture-access request, screenshots on disk or OCR logging.
use crate::DOUBAO_BUNDLE;
use block2::RcBlock;
use objc2::{
    class, msg_send,
    rc::{autoreleasepool, Allocated, Retained},
    runtime::AnyObject,
    MainThreadMarker,
};
use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGImage, CGPreflightScreenCaptureAccess};
use objc2_foundation::{NSArray, NSDate, NSDictionary, NSRunLoop, NSString};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::mpsc::{self, Sender},
    time::{Duration, Instant},
};

// ScreenCaptureKit and Vision calls use the SDK's Objective-C ABI. No Swift,
// executable helper scripts or private frameworks are required.
#[link(name = "ScreenCaptureKit", kind = "framework")]
extern "C" {}
#[link(name = "Vision", kind = "framework")]
extern "C" {}

pub fn screen_access() -> bool {
    CGPreflightScreenCaptureAccess()
}

pub fn amount(text: &str) -> Option<u64> {
    let raw = text.trim();
    let n = raw.strip_suffix(['↗', '入']).unwrap_or(raw).trim_end();
    let mut parts = n.split([',', '，']);
    let lead = parts.next()?;
    if lead.is_empty() || !lead.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut total = lead.parse::<u64>().ok()?;
    for part in parts {
        if lead.len() > 3 || part.len() != 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        total = total.checked_mul(1000)?.checked_add(part.parse().ok()?)?;
    }
    (total <= 9_007_199_254_740_991).then_some(total)
}

struct Row {
    text: String,
    rect: CGRect,
}
impl Row {
    fn mid_y(&self) -> f64 {
        self.rect.origin.y + self.rect.size.height / 2.
    }
    fn label(&self) -> bool {
        self.rect.origin.x < 0.25
            && self
                .text
                .trim_end()
                .strip_suffix("可用额度")
                .is_some_and(|prefix| !prefix.chars().any(char::is_alphanumeric))
    }
}

fn quota_in(rows: &[Row]) -> Option<u64> {
    let mut found = None;
    for label in rows.iter().filter(|r| r.label()) {
        let mut matches = rows
            .iter()
            .filter(|r| {
                r.rect.origin.x > label.rect.origin.x + label.rect.size.width
                    && (r.mid_y() - label.mid_y()).abs()
                        < 0.55 * r.rect.size.height.max(label.rect.size.height)
            })
            .filter_map(|line| amount(&line.text));
        if let Some(n) = matches.next() {
            if found.is_some() || matches.next().is_some() {
                return None;
            }
            found = Some(n)
        }
    }
    found
}

fn rectangle(width: f64, height: f64) -> CGRect {
    CGRect::new(CGPoint::new(0., 0.), CGSize::new(width, height))
}

fn recognize(image: &CGImage) -> Option<u64> {
    let rect = rectangle(
        CGImage::width(Some(image)).min(600) as f64,
        CGImage::height(Some(image)) as f64,
    );
    let sidebar = CGImage::with_image_in_rect(Some(image), rect)?;
    let languages =
        NSArray::from_retained_slice(&[NSString::from_str("zh-Hans"), NSString::from_str("en-US")]);
    // SAFETY: Vision requests are created and performed synchronously on this
    // callback only. All borrowed Objective-C objects outlive their calls.
    unsafe {
        let request: Retained<AnyObject> = msg_send![class!(VNRecognizeTextRequest), new];
        let _: () = msg_send![&*request,setUsesCPUOnly:true];
        let _: () = msg_send![&*request,setRecognitionLanguages:&*languages];
        let _: () = msg_send![&*request,setUsesLanguageCorrection:false];
        let allocated: Allocated<AnyObject> = msg_send![class!(VNImageRequestHandler), alloc];
        let options = NSDictionary::<NSString, AnyObject>::new();
        let handler: Option<Retained<AnyObject>> =
            msg_send![allocated,initWithCGImage:&*sidebar,options:&*options];
        let handler = handler?;
        let requests = NSArray::from_slice(&[&*request]);
        let ok: bool = msg_send![&*handler,performRequests:&*requests,error:std::ptr::null_mut::<*mut AnyObject>()];
        if !ok {
            return None;
        }
        let results: Option<Retained<NSArray<AnyObject>>> = msg_send![&*request, results];
        let mut rows = Vec::new();
        for result in results?.iter() {
            let candidates: Retained<NSArray<AnyObject>> = msg_send![&*result,topCandidates:1usize];
            if candidates.is_empty() {
                continue;
            }
            let candidate = candidates.objectAtIndex(0);
            let s: Retained<NSString> = msg_send![&*candidate, string];
            let text = s.to_string();
            let rect: CGRect = msg_send![&*result, boundingBox];
            let row = Row { text, rect };
            if row.label() || amount(&row.text).is_some() {
                rows.push(row)
            }
        }
        quota_in(&rows)
    }
}
struct Window {
    obj: Retained<AnyObject>,
    frame: CGRect,
}
fn windows(content: &AnyObject) -> Vec<Window> {
    let mut found = Vec::new();
    // SAFETY: SCShareableContent.windows contains SCWindow objects. Retain
    // only immutable descriptors for the requested app, never window titles.
    unsafe {
        let windows: Retained<NSArray<AnyObject>> = msg_send![content, windows];
        for window in windows.iter() {
            let owner: Option<Retained<AnyObject>> = msg_send![&*window, owningApplication];
            let Some(owner) = owner else { continue };
            let bundle: Option<Retained<NSString>> = msg_send![&*owner, bundleIdentifier];
            if bundle.is_none_or(|b| b.to_string() != DOUBAO_BUNDLE) {
                continue;
            }
            let layer: isize = msg_send![&*window, windowLayer];
            let frame: CGRect = msg_send![&*window, frame];
            if layer == 0
                && frame.size.width > 250.
                && frame.size.height > 150.
                && frame.size.height <= 16384.
            {
                found.push(Window { obj: window, frame })
            }
        }
    }
    found.sort_by(|a, b| {
        let area = |w: &Window| w.frame.size.width * w.frame.size.height;
        area(b).total_cmp(&area(a))
    });
    found.truncate(5);
    found
}

fn capture(list: Vec<Window>, tx: Sender<String>, until: Instant) {
    if Instant::now() >= until {
        return;
    }
    let mut iter = list.into_iter();
    let Some(w) = iter.next() else {
        let _ = tx.send("notVisible".into());
        return;
    };
    if !screen_access() {
        let _ = tx.send("permission".into());
        return;
    }
    let remaining: Vec<_> = iter.collect();
    let rect = rectangle(w.frame.size.width.min(300.), w.frame.size.height);
    let callback = RcBlock::new(move |image: *const CGImage, _error: *mut AnyObject| {
        let result = catch_unwind(AssertUnwindSafe(|| {
            // The callback owns no image. Use the reference strictly inside it.
            let value = autoreleasepool(|_| unsafe { image.as_ref() }.and_then(recognize));
            match value {
                Some(n) => {
                    let _ = tx.send(n.to_string());
                }
                None => capture(
                    remaining
                        .iter()
                        .map(|w| Window {
                            obj: w.obj.clone(),
                            frame: w.frame,
                        })
                        .collect(),
                    tx.clone(),
                    until,
                ),
            }
        }));
        if result.is_err() {
            let _ = tx.send("unavailable".into());
        }
    });
    // SAFETY: ScreenCaptureKit copies its completion block before returning.
    // Each attempt targets a single verified window and a left-hand sourceRect.
    unsafe {
        let config: Retained<AnyObject> = msg_send![class!(SCStreamConfiguration), new];
        let _: () = msg_send![&*config,setSourceRect:rect];
        let _: () = msg_send![&*config,setWidth:(rect.size.width*2.) as usize];
        let _: () = msg_send![&*config,setHeight:(rect.size.height*2.) as usize];
        let _: () = msg_send![&*config,setShowsCursor:false];
        let _: () = msg_send![&*config,setIgnoreShadowsSingleWindow:true];
        let alloc: Allocated<AnyObject> = msg_send![class!(SCContentFilter), alloc];
        let filter: Retained<AnyObject> = msg_send![alloc,initWithDesktopIndependentWindow:&*w.obj];
        let _: () = msg_send![class!(SCScreenshotManager),captureImageWithFilter:&*filter,configuration:&*config,completionHandler:&*callback];
    }
}

/// Blocking, bounded, single-frame-at-a-time fallback. Run in the existing
/// one-shot helper process to release Vision memory immediately after reading.
pub fn doubao_quota() -> String {
    autoreleasepool(|_| {
        if !screen_access() {
            return "permission".into();
        }
        if NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
            DOUBAO_BUNDLE,
        ))
        .is_empty()
        {
            return "notRunning".into();
        }
        let until = Instant::now() + Duration::from_secs(110);
        let (tx, rx) = mpsc::channel();
        let callback = RcBlock::new(move |content: *mut AnyObject, _error: *mut AnyObject| {
            let result = catch_unwind(AssertUnwindSafe(|| {
                autoreleasepool(|_| {
                    // The SCShareableContent pointer belongs to the completion callback.
                    if let Some(content) = unsafe { content.as_ref() } {
                        capture(windows(content), tx.clone(), until);
                    } else {
                        let _ = tx.send("unavailable".into());
                    }
                })
            }));
            if result.is_err() {
                let _ = tx.send("unavailable".into());
            }
        });
        unsafe {
            let _: () = msg_send![class!(SCShareableContent),getShareableContentExcludingDesktopWindows:true,onScreenWindowsOnly:true,completionHandler:&*callback];
        }
        drop(callback);
        if MainThreadMarker::new().is_some() {
            // A command-line helper may have no NSApplication.run() event loop.
            let loop_ = NSRunLoop::currentRunLoop();
            while Instant::now() < until {
                match rx.recv_timeout(Duration::from_millis(8)) {
                    Ok(value) => return value,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                autoreleasepool(|_| {
                    loop_.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02))
                });
            }
            "unavailable".to_string()
        } else {
            rx.recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| "unavailable".into())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(text: &str, x: f64, y: f64) -> Row {
        Row {
            text: text.into(),
            rect: CGRect::new(CGPoint::new(x, y), CGSize::new(0.18, 0.05)),
        }
    }
    #[test]
    fn accept_only_unambiguous_amounts() {
        for text in ["1,200 ↗", " 1，200 入 ", "1200"] {
            assert_eq!(amount(text), Some(1200))
        }
        assert_eq!(amount("0"), Some(0));
        for text in [
            "",
            "1 200",
            "4,50",
            "5555,555",
            "1.0",
            "-2",
            "200积分",
            "↗",
            "1↗入",
            "123,",
            "1111111111111111111111",
        ] {
            assert_eq!(amount(text), None)
        }
    }
    #[test]
    fn label_location_alignment_and_uniqueness() {
        assert_eq!(
            quota_in(&[row("• 可用额度", 0.10, 0.2), row("7，201", 0.6, 0.21)]),
            Some(7201)
        );
        for title in ["累计获得", "不可用额度", "上次可用额度", "剩余额度"] {
            assert_eq!(
                quota_in(&[row(title, 0.10, 0.2), row("123", 0.6, 0.2)]),
                None
            );
        }
        assert_eq!(
            quota_in(&[row("可用额度", 0.3, 0.2), row("123", 0.6, 0.2)]),
            None
        );
        assert_eq!(
            quota_in(&[row("可用额度", 0.1, 0.2), row("123", 0.6, 0.26)]),
            None
        );
        assert_eq!(
            quota_in(&[row("可用额度", 0.1, 0.2), row("123", 0.25, 0.2)]),
            None
        );
        assert_eq!(
            quota_in(&[
                row("可用额度", 0.1, 0.2),
                row("123", 0.6, 0.2),
                row("4", 0.81, 0.21)
            ]),
            None
        );
    }
}
