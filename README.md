# <img src="Resources/AppIcon.png" width="52" height="52" align="middle" alt=""> AgentQuotaBar

在 Mac 菜单栏看 AI 工具还剩多少额度、什么时候重置。点开日历，对照每天的消耗、余额和这台 Mac 上的 Token 用量。

**1.0.0 · build 87**　macOS 14+　·　Rust + AppKit　·　[从源码安装](#从源码安装)　·　[接入服务](#接入服务)　·　[用量历史](#用量历史)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/previews/quota-dark.png">
    <img src="docs/previews/quota-light.png" width="390" alt="额度概览。Codex 并列显示三个额度周期和重置倒计时，OpenCode 只显示一条周额度，下方是积分与余额。">
  </picture>
</p>

<p align="center"><sub>墨绿主题 · 截图由 build 87 使用离线示例数据生成，随 GitHub 明暗模式切换</sub></p>

## 从源码安装

需要 macOS 14 或更新版本、Apple 命令行开发工具和稳定版 Rust。默认同时构建 SwiftUI 桌面小组件。当前版本使用本机 ad-hoc 签名，未公证。

```bash
git clone https://github.com/Tommin-Mo/agent-quota-bar.git
cd agent-quota-bar
cargo fetch --locked --manifest-path rust/Cargo.toml
./scripts/build_app.sh
./scripts/install.sh --verify-only
```

构建产物在 `dist/rust/AgentQuotaBar.app`。以上命令不会更换已安装的应用。只需要菜单栏时，构建命令可改用 `./scripts/build_app.sh --without-widget`。

要安装或升级到 `/Applications/AgentQuotaBar.app`，在同一目录执行下面的命令。

```bash
./scripts/install.sh --from-dist
```

升级时，安装器会先备份和校验旧应用、配置、历史及任务文件，再请求旧进程退出、替换应用并启动。已有的后台任务会继续按设置运行。备份位于 `~/Library/Application Support/AgentQuotaBar-Backups/`。

<details>
<summary>从 Swift 版迁移</summary>

Rust 版沿用原配置目录。升级后先打开「设置 → 服务与账户」，检查正在使用的账户。需要复用 Codex、Trae 或 WorkBuddy 的本机登录时，按服务选择接入方式。

如果旧版已使用这些本机登录，也可以在安装时用 `./scripts/install.sh --from-dist --adopt-local-clients codex,trae,workbuddy` 替代上面的安装命令。列表只保留你同意接入的服务。详见[迁移、备份与回退](rust/Packaging.md)。

</details>

## 接入服务

点击菜单栏图标，再点齿轮进入 **设置 → 服务与账户**。先接入一个服务，刷新后检查读数和更新时间。同一页可以拖动排序、隐藏服务、添加或切换账户。

<details>
<summary>查看「服务与账户」界面</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/previews/services-dark.png">
  <img src="docs/previews/services-light.png" width="792" alt="服务与账户。每行从左到右依次为排序手柄、服务名称、连接状态、显示开关和账户入口。">
</picture>

</details>

| 服务 | 接入方式 | 可以查看 |
| --- | --- | --- |
| Codex | 本机 CLI 登录、指定登录文件或目录、访问令牌 | 5 小时、周、月等可用周期，重置时间与套餐 |
| Claude | Claude Code 授权令牌 | 短周期、周额度及独立模型额度 |
| OpenCode | Go 订阅 API Key 或 Zen 工作区 Cookie | 周期额度或工作区余额，本机用量与成本 |
| WorkBuddy | 本机客户端、访问令牌或 Cookie | 有效套餐的剩余积分 |
| Trae | 本机客户端或对应版本的访问令牌 | 套餐积分或各类请求余量 |
| 豆包工作 | 网页登录凭据，或授权读取可见的官方客户端窗口 | 可用额度、套餐和赠送分项 |
| DeepSeek | 开放平台 API Key | 账户余额、充值余额、赠金与币种 |

服务端提供一个周期时，概览只画一条进度条。提供多个周期时，每个周期分别显示剩余量和可用的重置倒计时。各服务的返回字段会随套餐而变化。

- **切换账户**会先查询目标账户。验证成功后才保存选择，失败时继续显示原账户。这只改变 AgentQuotaBar 监视的对象，不会改写 IDE 的登录文件。
- **隐藏服务**只影响显示，已接入的服务仍可能继续采样。豆包仅通过客户端读取时，隐藏会暂停读屏。
- **本机客户端模式**下，Trae 和 WorkBuddy 需要后台任务能找到 Node.js。使用手动凭据时可走 Rust 原生查询。应用不内置 Node.js 或 Electron。

还可以[导入其他服务的 JSON 额度快照](rust/providers/README.md#自定义服务导入)。详见[各服务的采集口径](rust/providers/README.md)和[账户切换逻辑](docs/cc-switch-feature-audit.md)。

## 用量历史

点额度概览里的日历图标，选一天看各服务的**当日消耗**和**末次剩余**。用「前一天」「后一天」逐日切换，点「回到今天」复位。点服务行可查截至所选日的七天明细，点明细外部或按 Esc 收起。

日历按自然月排列。底部五个色块从少到多，表示当天的相对用量。应用按最近 35 天的记录，分别给额度消耗比例和本机 Token 用量分档，取较高一档。当天既没检测到额度扣减，也没有本机 Token 用量时，日期留白。点选日期仍可查看余额和采样情况。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/previews/history-dark.png">
  <img src="docs/previews/history-light.png" width="912" alt="用量历史。左侧月历以五级色阶表示用量，右侧显示所选日期的当日消耗和末次剩余，下方是七天 Token 趋势与各工具的本机用量。">
</picture>

**为什么有消耗，却看不到 Token？** 额度来自服务端或客户端的读数。本机 Token 只统计这台 Mac 上可读取的 Codex 会话和 OpenCode 数据库。其他设备的使用可能让额度下降，但本机没有对应记录。缺少记录时留空。切换日期复用已有汇总，不会每点一天就重扫会话文件。

**为什么当日消耗加剩余不等于 100%？** 当日消耗从当天可对照的采样计算，周期可能几天前就已经开始。切换账户后，各账户先分别计算差值，同一周期的消耗以百分比累计，可能超过 100%。「末次剩余」取最后观测的账户。多个周期显示「最低值」时，指末次采样里剩余比例最低的周期。

**如何区分没有使用和没有数据？** 「未见消耗」表示可比较的读数没有下降。「仅余额」表示只有余额，缺少推算消耗的依据。跨日估算带有 `≈`，只能确认下限时带有 `≥`。离线时保留最后成功时间，实际扣费以服务账单为准。[历史统计细节](rust/data/README.md)

## 提醒与自动签到

- **通知与分级**可以调整警戒值、危险值和颜色。收不到提醒时，检查 macOS 通知权限和专注模式。
- **自动化**可以设置登录时启动、签到时间，以及 Trae 和 WorkBuddy 的自动签到。新配置默认开启这两个服务共用的签到开关。只想看额度时，请在接入账户前关闭。
- **豆包工作**保留额度查询、历史和可选的北京时间提醒。领取请在豆包官方客户端完成。升级后会移除旧的自动领取设置，保留已有的提醒选择。

菜单栏「最近使用」优先跟随可用的前台服务。这个版本的 ChatGPT 与 Codex 共用应用标识，前台识别无法区分同一应用里的不同页面。其他应用在前台时，保留已有选择，后续按有效额度消耗更新。想始终看到一个服务，可在「外观与菜单栏」选「固定」。

在「外观与菜单栏」可选墨绿、水墨账簿、靛蓝双环和赤陶四种主题，支持浅色、深色或跟随系统。「运行与关于」提供刷新间隔、代理设置、数据目录和连接诊断。

## 数据与隐私

默认数据目录为 `~/.config/agent-quota/`。**配置和安装备份可能包含明文凭据**，请保留私有权限。提交问题时，移除账户名、路径、凭据和真实用量，不要上传配置、备份或整份快照。

| 文件 | 保存内容 |
| --- | --- |
| `config.json` | 账户、偏好设置与签到状态 |
| `history.json`、`usage.json` | 每日额度记录及计量基线 |
| `local-usage.json` | 本机统计和增量读取断点 |
| `last-snapshot.json` | 最近一次额度快照 |

源会话被移除后，部分本机统计可能只剩归档。清理前请先备份。卸载时，先在「自动化」关闭登录时启动并退出应用。等后台任务结束后，用 `./scripts/uninstall.sh --app --dry-run` 预览范围。去掉 `--dry-run` 后会卸载应用及两项后台任务，保留配置与历史。`--purge` 会额外删除默认配置目录和已确认归属的小组件数据，独立安装备份仍会保留。

## 命令行与开发

菜单栏、窗口、命令行、历史统计和后台调度使用同一个 Rust 可执行文件。桌面小组件使用 WidgetKit，浏览器扩展读取本机回环地址上的精简快照。

```bash
./scripts/quota help
./scripts/quota snapshot --only=codex --pretty
./scripts/quota history
```

`snapshot` 会请求服务端。检查每个服务的 `status` 与 `sampledAt`，进程成功退出并不代表每个账户都已连接。

完整测试需要 Node.js、Swift 工具链及已下载的 Cargo 依赖。在仓库根目录执行 `./scripts/test.sh --offline --locked`。测试使用隔离数据。实机测试环境、物理内存和窗口响应时间见[发布核验](docs/RUST_RELEASE.md)。

[CLI 命令](docs/CLI.md) · [浏览器扩展](browser-extension/README.md) · [SwiftBar 与 xbar](rust/cli/README.md#swiftbar-与-xbar) · [小组件](Sources/AgentQuotaWidget/AgentQuotaWidget.swift) · [界面规范](docs/UI_GUIDELINES.md) · [窗口测试](rust/tests-mac/README.md)
