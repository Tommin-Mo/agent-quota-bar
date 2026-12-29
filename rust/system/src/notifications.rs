use super::*;
use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::{
    define_class, msg_send,
    rc::{autoreleasepool, Retained},
    runtime::{Bool, ProtocolObject},
    AnyThread,
};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDateComponents, NSError, NSObject, NSObjectProtocol, NSTimeZone,
    NSURL,
};
use objc2_user_notifications::*;
use std::{
    ptr::NonNull,
    sync::mpsc::{self, Receiver},
    time::Duration,
};
use uuid::Uuid;

const REMINDER: &str = "doubao-work-daily-reminder";
const WAIT: u64 = 8;
fn open_doubao() {
    let w = NSWorkspace::sharedWorkspace();
    let id = NSString::from_str("com.bot.neotix.doubao");
    if w.URLForApplicationWithBundleIdentifier(&id)
        .is_some_and(|url| w.openURL(&url))
    {
        return;
    }
    if let Some(url) = NSURL::URLWithString(&NSString::from_str("https://www.doubao.com/work")) {
        w.openURL(&url);
    }
}
// Delegate methods are invoked on arbitrary queues. No ivars or AppKit state are accessed here.
define_class!(
    #[unsafe(super=NSObject)]
    #[name = "AQBNotificationDelegate"]
    struct NotificationDelegate;
    unsafe impl NSObjectProtocol for NotificationDelegate {}
    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn foreground(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::Sound,));
        }
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn received(
            &self,
            _: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &DynBlock<dyn Fn()>,
        ) {
            // SAFETY: UserNotifications.framework exports an immutable NSString constant for the default action.
            let action = unsafe { UNNotificationDefaultActionIdentifier };
            if *response.actionIdentifier() == *action
                && response.notification().request().identifier().to_string() == REMINDER
            {
                DispatchQueue::main().exec_async(open_doubao);
            }
            completion.call(());
        }
    }
);
thread_local! {
    // UNUserNotificationCenter only weakly retains the delegate. Keep exactly one on the app thread.
    static DELEGATE: Retained<NotificationDelegate> = {
        // SAFETY: NotificationDelegate has no ivars and inherits NSObject's initializer.
        unsafe{msg_send![NotificationDelegate::alloc(),init]}
    };
}
pub fn init_notifications() -> Result<(), String> {
    MainThreadMarker::new().ok_or("请在主线程初始化通知")?;
    if !packaged() {
        return Err("请从应用程序包启动通知".into());
    }
    DELEGATE.with(|d| {
        UNUserNotificationCenter::currentNotificationCenter()
            .setDelegate(Some(ProtocolObject::from_ref(&**d)))
    });
    Ok(())
}
fn center() -> Result<Retained<UNUserNotificationCenter>, String> {
    if !packaged() {
        return Err("通知需要从应用程序包运行".into());
    }
    if MainThreadMarker::new().is_some() {
        return Err("请从后台线程请求通知".into());
    }
    Ok(UNUserNotificationCenter::currentNotificationCenter())
}
fn wait<T>(rx: Receiver<T>, secs: u64) -> Result<T, String> {
    rx.recv_timeout(Duration::from_secs(secs))
        .map_err(|_| "等待系统通知状态超时".to_owned())
}
fn status(code: UNAuthorizationStatus, style: UNAlertStyle, alerts: bool) -> Value {
    let (status, msg) = match code {
        UNAuthorizationStatus::NotDetermined => ("notDetermined", "尚未授权"),
        UNAuthorizationStatus::Denied => ("denied", "系统通知已关闭"),
        UNAuthorizationStatus::Authorized => ("authorized", "已允许通知"),
        UNAuthorizationStatus::Provisional => ("provisional", "已允许静默通知"),
        UNAuthorizationStatus::Ephemeral => ("ephemeral", "已临时允许通知"),
        _ => ("unknown", "通知状态未知"),
    };
    let enabled = matches!(
        code,
        UNAuthorizationStatus::Authorized
            | UNAuthorizationStatus::Provisional
            | UNAuthorizationStatus::Ephemeral
    );
    let presentation = if !alerts || style == UNAlertStyle::None {
        "未开启弹出提示"
    } else if style == UNAlertStyle::Alert {
        "允许提醒窗口"
    } else {
        "允许横幅"
    };
    json!({"enabled":enabled,"status":status,"statusText":msg,"presentation":presentation})
}
pub fn notification_status() -> SystemResult {
    autoreleasepool(|_| {
        let (tx, rx) = mpsc::channel();
        let handler = RcBlock::new(move |p: NonNull<UNNotificationSettings>| {
            // SAFETY: UserNotifications supplies nonnull settings for this callback's duration.
            let settings = unsafe { p.as_ref() };
            let _ = tx.send(status(
                settings.authorizationStatus(),
                settings.alertStyle(),
                settings.alertSetting() == UNNotificationSetting::Enabled,
            ));
        });
        center()?.getNotificationSettingsWithCompletionHandler(&handler);
        wait(rx, WAIT)
    })
}
pub fn request_notifications() -> SystemResult {
    autoreleasepool(|_| {
        let (tx, rx) = mpsc::channel();
        let handler = RcBlock::new(move |_: Bool, error: *mut NSError| {
            let _ = tx.send(error.is_null());
        });
        center()?.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &handler,
        );
        if !wait(rx, 120)? {
            return Err("通知授权请求失败".into());
        }
        notification_status()
    })
}
fn request(
    id: &str,
    title: &str,
    body: &str,
    hour: Option<u8>,
) -> Result<Retained<UNNotificationRequest>, String> {
    let trigger = if let Some(hour) = hour {
        if hour > 23 {
            return Err("提醒时间无效".into());
        }
        let zone = NSTimeZone::timeZoneWithName(&NSString::from_str("Asia/Shanghai"))
            .ok_or("时区不可用")?;
        let components = NSDateComponents::new();
        components.setTimeZone(Some(&zone));
        components.setHour(hour.into());
        components.setMinute(0);
        Some(
            UNCalendarNotificationTrigger::triggerWithDateMatchingComponents_repeats(
                &components,
                true,
            ),
        )
    } else {
        None
    };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    Ok(
        UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(id),
            &content,
            trigger.as_ref().map(|t| &***t),
        ),
    )
}
fn submit(request: &UNNotificationRequest) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let handler = RcBlock::new(move |error: *mut NSError| {
        let _ = tx.send(error.is_null());
    });
    center()?.addNotificationRequest_withCompletionHandler(request, Some(&handler));
    if wait(rx, WAIT)? {
        Ok(())
    } else {
        Err("系统未接收通知".into())
    }
}
pub fn send_notification(title: &str, body: &str) -> Result<(), String> {
    autoreleasepool(|_| {
        if title.trim().is_empty() || body.trim().is_empty() {
            return Err("通知内容为空".into());
        }
        if notification_status()?["enabled"] != true {
            return Err("系统通知未授权".into());
        }
        let req = request(&format!("low-quota-{}", Uuid::new_v4()), title, body, None)?;
        submit(&req)
    })
}
pub fn set_doubao_reminder(hour: Option<u8>) -> Result<(), String> {
    autoreleasepool(|_| {
        let center = center()?;
        if let Some(h) = hour {
            let req = request(
                REMINDER,
                "豆包工作 · 每日签到",
                "打开豆包客户端查看今日活动。已领取可忽略。",
                Some(h),
            )?;
            if request_notifications()?["enabled"] != true {
                return Err("系统通知未授权".into());
            }
            submit(&req)
        } else {
            let ids = NSArray::from_retained_slice(&[NSString::from_str(REMINDER)]);
            center.removePendingNotificationRequestsWithIdentifiers(&ids);
            center.removeDeliveredNotificationsWithIdentifiers(&ids);
            Ok(())
        }
    })
}
fn scheduled_hour(req: &UNNotificationRequest) -> Option<u8> {
    if req.identifier().to_string() != REMINDER {
        return None;
    }
    let trigger = req
        .trigger()?
        .downcast::<UNCalendarNotificationTrigger>()
        .ok()?;
    let h = trigger.dateComponents().hour();
    (trigger.repeats() && (0..=23).contains(&h)).then_some(h as u8)
}
pub fn doubao_reminder() -> Result<Option<u8>, String> {
    autoreleasepool(|_| {
        let (tx, rx) = mpsc::channel();
        let handler = RcBlock::new(move |p: NonNull<NSArray<UNNotificationRequest>>| {
            // SAFETY: The framework owns the nonnull array while this completion block executes.
            let pending = unsafe { p.as_ref() };
            let _ = tx.send(pending.iter().find_map(|req| scheduled_hour(&req)));
        });
        center()?.getPendingNotificationRequestsWithCompletionHandler(&handler);
        wait(rx, WAIT)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authorization_and_banner_style_are_independent() {
        let s = status(UNAuthorizationStatus::Authorized, UNAlertStyle::None, true);
        assert_eq!(s["enabled"], true);
        assert_eq!(s["presentation"], "未开启弹出提示");
        assert_eq!(
            status(UNAuthorizationStatus::Denied, UNAlertStyle::Banner, false)["enabled"],
            false
        );
        assert_eq!(
            status(
                UNAuthorizationStatus::Provisional,
                UNAlertStyle::Banner,
                true
            )["presentation"],
            "允许横幅"
        );
    }
    #[test]
    fn delegate_matches_user_notifications_protocol() {
        use objc2::{sel, ClassType};
        let class = NotificationDelegate::class();
        for selector in [
            sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:),
            sel!(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:),
        ] {
            assert!(class.instance_method(selector).is_some());
        }
    }
    #[test]
    fn create_in_memory_only() {
        autoreleasepool(|_| {
            assert!(request(REMINDER, "title", "body", Some(24)).is_err());
            for h in [0, 9, 23] {
                let req = request(REMINDER, "title", "body", Some(h)).unwrap();
                assert_eq!(scheduled_hour(&req), Some(h));
                let trigger = req
                    .trigger()
                    .unwrap()
                    .downcast::<UNCalendarNotificationTrigger>()
                    .unwrap();
                assert_eq!(trigger.dateComponents().minute(), 0);
                assert_eq!(
                    trigger
                        .dateComponents()
                        .timeZone()
                        .unwrap()
                        .name()
                        .to_string(),
                    "Asia/Shanghai"
                );
            }
            let req = request("test", "title", "body", None).unwrap();
            assert!(req.trigger().is_none());
            assert!(scheduled_hour(&req).is_none());
        });
    }
}
