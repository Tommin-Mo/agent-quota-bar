# AgentQuotaBar

在 macOS 菜单栏查看 Agent 的剩余额度、周期重置、积分和余额。点击图标打开额度概览，点日历查看当天消耗和最近一周的本机 Token。

**1.0.0 · build 81**　macOS 14+ · Rust + AppKit · 本机 ad-hoc 签名，未公证

## 构建和安装

安装 Apple 命令行开发工具和 Rust 稳定版。首次构建先获取锁定依赖。构建、测试和安装脚本在仓库根目录运行。

```bash
cargo fetch --locked --manifest-path rust/Cargo.toml
./scripts/test.sh --offline --locked
./scripts/build_app.sh
./scripts/install.sh --verify-only
./scripts/install.sh --dry-run
```

测试还需要 Node.js，默认桌面小组件需要 Swift 工具链。正式包位于 `dist/rust/AgentQuotaBar.app`。仅构建菜单栏应用可加 `--without-widget`。

确认目标为 `/Applications/AgentQuotaBar.app` 后，运行 `./scripts/install.sh --from-dist`。安装器会先备份当前应用、配置、历史和任务文件，退出旧进程后再换包、验签、复核数据并启动。备份存放在 `~/Library/Application Support/AgentQuotaBar-Backups/`，其中可能包含账户凭据，请勿分享。

旧版依赖 Codex、Trae 或 WorkBuddy 本机登录时，可在明确同意后按需迁移。例如 `./scripts/install.sh --from-dist --adopt-local-clients codex,trae,workbuddy`。只填写需要的服务。详情见[打包、迁移和回退](rust/Packaging.md)。

## 接入服务

在 **设置 → 服务与账户** 拖动排序、管理显示和账户。隐藏服务仅影响展示。连接异常时查看对应账户的状态。未接入的内置服务仍保留配置入口。

| 服务 | 可用来源 | 可核对的读数 |
| --- | --- | --- |
| Codex | 本机 CLI 登录、指定登录文件或目录、手动令牌 | 实际返回的周期、重置时间、套餐 |
| Claude | 手动 OAuth 访问令牌 | 周期与模型额度 |
| OpenCode | Go 订阅或 Zen 工作区，另可读取本机数据库 | 周期或余额，本机用量和成本 |
| WorkBuddy | 明确启用的本机客户端或手动凭据 | 有效套餐剩余积分 |
| Trae | 明确启用的本机客户端或手动凭据 | 积分或请求次数 |
| 豆包工作 | 已配置的网页登录凭据，或授权读取可见的客户端窗口 | 可用额度、套餐和赠送 |
| DeepSeek | API Key | 币种、余额、充值与赠送 |

还可通过[本地文件](rust/providers/README.md#自定义服务导入)接入其他服务。不会自动从浏览器提取登录信息。Trae、WorkBuddy 的本机模式保留原来的客户端兼容适配器，需要可供后台运行的 Node.js。也可选择手动模式。[采集口径和边界](rust/providers/README.md)

### 切换账户

多账户服务可从额度行或账户列表切换。先读取目标账户额度，验证成功且选择仍有效才保存。切换失败保留原账户。打开列表时定位到正在使用的账户，新增后定位到新卡片。重名账户按列表顺序编号，建议给常用账户起不同的名字。若要移除正在使用的账户且还有其他账户，先选好接替者。相同 Codex 登录文件无法重复添加。此操作只改变 AgentQuotaBar 监视的账户，不改写 IDE 的登录文件，也不代替 OAuth 登录。[切换逻辑及参考实现](docs/cc-switch-feature-audit.md)

### 读懂用量历史

- 按自然月排日历。旧版的 35 日滚动数据窗口仍用于归档与读取，月历不会凑满 35 格。空白日、确认无消耗、只有额度或只有本机用量分别处理。
- 同一行看当天消耗与最后剩余。单击服务查看近七天明细。首笔读数建立基线，重置、充值、换账户、币种变化和缺测都影响差分，实际账单以服务端为准。
- 本机 Token 只来自当前 Mac 可读取的 Codex 会话和 OpenCode 数据库。不会由余额变化推算 Token。日历优先用已有摘要，日期切换直接查内存，源文件核对在后台执行。
- 缓存保留最后成功时间。网络故障、身份变化及重复样本不会作为新的当天消耗入账。[历史数据测试](rust/data/README.md)

### 设置和自动化

- **外观与菜单栏** 支持墨绿、水墨账簿、靛蓝双环和赤陶，分别适配浅色、深色和跟随系统。
- **通知与分级** 管理低额度提醒、阈值和颜色。通知送达还受系统授权、专注模式等设置影响。
- **自动化** 管理登录项、Trae 与 WorkBuddy 的签到，以及单独授权的豆包工作自动签到。豆包按北京时间运行。提醒和领取是独立选项，活动接口可能拒绝请求。已预约但结果未确认时，当天不再发起领取。
- **运行与关于** 提供刷新间隔、代理、数据位置和诊断。主程序与后台辅助任务共用同一份配置。勿同时运行多个版本。

## 文件与集成

配置和统计默认在 `~/.config/agent-quota/`。`config.json` 可能含明文凭据，保留私有权限。`history.json` 保存每日额度，`usage.json` 存放当日计量基线，`local-usage.json` 保存本机统计与断点，`last-snapshot.json` 提供上次读数。清空缓存可能使旧来源无法恢复，请在变更前单独备份。

| 入口 | 用途 |
| --- | --- |
| [命令行](docs/CLI.md) | `./scripts/quota help`，调用同一 Rust 程序 |
| [浏览器扩展](browser-extension/README.md) | 只读取本机回环地址发布的精简快照 |
| [SwiftBar 和 xbar](rust/cli/README.md) | `scripts/agent-quota.swiftbar.js` 保留旧插件入口 |
| [WidgetKit](Sources/AgentQuotaWidget/AgentQuotaWidget.swift) | SwiftUI 小组件读取主程序生成的精简展示数据 |
| [界面规范](docs/UI_GUIDELINES.md) | 额度、历史、设置、交互与主题 |
| [发布验证](docs/RUST_RELEASE.md) | 架构、验证步骤、性能口径与限制 |

菜单栏、窗口和原生绘制在 `rust/src/`。配置、账户、通知与调度在 `rust/services/`。采集、历史与提交分别位于 `rust/providers/`、`rust/data/`、`rust/runtime-core/`。平台集成在 `rust/system/` 和 `rust/local-mac/`。系统诊断与窗口测试详见[专用测试工具](rust/tests-mac/README.md)。

旧 Swift 主程序保留用于行为对照。`./scripts/build_app.sh --legacy` 和 `./scripts/test.sh --legacy` 只构建或测试旧入口。旧说明可用 `git show 040f31d:README.md` 查看。回退需同时核对后台任务的启动参数和当日签到记录。

## 卸载

先在自动化页关闭登录时启动，再退出应用。用 `./scripts/uninstall.sh --dry-run` 查看会移除的后台任务。加 `--app` 一并卸载应用，默认保留配置和历史。`--purge` 会删除数据目录，请先另行确认备份。
