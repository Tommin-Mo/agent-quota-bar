//! Route by process role before creating NSApplication or consulting user defaults.
use objc2::MainThreadMarker;
use objc2_foundation::{NSBundle, NSString};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::{env, fs};

pub const PRODUCT: &str = "com.tommin.agentquotabar";
const QA: &str = "com.tommin.agentquotabar.rustqa";
#[derive(Clone)]
pub struct Paths {
    pub home: PathBuf,
    pub config: PathBuf,
    pub preview: bool,
}
impl Paths {
    pub fn dir(&self) -> &Path {
        self.config.parent().expect("absolute configuration path")
    }
    fn regular() -> Result<Self, &'static str> {
        let home = env::home_dir()
            .filter(|p| p.is_absolute())
            .ok_or("主目录不可用")?;
        let config = env::var_os("AGENT_QUOTA_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config/agent-quota/config.json"));
        if !config.is_absolute() || config.file_name().is_none() {
            return Err("AGENT_QUOTA_CONFIG 需要绝对文件路径");
        }
        Ok(Self {
            config,
            home,
            preview: false,
        })
    }
    fn preview(path: &str) -> Result<Self, &'static str> {
        let dir = fs::canonicalize(path).map_err(|_| "找不到预览目录")?;
        let real = Paths::regular()?;
        let real_dir = real.home.join(".config/agent-quota");
        if dir.starts_with(real_dir.canonicalize().unwrap_or(real_dir))
            || dir.join("config.json") == real.config
        {
            return Err("预览需使用独立的脱敏副本");
        }
        for name in [
            "config.json",
            "history.json",
            "local-usage.json",
            "last-snapshot.json",
        ] {
            match dir.join(name).symlink_metadata() {
                Ok(m) if m.is_file() && m.len() <= 32 * 1024 * 1024 => (),
                Err(e) if name != "config.json" && e.kind() == std::io::ErrorKind::NotFound => (),
                _ => return Err("预览文件缺失、过大或不是普通文件"),
            }
        }
        Ok(Self {
            config: dir.join("config.json"),
            home: dir,
            preview: true,
        })
    }
    pub fn installed(&self) -> bool {
        !self.preview && aqb_system::owns_background_tasks(&self.home, &self.config)
    }
    pub fn read_preview(&self) -> Result<Value, String> {
        if !self.preview {
            return Err("需要隔离目录".into());
        }
        let config = aqb_services::read_config(&self.config)?;
        let file = self.dir().join("last-snapshot.json");
        let snapshot = match file.symlink_metadata() {
            Ok(m) if m.is_file() => aqb_services::read_config(&file).map_err(|_| "预览快照无效")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
            _ => return Err("预览快照不可读".into()),
        };
        Ok(serde_json::json!({"config":config,"snapshot":snapshot}))
    }
}
fn worker_result(r: Result<Value, String>) -> i32 {
    if r.is_ok() {
        0
    } else {
        eprintln!("后台任务未完成，请检查应用内状态");
        1
    }
}
pub fn run(mtm: MainThreadMarker) -> Result<i32, &'static str> {
    let mut args = env::args();
    let name = args.next().unwrap_or_default();
    let args: Vec<String> = args.filter(|a| !a.starts_with("-psn_")).collect();
    let flag = args.first().map_or("", String::as_str);
    let bundle = NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|id| id.to_string())
        .unwrap_or_default();
    if flag == "--render" && args.len() == 3 {
        let p = Paths::preview(&args[1])?;
        let out = Path::new(&args[2]);
        if !out.is_absolute() {
            return Err("预览输出目录需要绝对路径");
        }
        let parent = out
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .ok_or("输出目录的父目录不可用")?;
        let real = Paths::regular()?;
        let target = parent.join(out.file_name().ok_or("输出目录无效")?);
        if target.starts_with(real.home.join(".config/agent-quota"))
            || target.starts_with(p.dir())
            || out.symlink_metadata().is_ok_and(|m| !m.is_dir())
        {
            return Err("请选择独立的预览输出目录");
        }
        crate::qa::run(mtm, &p, out).map_err(|_| "预览输出失败，请选用空目录")?;
        return Ok(0);
    }
    if flag == "--preview" && args.len() == 2 {
        let p = Paths::preview(&args[1])?;
        p.read_preview().map_err(|_| "预览数据不可用")?;
        return crate::runtime::run(mtm, p);
    }
    let flavor = NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&NSString::from_str("AQBBuildFlavor"))
        .and_then(|v| v.downcast::<NSString>().ok())
        .map(|s| s.to_string());
    if flavor.as_deref() == Some("qa")
        || bundle == QA
        || (!bundle.is_empty() && (bundle != PRODUCT || flavor.as_deref() != Some("production")))
    {
        return Err("独立预览包只能使用 --preview 或 --render");
    }
    let p = Paths::regular()?;
    if bundle == PRODUCT && flavor.as_deref() == Some("production") {
        aqb_providers::enable_client_adapter(&p.home, p.installed());
    }
    let cli = |a: &[String]| Ok(aqb_cli::run(a, &p.config, &p.home));
    if args.is_empty()
        && Path::new(&name)
            .file_name()
            .is_some_and(|s| s == "agent-quota.1m")
    {
        return cli(&["swiftbar".into()]);
    }
    match flag {
        "--cli" => cli(&args[1..]),
        "--adopt-local-clients"
            if args.len() == 2 && bundle == PRODUCT && !aqb_system::gui_running() =>
        {
            aqb_services::adopt_legacy_clients(&p.config, &args[1])
                .map_err(|_| "本机账号不符合迁移条件，原配置已保留")?;
            println!("已沿用此前启用的本机账户，历史标识与签到状态保持不变");
            Ok(0)
        }
        "--server" | "--swiftbar" | "--help" => cli(&args),
        "--read-doubao-quota" if args.len() == 1 => {
            // The one-shot helper skips GUI startup. ScreenCaptureKit still needs
            // AppKit's WindowServer connection before enumerating live windows.
            let _app = objc2_app_kit::NSApplication::sharedApplication(mtm);
            println!("{}", aqb_local_mac::doubao_quota());
            Ok(0)
        }
        "--usage-sample" if args.len() == 1 => Ok(worker_result(aqb_runtime_core::usage_sample(
            &p.home, &p.config,
        ))),
        "--checkin-background" if args.len() == 1 => Ok(worker_result(
            aqb_runtime_core::checkin_background(&p.home, &p.config),
        )),
        "" if args.is_empty() && bundle == PRODUCT => {
            if aqb_system::gui_running() {
                return Ok(0);
            }
            let _gui_lock = if p.installed() {
                let Some(lock) = aqb_system::acquire_gui_lock(&p.home, &p.config)
                    .map_err(|_| "无法确认该配置是否正在使用")?
                else {
                    return Ok(0);
                };
                Some(lock)
            } else {
                return Err("未安装的应用请使用独立预览，不会接管在用配置");
            };
            crate::runtime::run(mtm, p)
        }
        "" => Err("请打开签名应用，或指定 --preview <目录>"),
        _ => Err("未知参数，请使用 --cli help"),
    }
}
