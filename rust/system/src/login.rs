use super::*;
use objc2::{
    class, msg_send,
    rc::{autoreleasepool, Retained},
    runtime::AnyObject,
};
use objc2_foundation::NSError;

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}

fn status(code: isize) -> Value {
    let (name, msg) = match code {
        0 => ("notRegistered", "已关闭"),
        1 => ("enabled", "已开启 · 登录后自动启动"),
        2 => ("requiresApproval", "已登记 · 请在系统设置的登录项中允许"),
        3 => ("notFound", "请把 App 放到「应用程序」后再开启"),
        _ => ("unknown", "未知状态"),
    };
    json!({"status":name,"enabled":code==1,"requiresApproval":code==2,"statusText":msg})
}
fn service() -> Retained<AnyObject> {
    // SAFETY: macOS 13+ SMAppService.h declares +mainAppService returning a nonnull SMAppService.
    unsafe { msg_send![class!(SMAppService), mainAppService] }
}
fn state(service: &AnyObject) -> isize {
    // SAFETY: service comes only from the above factory. SMAppServiceStatus is NSInteger.
    unsafe { msg_send![service, status] }
}
pub fn login_status() -> Value {
    autoreleasepool(|_| {
        if installed() {
            status(state(&service()))
        } else {
            status(3)
        }
    })
}
pub fn set_login(enabled: bool) -> SystemResult {
    autoreleasepool(|_| {
        if !installed() {
            return Err("请在正式安装的应用中修改登录项".into());
        }
        let app = service();
        let before = state(&app);
        if (enabled && matches!(before, 1 | 2)) || (!enabled && before == 0) {
            return Ok(status(before));
        }
        // SAFETY: SMAppService's documented register/unregister selectors both use BOOL and NSError**.
        let result: Result<(), Retained<NSError>> = unsafe {
            if enabled {
                msg_send![&*app,registerAndReturnError:_]
            } else {
                msg_send![&*app,unregisterAndReturnError:_]
            }
        };
        let after = state(&app);
        if let Err(e) = result {
            if !(enabled && after == 2) {
                return Err(format!("无法修改登录项（系统错误 {}）", e.code()));
            }
        }
        Ok(status(after))
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn service_management_has_expected_selectors_without_registering() {
        use objc2::sel;
        let class = class!(SMAppService);
        assert!(class.class_method(sel!(mainAppService)).is_some());
        for selector in [
            sel!(status),
            sel!(registerAndReturnError:),
            sel!(unregisterAndReturnError:),
        ] {
            assert!(class.instance_method(selector).is_some());
        }
    }
    #[test]
    fn approval_is_distinct_from_enabled() {
        for i in [-1, 0, 1, 2, 3, 42] {
            assert_eq!(status(i)["enabled"], i == 1);
            assert_eq!(status(i)["requiresApproval"], i == 2);
        }
    }
}
