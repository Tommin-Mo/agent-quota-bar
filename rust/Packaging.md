# AgentQuotaBar 原生 Rust 打包

macOS 14 及以上。主程序、后台采样和签到使用同一个 Rust 可执行文件。原生菜单栏应用的版本为 1.0.0，构建号 87，元数据在 [Info.plist](Resources/Info.plist)。生产标识为 `com.tommin.agentquotabar`。签名为本地 ad-hoc，未公证。

## 离线构建与测试

在仓库根目录运行。需要 Rust 工具链、Apple Command Line Tools 或 Xcode，以及已下载到本机 Cargo 缓存的锁定依赖。脚本始终启用 `--offline --locked`，不会下载或自动更新依赖。

```bash
rust/scripts/test.sh --offline --locked
rust/scripts/build_app.sh --qa --offline --locked
rust/scripts/build_app.sh --offline --locked
rust/scripts/install.sh --verify-only
rust/scripts/install.sh --dry-run
```

- 测试先用临时替身确认旧版签到入口只转发一次、进程号不变，再运行 Cargo workspace。没有 workspace 时按目录依次测试各子 crate 和主程序。
- 默认正式包位于 `dist/rust/AgentQuotaBar.app`。QA 包位于 `dist/rust/qa/AgentQuotaBar.app`。设置 `AQB_OUTPUT_DIR` 会直接指定放置应用包的目录。两种包需各用一个目录。构建时拒绝把安装目录作为输出。
- `CARGO_TARGET_DIR` 可指定编译缓存，默认在被 Git 忽略的 `dist/rust/target`。此目录里的中间产物可以通过重新编译生成，应用数据与它相互独立。
- 生产构建默认包含 [WidgetKit 扩展](../Sources/AgentQuotaWidget/AgentQuotaWidget.swift)。指定 `--without-widget` 可跳过 SwiftUI 扩展和 Swift 编译。菜单栏主程序由 Cargo 直接构建。图标和 SVG 许可声明保留，七个服务的矢量图已编进二进制。
- Trae、WorkBuddy 的本机客户端模式使用仅限这两个服务的客户端适配器。正式包把 `collector.js`、`trae-crypto.js` 和 `workbuddy-key` 下的 `main.js`、`package.json` 原样放入 `Contents/Resources/ClientCompatibility`。包内不含 Node、Electron、旧版 Swift 主程序或 ChromeSafeStorage。使用此模式需能执行 `/opt/homebrew/bin/node` 或 `/usr/local/bin/node`。仅能在交互式终端通过 nvm 找到 Node 时，后台可能无法使用。
- `--verify-only` 比对构建信息、架构、资源清单、适配器和签名。`--dry-run` 额外显示拟执行的步骤，均不验证本机账号、运行中的程序或安装权限。ad-hoc 签名能检验包完整性，发布时仍要确认构建目录和源码来源可信。
- Widget 仅有应用沙盒及单个快照文件的只读例外。主程序和后台采样写入 `~/Library/Application Support/AgentQuotaBar/widget-values.json`。构建时检查扩展签名，不保证 ad-hoc 签名的扩展在任意 Mac 上都能正常注册或读取共享文件。
- QA 使用 `com.tommin.agentquotabar.rustqa`，不带 Widget 和兼容入口。仅使用明确指定的隔离假数据目录启动，运行入口为 `dist/rust/qa/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar --preview "$FIXTURE_DIR"`。不要把真实用户目录、配置或密钥作为样本。QA 包不能通过安装脚本覆盖正式包。

## 隔离演练

```bash
rust/scripts/install.sh --rehearse
rust/scripts/install.sh --rehearse-rollback
rust/scripts/install.sh --rehearse --adopt-local-clients codex,trae,workbuddy
rust/scripts/install.sh --rehearse-rollback --adopt-local-clients codex,trae,workbuddy
```

两种模式都需要已打包的正式产物。演练用 build 75 的包信息、两条模拟任务和假数据校验备份、签名与文件一致性。迁移只模拟配置字段变化。第二种模式模拟换包后校验失败，退出前恢复标记为 75 的旧包、核对数据并再次验签。演练不启动应用或客户端，不触碰用户配置和系统后台任务。它无法证明旧应用正在运行时一定能顺利退出，也无法验证实际登录态。

