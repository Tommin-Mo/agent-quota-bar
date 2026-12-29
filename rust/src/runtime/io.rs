//! Only trusted, compiled-in destinations are opened. Imported providers are inert JSON.
use super::*;
use objc2_foundation::{NSArray, NSURL};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub(super) fn edit_menu(mtm: MainThreadMarker) {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns("AgentQuotaBar"));
    let edit = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns("编辑"));
    // SAFETY: standard AppKit actions are resolved in the first-responder chain.
    unsafe {
        for (title, key, action) in [
            ("撤销", "z", sel!(undo:)),
            ("重做", "Z", sel!(redo:)),
            ("剪切", "x", sel!(cut:)),
            ("拷贝", "c", sel!(copy:)),
            ("粘贴", "v", sel!(paste:)),
            ("全选", "a", sel!(selectAll:)),
        ] {
            edit.addItemWithTitle_action_keyEquivalent(&ns(title), Some(action), &ns(key));
        }
        menu.addItemWithTitle_action_keyEquivalent(&ns("编辑"), None, &ns(""))
            .setSubmenu(Some(&edit));
    }
    NSApplication::sharedApplication(mtm).setMainMenu(Some(&menu));
}
fn address(key: &str) -> Option<&str> {
    Some(match key{
        "notifications"=>"x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=com.tommin.agentquotabar",
        "login-items"=>"x-apple.systempreferences:com.apple.LoginItems-Settings.extension",
        "screen-access"=>"x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
        "https://chatgpt.com/"|"https://claude.ai/"|"https://platform.deepseek.com/api_keys"|
        "https://opencode.ai/auth"|"https://opencode.ai/go"|"https://www.workbuddy.cn/login/"|
        "https://www.trae.ai/"|"https://www.trae.cn/"|"https://www.doubao.com/"=>key,
        _=>return None,
    })
}
pub(super) fn open(key: &str) -> bool {
    let workspace = NSWorkspace::sharedWorkspace();
    let url = if key == "doubao" {
        workspace.URLForApplicationWithBundleIdentifier(&ns(aqb_local_mac::DOUBAO_BUNDLE))
    } else {
        address(key).and_then(|u| NSURL::URLWithString(&ns(u)))
    };
    url.is_some_and(|u| workspace.openURL(&u))
}
fn feed_file(dir: &Path, id: &str) -> Option<PathBuf> {
    if !aqb_providers::valid_feed_id(id) {
        return None;
    }
    let root = dir.canonicalize().ok()?.join("agents");
    if !root.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let file = root.join(format!("{id}.json"));
    if !file.symlink_metadata().ok()?.is_file() || file.canonicalize().ok()? != file {
        return None;
    }
    Some(file)
}
pub(super) fn reveal(paths: &Paths, key: &str) -> bool {
    let file = match key {
        "config" => paths.config.clone(),
        "backups" | "agents" => paths.dir().join(key),
        _ if key.starts_with("feed:") => {
            let Some(file) = feed_file(paths.dir(), &key["feed:".len()..]) else {
                return false;
            };
            file
        }
        _ => return false,
    };
    if file.symlink_metadata().is_err() {
        if key != "agents" {
            return false;
        }
        if fs::DirBuilder::new().mode(0o700).create(&file).is_err() {
            return false;
        }
    }
    let Some(s) = file.to_str() else { return false };
    let url = NSURL::fileURLWithPath(&ns(s));
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_slice(&[&*url]));
    true
}
pub(super) fn template() -> bool {
    let board = NSPasteboard::generalPasteboard();
    let doc = json!({"schema":1,"name":"服务名称","updatedAt":"<采样时刻 ISO 8601>","metrics":[{"type":"percent","label":"本周","remaining":"<0 到 100 的数值>"}]});
    board.clearContents();
    // SAFETY: plain text only. No path, account or cached value is copied.
    unsafe {
        board.setString_forType(
            &ns(&serde_json::to_string_pretty(&doc).unwrap_or_default()),
            NSPasteboardTypeString,
        )
    }
}
pub(super) fn choose_file(mtm: MainThreadMarker) -> Option<PathBuf> {
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    panel.setResolvesAliases(false);
    panel.setMessage(Some(&ns("选择服务额度 JSON 文件")));
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    Some(PathBuf::from(panel.URL()?.path()?.to_string()))
}
pub(super) fn import(config: &Path, path: &Path) -> Result<Value, String> {
    let dir = config.parent().ok_or("配置路径无效")?;
    if path.extension().is_none_or(|x| x != "json") {
        return Err("请选择 .json 文件".into());
    }
    let id = path
        .file_stem()
        .and_then(|x| x.to_str())
        .ok_or("文件名无效")?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "文件不可读")?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 65536)
    {
        return Err("请选择不超过 64 KiB 的普通文件".into());
    }
    let mut bytes = Vec::new();
    file.take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| "文件读取不完整")?;
    let (validated, reading) = aqb_providers::parse_import(id, &bytes)?;
    let body = serde_json::to_vec_pretty(&validated).map_err(|_| "无法整理额度数据")?;
    let target = dir.join("agents");
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&target) {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return Err("无法创建接入目录".into());
        }
    }
    use std::os::fd::{AsRawFd, FromRawFd};
    let folder = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(&target)
        .map_err(|_| "接入目录不可用")?;
    let dest = std::ffi::CString::new(format!("{id}.json")).map_err(|_| "文件名无效")?;
    // SAFETY: the directory descriptor stays alive. Validated id contains no
    // slash; O_EXCL prevents overwrites, even after a conflicting import.
    let fd = unsafe {
        libc::openat(
            folder.as_raw_fd(),
            dest.as_ptr(),
            libc::O_EXCL | libc::O_CREAT | libc::O_CLOEXEC | libc::O_WRONLY | libc::O_NOFOLLOW,
            0o600 as libc::c_int,
        )
    };
    if fd < 0 {
        return Err("已存在同名服务，或没有写入权限".into());
    }
    // SAFETY: ownership of the fresh descriptor transfers to File.
    let mut output = unsafe { fs::File::from_raw_fd(fd) };
    if output
        .write_all(&body)
        .and_then(|_| output.sync_all())
        .is_err()
    {
        // SAFETY: remove only the incomplete file just created by this call.
        unsafe {
            libc::unlinkat(folder.as_raw_fd(), dest.as_ptr(), 0);
        }
        return Err("写入中断，未导入服务".into());
    }
    aqb_runtime_core::publish_import(config, reading)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn internal_destinations_only() {
        assert!(address("https://www.doubao.com/").is_some());
        for key in [
            "file:///tmp/",
            "https://chatgpt.com/abc",
            "javascript:alert(1)",
            "http://localhost/",
        ] {
            assert!(address(key).is_none())
        }
    }
    #[test]
    fn reveal_stays_in_agents_and_rejects_aliases_and_reserved_ids() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let agents = dir.join("agents");
        fs::create_dir(&agents).unwrap();
        fs::write(agents.join("demo-2.json"), "{}").unwrap();
        fs::write(agents.join("codex.json"), "{}").unwrap();
        fs::write(dir.join("outside.json"), "{}").unwrap();
        symlink(dir.join("outside.json"), agents.join("link.json")).unwrap();
        assert_eq!(
            feed_file(dir, "demo-2"),
            Some(agents.join("demo-2.json").canonicalize().unwrap())
        );
        for id in [
            "",
            ".",
            "codex",
            "catalog",
            "demo-2.json",
            "../outside",
            "/outside",
            "link",
            "missing",
            "Abc",
            "demo/2",
            "demo\\2",
            "abc\0",
            "a.b",
        ] {
            assert!(feed_file(dir, id).is_none());
        }
        let nested = dir.join("nested");
        fs::create_dir(&nested).unwrap();
        symlink(&agents, nested.join("agents")).unwrap();
        assert!(feed_file(&nested, "demo-2").is_none());
    }
    #[test]
    fn offline_import_immediately_surfaces_just_the_new_feed() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("offline");
        fs::create_dir(&dir).unwrap();
        let cfg = dir.join("config.json");
        let settings = json!({"notifications":{"enabled":true},"providers":{"workbuddy":{"clientMode":"installed"}}}).to_string();
        fs::write(&cfg, &settings).unwrap();
        let sample = "2025-08-16T13:00:00.000Z";
        let previous = json!({"schema":1,"sampledAt":sample,"updatedAt":sample,"feedsCheckedAt":sample,"isOffline":true,
            "providers":[{"id":"codex","name":"Codex","status":"ok","sampledAt":sample,"cached":false,"metrics":[{"kind":"percent","label":"本周","remainingPercent":3}]}]});
        let cache = dir.join("last-snapshot.json");
        fs::write(&cache, previous.to_string()).unwrap();
        let source = temp.path().join("team-quota.json");
        let payload = json!({"schema":1,"name":"研发额度","updatedAt":chrono::Utc::now().to_rfc3339(),"metrics":[{"type":"points","label":"积分","remaining":7}]});
        fs::write(&source, payload.to_string()).unwrap();
        let out = import(&cfg, &source).unwrap();
        let mut live = previous.clone();
        live["isOffline"] = json!(true);
        live["errorMessage"] = json!("离线");
        assert!(services::merge_import(&mut live, &out["row"]));
        assert_eq!(live["providers"][1]["name"], "研发额度");
        assert_eq!(live["providers"][0], previous["providers"][0]);
        assert_eq!(live["errorMessage"], "离线");
        assert_eq!(live["isOffline"], true);
        let mut offline_first_open = json!({"isOffline":true});
        assert!(services::merge_import(&mut offline_first_open, &out["row"]));
        assert_eq!(offline_first_open["isOffline"], true);
        assert!(services::valid_snapshot(&offline_first_open));
        // There is no network refresh callback while offline. The import must
        // make a compatible reading available by itself.
        let cached: Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
        assert_eq!(cached["providers"][1]["id"], "team-quota");
        assert_eq!(cached["providers"][1]["name"], "研发额度");
        assert_eq!(cached["providers"][1]["balance"], 7.0);
        assert_eq!(cached["providers"][0], previous["providers"][0]);
        assert_eq!(cached["updatedAt"], sample);
        let mut unchanged = cached;
        unchanged["providers"].as_array_mut().unwrap().pop();
        assert_eq!(unchanged, previous);
        assert_eq!(fs::read_to_string(&cfg).unwrap(), settings);
        assert!(!dir.join("config.json.notify.flock").exists());
        assert!(!dir.join("widget-values.json").exists());
        let menu = super::super::settings::Settings {
            tab: 2,
            ..Default::default()
        }
        .scene(
            Theme::new(Style::Forest, false),
            &services::default_config(),
            &live,
            now(),
        );
        assert!(menu.targets.iter().any(|t| t.label == "研发额度 接入目录"));
        let mut page = Accounts::new("team-quota");
        page.notice("已导入额度快照", false);
        let scene = page.scene(
            Theme::new(Style::Forest, false),
            &services::default_config(),
            &live,
        );
        assert!(
            scene
                .targets
                .iter()
                .any(|t| t.label == "查看文件"
                    && t.action == Action::Reveal("feed:team-quota".into()))
        );
        assert!(format!("{:?}", scene.paint).contains("已导入额度快照"));
    }
    #[test]
    fn stale_or_disabled_imports_do_not_create_live_history() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        fs::write(
            &cfg,
            json!({"providers":{"paused":{"enabled":false}}}).to_string(),
        )
        .unwrap();
        let payload = |time: &str| {
            json!({"schema":1,"name":"Team","updatedAt":time,
            "metrics":[{"type":"percent","label":"周","remaining":25}]})
            .to_string()
        };
        let old = dir.path().join("old.json");
        fs::write(&old, payload("2020-02-01T00:00:00Z")).unwrap();
        let stale = import(&cfg, &old).unwrap();
        assert_eq!(stale["row"]["cached"], true);
        let off = dir.path().join("paused.json");
        fs::write(&off, payload(&chrono::Utc::now().to_rfc3339())).unwrap();
        let disabled = import(&cfg, &off).unwrap();
        assert_eq!(disabled["row"]["status"], "disabled");
        assert_eq!(disabled["row"]["metrics"], json!([]));
        assert!(!dir.path().join("history.json").exists());
        let cache = dir.path().join("last-snapshot.json");
        let saved = fs::read(&cache).unwrap();
        let mut delayed = stale["row"].clone();
        delayed["sampledAt"] = json!("2019-01-01T00:00:00Z");
        assert_eq!(
            services::save_feed_cache(dir.path(), &delayed).unwrap(),
            None
        );
        delayed["id"] = json!("codex");
        assert!(!services::merge_import(&mut Value::Null, &delayed));
        assert_eq!(fs::read(&cache).unwrap(), saved);
        fs::write(&cache, b"broken").unwrap();
        let recovery = dir.path().join("repair.json");
        fs::write(&recovery, payload("2020-02-01T00:00:00Z")).unwrap();
        assert!(jobs::warning(&import(&cfg, &recovery).unwrap()).is_some());
        assert_eq!(fs::read(&cache).unwrap(), b"broken");
    }
    #[test]
    fn import_never_follows_or_overwrites() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let to = temp.path().join("out");
        fs::create_dir(&to).unwrap();
        let cfg = to.join("config.json");
        fs::write(&cfg, "{}").unwrap();
        let good = temp.path().join("sample.json");
        let payload = json!({"schema":1,"name":"Sample","updatedAt":chrono::Utc::now().to_rfc3339(),"metrics":[{"type":"percent","label":"周","remaining":0}]});
        fs::write(&good, payload.to_string()).unwrap();
        assert!(import(&cfg, &good).is_ok());
        assert!(import(&cfg, &good).is_err());
        assert_eq!(
            fs::metadata(to.join("agents/sample.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let link = temp.path().join("alias.json");
        symlink(&good, &link).unwrap();
        assert!(import(&cfg, &link).is_err());
        symlink(&to, temp.path().join("agents")).unwrap();
        assert!(import(&temp.path().join("config.json"), &good).is_err());
    }
}
