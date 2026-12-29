# aqb-system

只适用于 macOS 14+ 的 AppKit 主程序和随包任务。不会在载入库时注册任何启动项或申请权限。路径参数 home 为用户主目录，config_path 为配置文件全路径。除 init_notifications 和轻量查询以外，所有阻塞操作放在工作线程，调用后切回主线程更新界面。

## 通知与登录项

- `init_notifications() -> Result<(),String>` 由打包应用在主线程启动时调用一次。仅设置通知代理，前台显示横幅和声音。只有用户点击豆包专属提醒时才请求打开官方客户端。
- `notification_status()` 和 `request_notifications()` 返回 Result<Value,String>，对象为 `{enabled:bool,status:string,statusText:string,presentation:string}`。status 可为 notDetermined、denied、authorized、provisional、ephemeral、unknown。前者只查询，后者仅在用户操作时允许弹授权框。
- `send_notification(title:&str,body:&str) -> Result<(),String>` 成功表示系统接收投递请求。此时才调用服务层 mark_notified，不能以此声称用户看到了通知。
- `set_doubao_reminder(hour:Option<u8>) -> Result<(),String>` 只管理北京时间 0–23 点的重复提醒，传 None 只取消该提醒。`doubao_reminder()->Result<Option<u8>,String>`。此功能与自动领取相互独立，不能更改签到结果。
- `login_status()->Value`、`set_login(enabled:bool)->Result<Value,String>` 通过 ServiceManagement 的 SMAppService.mainAppService 查询和设置。对象为 `{enabled:bool,requiresApproval:bool,status:string,statusText:string}`，状态 notRegistered、enabled、requiresApproval、notFound、unknown。需要签名并安装在应用程序目录。若需系统批准，显示实际状态。

## 后台任务

- `owns_background_tasks(home:&Path,config_path:&Path)->bool` 限定正式安装包、正式标识和默认配置。单独检查 `AQBRuntime=rust`、`AQBBuildFlavor=production`、包标识和路径。即使正式包以 `--preview` 或 `--render` 启动，或环境覆写了配置路径，也禁止启动任务、登录项变更和系统通知操作。
- `gui_running()->bool` 仅识别安装目录内已完成启动的界面，兼容旧 Swift 实例。正式版用 `acquire_gui_lock(home,config_path)?` 持有返回的文件直到 AppKit 退出。后台采样用 `acquire_usage_lock(home,config_path)?` 持有文件直到写入完成。返回 None 表示该实例无需启动。已开始采样时仍允许打开界面，首个刷新有可能与该次采样重叠。签到任务使用服务层单独的文件锁。
- `install_agents(home,config_path)`、`uninstall_agents(home,config_path)` 返回 Result<Value,String>，成功对象为 `{usage:string,checkin:string}`，状态 installed、unchanged、removed、absent。保留既有 com.agentquota.usage 与 com.agentquota.checkin 两个不同职责的标签。每 300 秒采样、整点检查签到。任务直接调用当前签名二进制。仅在安装路径匹配时允许写入启动目录。
- 采样和签到独立处理。任一任务异常时返回带任务名称的错误，另一个仍可更新。原签到任务指向旧脚本时迁移到 Rust 入口，失败后恢复旧任务。执行签到时暂缓变更该任务，避免打断领取。

## 诊断

- `inspect_install(home,config_path)->Value` 返回 `{summary,appPath,duplicateApps:[路径],configPath,backupPath,collectorPath,versions:[{name,version}]}`。duplicateApps 排除当前应用，collectorPath 指向原生二进制。仅用户显式诊断时执行受限 CLI --version。包含路径的结果只供本机显示。
- `probe_endpoints()->Value` 仅用户主动测速时调用。按固定顺序返回数组 `[{id,name,url,milliseconds:number|null,statusCode:number|null,reachable:bool,error:string|null}]`。固定官网地址只发送 HEAD，不携带账号凭证，不跟随跳转。401 和 403 代表网络可达，不说明账号授权有效。

## 隔离测试

在此目录执行 `MACOSX_DEPLOYMENT_TARGET=14.0 cargo test --offline`。测试使用临时目录、模拟任务管理器、模拟 HTTP 响应、内存内提醒内容和框架类型检查。不得把编译通过当作通知送达、登录项已生效、系统任务已注册或外网可达的证据。真实系统注册和实际投递需在用户授权的安装包内另行验证。