## 升级后保留的状态

原有用量采样任务继续指向 `AgentQuotaBar --usage-sample`。原有签到任务在首次启动和成功迁移前仍可能调用 `Contents/Resources/checkin-background.sh`，正式包以 [两行兼容脚本](Resources/checkin-background.sh) 直接替换当前进程为 Rust 后台入口。脚本不读取凭据、不单独定时、不重试。启动后沿用原任务标签，任务冲突或系统权限问题会阻止对应任务更新。即使未使用 `--launch`，系统中已经启用的定时任务也可能按原计划运行。

原有账户、额度和签到状态保存在同一配置目录。首次启动会移除豆包的自动签到开关、起始日与授权版本，保留原有的独立签到日期和结果。该操作不影响豆包账户、额度历史或系统提醒。Trae 和 WorkBuddy 对已发起而未确认到账的领取保留当日预约，避免重复操作。默认安装不会开通本机客户端模式。用户可在「服务与账户」主动连接，或在升级前明确授权迁移。配置中的多账户选择与实际使用的凭据不一致时，重新选择并核对账户后再刷新。

## 明确授权后安装

`install.sh` 无参数仅打印用法。只在确认要替换当前安装时运行以下命令。它会在备份完成后请求正式 GUI 进程退出，覆盖应用并启动新版本。单独运行 `--install` 需要应用已退出，完成后保持关闭。

```bash
rust/scripts/install.sh --install --quit --launch
```

如果还获得了沿用本机客户端的明确授权，改用下面的命令。仅列出已授权的服务。列表只能含 `codex`、`trae`、`workbuddy`，不能重复。缺少有效快照、手动账号、明确退出本机接入或身份不一致时，迁移会整体停止。

```bash
rust/scripts/install.sh --install --quit --adopt-local-clients codex,trae,workbuddy --launch
```

1. 校验候选包及原应用的签名和身份。拒绝 QA、错误架构、自定义配置路径、符号链接目标、同名未知应用、降级覆盖和 root 安装。
2. 在 `~/Library/Application Support/AgentQuotaBar-Backups/` 的私有时间戳目录保存旧应用 `previous.zip`、`LaunchAgents/` 下两个已有的任务文件及 `data/` 下现有的 `config.json`、`history.json`、`usage.json`、`local-usage.json`、`last-snapshot.json`、`history/*.json`、`agents/*.json`。校验压缩包可解压、签名有效、数据逐字节一致。备份可能包含登录配置，不要上传或提交。不会复制外部会话日志、旧备份或第三方凭证目录。
3. 有整点签到任务时避开每小时的 58、59 和 00 分。仅在显式指定 `--quit` 时，通过 AppKit 请求匹配正式路径和标识的程序正常退出。若采样、签到仍在运行，或备份后数据发生变化，停止替换。安装器不卸载或重新加载任何任务。
4. 同一文件系统内换包并复核签名和数据。若指定迁移，安装器在启动图形界面前用新包执行一次 `--adopt-local-clients`，核对只有已授权服务的 `useLocalLogin` 或 `clientMode` 发生变化，其余配置、签到状态、历史和任务文件保持一致。
5. 仅 `--launch` 会请求系统打开新版。主程序随后按原标签接管任务。构建、迁移及启动命令成功仍需分别核对登录项、通知、读取权限、任务状态和实际额度。

## 回退

换包校验、迁移或可选启动命令失败时，安装器恢复旧应用。回滚不重写用户数据，已经成功保存的授权字段和新增用量仍然保留。断电、强制终止或启动命令返回后才发生的崩溃，无法保证自动恢复。

若需人工回退，请先退出应用并确认没有后台写入，保留最新配置及历史。将备份中的 `previous.zip` 解压到新目录，使用 `codesign --verify --deep --strict` 校验原包后再按授权替换。若已启动新版，先核对两个任务与备份中的 `ProgramArguments`。Swift 版签到入口是 `/bin/zsh` 和旧脚本，Rust 版是主程序和 `--checkin-background`。只换回旧包会留下不兼容的启动参数。旧版不识别 Rust 的 `checkin.claimDates`，有待确认的领取时先核对当天结果，避免重复。不要用旧配置或历史覆盖最新数据。
