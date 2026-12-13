# AgentQuotaBar 交接与体检背景

本文只记录可核对的事实、路径、当前状态、已完成变更和已知问题，不包含优先级判断或产品建议。

## 1. 项目标识

| 项 | 值 |
|---|---|
| 仓库 | `https://github.com/Tommin-Mo/agent-quota-bar` |
| 本机路径 | `/Users/tommin/Documents/DSH/agent-quota-bar` |
| 分支 | `main` |
| 远端状态 | `main...origin/main`，已同步 |
| 最新提交 | `0fcbabf Fix review findings in history token stats and layout` |
| 工作区 | 干净，无未提交文件 |
| 版本 | `0.9.4`，build `37`（`scripts/build_app.sh` 中的 `VERSION` / `BUILD`） |
| 安装位置 | `/Applications/AgentQuotaBar.app` |
| 架构 | arm64，AppKit executable，ad-hoc 签名，无 TeamIdentifier |
| 运行进程 | `AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar` 当前运行中 |

## 2. 技术栈与构建

- Swift 6.4.2 / Swift Package，`swift-tools-version: 5.9`，最低 macOS 14。
- 两个 Swift executable target：
  - `AgentQuotaBar`：AppKit 菜单栏应用；
  - `ChromeSafeStorage`：Chrome Cookie 解密辅助。
- collector：Node.js `collector/collector.js`，无 npm 依赖，用系统 `curl` 发请求。
- 安装为手工组装的 `.app`，不是 Xcode 工程，也不是 notarized 分发。
- 构建/安装：

```bash
./scripts/build_app.sh
./scripts/install.sh
```

- 测试：

```bash
./scripts/test.sh
```

测试脚本会：
- release 构建；
- `node --check` collector / quota CLI / quota server；
- `node --test tests/*.test.js`；
- 编译 `tests/regression/main.swift`；
- 在 `sandbox-exec` 下运行 Swift 回归；
- 使用 `CFFIXED_USER_HOME` 隔离真实 `$HOME`。

本机最近一次结果：

```text
TEST:0
348 PASS
0 FAIL
all checks passed
```

## 3. 当前运行态

配置文件：`~/.config/agent-quota/config.json`（当前权限 600）。

当前值：

```json
{
  "designTheme": "glass",
  "menuBarMode": "auto",
  "lastActiveProvider": "codex",
  "hiddenProviders": ["claude"],
  "refreshSeconds": 60,
  "providerOrder": ["opencode", "codex", "workbuddy", "trae", "doubao", "deepseek"]
}
```

当前快照 `~/.config/agent-quota/last-snapshot.json` 中的 provider：

```text
doubao      ok
claude      unconfigured
codex       ok, plan=pro
deepseek    ok
opencode    ok
trae        ok
workbuddy   ok
```

注意：`hiddenProviders` 和 `providerOrder` 是用户本机状态，不代表代码默认值；Claude 当前因无本机登录态而 `unconfigured`。

## 4. 架构

```
AgentQuotaBar (AppKit)
  ├─ NSStatusItem / NSPanel / 设置窗口 / 历史窗口
  ├─ QuotaService + RefreshScheduler
  ├─ ConfigStore / HistoryStore / AccountStore / CheckinService
  ├─ Theme / ThemedSurfaceView / ThemedLabel
  └─ exec collector.js ──JSON──▶ QuotaSnapshot
                                └─ ProviderStatus / QuotaMetric

LaunchAgents:
  com.agentquota.usage   每 300 秒采样 DeepSeek/Trae/WorkBuddy
  com.agentquota.checkin 自动签到 Trae / WorkBuddy
```

数据流：
- collector 逐 provider 抓取，输出统一 JSON；
- `QuotaService` 合并缓存、保留失败 provider 的旧值；
- `HistoryStore` 每个 provider 每天一条，保留 35 天；
- App 刷新与后台 LaunchAgent 共用同一份配置目录；
- 浏览器扩展和 WidgetKit 复用快照/JSON。

## 5. 主要文件

| 文件 | 职责 |
|---|---|
| `Sources/AgentQuotaBar/AppDelegate.swift` | 应用启动、状态栏、面板定位、主题刷新、调试截图钩子 |
| `Sources/AgentQuotaBar/QuotaService.swift` | collector 子进程、快照合并、缓存、错误状态 |
| `Sources/AgentQuotaBar/RefreshScheduler.swift` | 单串行刷新调度、provider due 时间、全量/单家刷新 |
| `Sources/AgentQuotaBar/Models.swift` | `QuotaSnapshot` / `ProviderStatus` / `QuotaMetric` / 历史记录模型 |
| `Sources/AgentQuotaBar/ProviderDescriptor.swift` | 内置 provider 注册与本地 provider 动态注册 |
| `Sources/AgentQuotaBar/ProviderPresentation.swift` | 主指标、显示值、套餐名、副标题、风险判断 |
| `Sources/AgentQuotaBar/PopoverViewController.swift` | 额度面板、服务行、展开详情、Pace、历史入口 |
| `Sources/AgentQuotaBar/HistoryWindowController.swift` | 历史窗口、月历、当日详情、Token 拆分、异步加载 |
| `Sources/AgentQuotaBar/LocalUsageStore.swift` | Codex/OpenCode 本地 Token/成本索引 |
| `Sources/AgentQuotaBar/SettingsWindowController.swift` | 6 页设置、分组导航、服务/账户、备份/诊断 |
| `Sources/AgentQuotaBar/ConfigStore.swift` | 配置读写、合并、损坏备份、原子写 |
| `Sources/AgentQuotaBar/HistoryStore.swift` | 历史读写、每日基线、35 天保留 |
| `Sources/AgentQuotaBar/FileWriteLock.swift` | 文件锁、临时文件、`F_FULLFSYNC`、rename |
| `Sources/AgentQuotaBar/FileBackup.swift` | 写入前节流备份，保留 20 份 |
| `Sources/AgentQuotaBar/DiagnosticsService.swift` | 端点 HEAD 测速、安装/CLI 版本检查 |
| `collector/collector.js` | Codex/Claude/DeepSeek/OpenCode/Trae/WorkBuddy/豆包 adapter |
| `scripts/quota` | CLI 查询、cost/history/accounts |
| `tests/regression/main.swift` | Swift 回归测试 |
| `tests/*.test.js` | collector/quota Node 测试 |

## 6. Provider 与数据源

内置 7 个 provider：

```text
codex
claude
opencode
deepseek
workbuddy
trae
doubao
```

| Provider | 数据来源 | 账号/凭据 |
|---|---|---|
| Codex | `~/.codex/auth.json` → `chatgpt.com/backend-api/wham/usage` | OAuth |
| Claude | macOS Keychain `Claude Code-credentials` → `~/.claude/.credentials.json` → 手动 token | OAuth/manual |
| OpenCode | Console cookie 或 Go API key；本地 `~/.local/share/opencode/opencode.db` 成本 | cookie/API key |
| DeepSeek | 官方余额接口 | API key |
| Trae | 本机登录态 → entitlement API | 本机 |
| WorkBuddy | 本机安全存储 → billing API | 本机 |
| 豆包 | Cookie 或客户端侧栏 OCR | Cookie/OCR |

本地外接 provider：`~/.config/agent-quota/agents/*.json`，可选同名 SVG。

## 7. 本轮之前的关键变更（按提交）

| 提交 | 内容 |
|---|---|
| `0fcbabf` | 审查修复：Codex 模型名读取层级、OpenCode 缓存 TTL、Token 拆分口径、日历压缩、批量 generation、主题颜色 |
| `19ad600` | 日历格子移除 Token 数字，Token 只在详情/tooltip |
| `f533650` | 历史窗口重排；Codex token 按事件本地日期归桶；索引缓存 |
| `ea11c89` | 设置页恢复分组并逐页调整 |
| `8fe52e2` | 历史日历加入 Token；设置壳改为单“设置”分组 |
| `20c4442` | Claude provider、本地 Token 统计、备份、端点/安装诊断 |
| `b77cf72` | CC Switch 源码审查文档 |
| `b50a7e5` | Pace、零用量重置隐藏、Credits/重置券 |
| `f30baa4` | Codex 套餐映射（Pro 100/200/500） |
| `59fce07` | 每次打开面板强制刷新 |
| `1bb7fbf` | Codex 历史基线不再整天为 0 |

## 8. 当前历史窗口行为

- 窗口固定打开尺寸 `840 × 506`，内容视图有 resizable 样式。
- 头部：标题、范围下拉、本月使用/连续使用。
- 日历：日期格只显示日期，不显示 Token；格内背景按额度消耗等级。
- 日期 tooltip：额度明细 + 本地 Token/成本。
- 右侧详情：当天服务行；零消耗服务折叠；本地 Token 区：
  - 总量；
  - 输入（其中缓存）；
  - 输出；
  - 其他（`total_tokens` 大于输入+输出的事件）。
- Token 索引：
  - 读取 `~/.codex/sessions/**/*.jsonl`，按每个 `token_count` 事件的 `timestamp` 本地日归桶；
  - 使用 `last_token_usage`；
  - 文件流式读取，1 MiB chunk，`memchr` 找换行；
  - 首次构建全量索引约 2.7–3.3 秒（本机 4.2–4.4 GB、37–43 个文件）；
  - 索引内存缓存 300 秒；
  - OpenCode 查询 `session_v2`，正常结果缓存 300 秒，空结果缓存 60 秒。
- 打开历史时截图钩子默认延迟 1.5 秒；可用 `AQB_HISTORY_SNAPSHOT_DELAY` 覆盖（本轮新增，仅调试）。

## 9. 当前设置窗口行为

- 6 页，4 个侧栏分组：界面（通用/菜单栏）、提醒（低额度通知）、服务（服务与账户/接入与签到）、应用（运行与关于）。
- 窗口 `1040 × 700`。
- 通用：主题、明暗、额度颜色、阈值。
- 菜单栏：显示方式、图标大小、服务顺序。
- 低额度通知：通知、权限、各服务提醒线。
- 服务与账户：7 个 provider 行、显示开关、账户管理、配置入口。
- 接入与签到：浏览器 Cookie 开关、本机配置文件、自动签到。
- 运行与关于：刷新/代理/自启动、配置文件、自动备份、端点测速、安装诊断、说明。
- 设置写入：
  - `FileWriteLock` 原子写；
  - `FileBackup` 每小时最多一次，20 份；
  - 损坏配置先备份为 `*.corrupt-*`。

## 10. 已修复的审查发现

以下由 3 个隔离子审查员和后续人工核对确认：

1. **Codex 模型名读取层级**
   - 旧代码检查顶层 `type == "thread_settings_applied"`；
   - 真实 Codex 事件为 `event_msg` → `payload.type == "thread_settings_applied"`；
   - 已改为 payload 层检查；测试夹具同步改为真实结构。

2. **OpenCode 永久缓存**
   - 旧实现 `openCodeCache` 无 TTL，空结果永久缓存；
   - 已改为正常 300 秒、空结果 60 秒，并在 `invalidate()` 清理 TTL。

3. **Token 拆分口径**
   - 旧详情把输入/输出/缓存并列为可相加项；
   - 现在显示 `输入（缓存） · 输出 · 其他`，缓存明确为输入子集，其他为 total 未被前两项覆盖的部分。

4. **历史异步批次**
   - `loadLocalUsage` 增加 generation 校验，旧批次结果不会写回新月份/新范围。
   - `loadUsage` 增加 generation 和 selectedDay 校验；加载占位在 breakdown 创建后启动。

5. **日历溢出**
   - 网格行距 42→34、格高 37→30、图例两行→一行；
   - 6 行月份在计算的卡片高度内。

6. **主题颜色丢失**
   - breakdown 的 `ThemedLabel` 使用 `applyRole(Theme.secondary)`，不再只设一次 `textColor`。

7. **回归断言**
   - 日期格断言从“含有数字”改为“只能有一个非空数字标签”。

## 10.5 用户多次提出、经过多轮返工的事项

以下只记录会话中反复出现的要求、实际改动轮次和当前落地状态。

| 事项 | 用户反复提出的内容 | 多轮处理过程 | 当前状态 |
|---|---|---|---|
| 设置页分组与信息架构 | 设置项目分散、分组不清、页面滚动；要求按组展示，并参考 CC Switch | 从 5 页压到 4 页，又改为单一「设置」分组，再恢复 4 个分组；当前为 6 页 / 4 组、1040×700 | 当前代码为 6 页 / 4 组；CC Switch 的「通用 / 应用配置 / 本地路由 / 网络 / 数据 / 关于」原样结构、额度显示剩余/已用、界面密度、界面缩放未实现 |
| 历史日历中的 Token | 先要求 Token/成本在日历里可见；出现“日历只有日期、没有 Token”后连续排查 | 依次修正：只扫当天目录、夹具缺 timestamp、全文件读取、刷新后旧 cell 引用、31 个异步请求、截图早于索引完成；之后用户明确要求日期下不要出现用量数字 | 日历格子只显示日期；Token/成本移到选中日期详情和 tooltip；输入/输出/缓存在详情中拆分 |
| 历史日历拥挤 | 日期数字下方叠加 Token 后格子拥挤；要求去掉 | 删除每格 `tokenLabel`，日期居中；随后将网格行距 42→34、格高 37→30、图例两行→一行 | 日期格仅有日期；当前 12 月截图为 5 行月份；6 行月份按约束计算可放下，但没有单独截图验收 |
| CC Switch 参照 | 多次要求设计/设置结构参考 `farion1231/cc-switch` | 新增 `docs/cc-switch-feature-audit.md`；设置壳、分组、标题、卡片结构多轮调整 | 部分结构已参考；原样功能集合未完整复刻 |
| 主题字体 | 墨绿用霞鹜文楷、液态玻璃用 SF Rounded、Claude 用宋体/Georgia 等要求反复调整 | `Theme.swift` 中 `headingFont` / `providerFont` / `bodyFont` / `metadataFont` 按主题分支；历史窗口也按主题取字体 | 当前代码：墨绿 `LXGWWenKai-*`，玻璃 rounded system，Claude 标题 `Songti SC Bold`、正文 `Georgia`；三套主题仍分别维护 |

### 历史 Token 问题的多轮返工记录

1. 旧扫描只读 `YYYY/MM/DD` 目录，Codex rollout 跨午夜时漏掉后续日期。
2. 旧夹具没有 `timestamp`，新扫描器要求按事件时间归日，测试先失败。
3. `Data(contentsOf:)` 整文件读取改为流式行读取。
4. 刷新会替换 `HistoryDayCell`，异步结果写回旧 cell，界面不更新。
5. 日历为每天各发一个异步请求，串行队列完成顺序导致截图时仍为空。
6. 改为后台一次构建整月摘要，主线程一次性回填。
7. 调试截图固定 1.5 秒，早于首次索引约 3 秒完成；新增 `AQB_HISTORY_SNAPSHOT_DELAY` 后才看到真实结果。
8. 用户随后要求移除日期下的 Token 数字，最终只保留日期。

### 审查后返工记录

- `0fcbabf` 修复了 7 项审查发现：模型名层级、OpenCode 缓存 TTL、Token 拆分口径、异步批次 generation、日历溢出、主题颜色 role、日期格断言。
- 审查员还报告：超长单行 chunk 重复扫描、OpenCode 仅 `session_v2`、`invalidate()` 无生产调用方、Claude 未端到端验证、测速/诊断未点击验收。

## 10.6 更早的菜单栏自动切换返工

菜单栏“自动切换”在会话中经历过多轮实现，以下是按时间整理的事实。

| 时间 | 当时实现/描述 | 证据 |
|---|---|---|
| 2026-10-20 | 自动模式按“谁的数值刚发生变化”切换，10 秒冷却 | 会话中 README/实现说明 |
| 2026-11-12 | 改为“只根据真实使用切换”：百分比 used 上升、积分 consumed 增加、DeepSeek 余额下降 | 会话中 README 修改记录 |
| 2026-11-16 | 加入前台 App 优先、OpenCode 本地 session，设置项出现“自动切换（最近使用）” | 会话中 ProviderActivity/README 记录 |
| 2026-11-25 | 审查记录提到“额度优先”和“最近使用”两套选择逻辑；菜单栏没有解释“为什么是这家”；本机 OpenCode App 启动即退出，未实际双向切换验证 | 会话 seq 21591 |
| 2026-12-03 | tooltip 增加“为什么是它：前台 App / 本地会话 / 额度变化 / 系统选择” | 会话 seq 22285 |
| 当前 | `menuBarMode=auto`，设置页标签为“最近使用”；`auto` 分支只由 `detectUsage` 的额度变化触发，前台 App/本地 session 只在 `activeProviderID` 为空或服务消失时作为兜底 | `AppDelegate.swift` `updateActiveProvider`、`SettingsWindowController.swift` mode 标签 |

当前代码中与菜单栏切换直接相关的条件：

- `switchCooldown = 2` 秒；
- `detectUsage` 比较每个 provider 的 percent、consumed、balance；
- 同一轮多个 provider 变化时，只保留一个 `pendingUsage`，按时间/幅度选一个；
- `auto` 模式下，前台 App 激活和 OpenCode 本地 session 不是独立触发条件；
- 当前注释明确写明：`Only real quota deltas switch the menu bar. Foreground activation and local session files are not independent triggers.`；
- 当前 `activeProviderID` 已存在且服务仍在时，不会因为前台 App 切换而重新选择；
- 隐藏 (`hiddenProviders`) 或 disabled 的服务不会进入 `visibleSnapshot`；
- 固定模式 (`fixed`) 不参与自动切换；`merged` 显示最紧张服务；
- 当前运行配置为 `menuBarMode=auto`、`lastActiveProvider=codex`。

会话中出现过的相关用户症状描述：

- “用了 OpenCode 不切换”；
- “额度消耗了菜单栏没有切换”；
- “菜单栏没有解释为什么是这家”。

当前 README 第 19 行写的是“依据额度实际消耗和 OpenCode 会话活动切换”；当前 `AppDelegate.swift` 的 auto 分支只把额度变化作为独立触发，OpenCode 本地会话只作为初始/兜底信号。代码与 README 在这一点的描述不一致。

### 其他更早的反复项

- **服务显示/隐藏与历史**：隐藏服务只影响菜单栏和面板，历史仍保留该服务；此行为在 README 与历史窗口说明中单独写明。
- **面板排序**：服务行支持上下拖动排序，顺序写入 `providerOrder`；`resetOrder` 恢复默认。
- **Codex 套餐名**：多次补充 Pro 100/200/500、Business、Enterprise 映射；当前 `ProviderPresentation` 和测试覆盖这些标签。
- **豆包签到**：曾实现并接入面板/后台签到，后续从产品中移除；当前代码不再请求豆包签到接口。
- **设置页主题重建**：2026-11-12 的审查记录报告过未保存的代理/阈值/菜单栏设置在主题切换时被 `loadValues()` 重置；当前设置页仍使用 `rebuildForTheme()` → `loadValues()` 路径，本轮未重新做该场景的交互回归。

## 11. 已知问题与限制（事实）


1. **Claude 未端到端验证**
   - 本机没有 Claude Code 凭据；
   - collector 返回 `unconfigured`；
   - 手动 token 字段、Keychain/文件读取代码已存在，但没有真实 API 成功样本。

2. **端点测速/安装诊断未做点击级验收**
   - `DiagnosticsService` 已实现；
   - 设置页有“测速/检查”按钮；
   - 当前回归没有触发按钮并校验网络/进程结果。

3. **OpenCode 本地统计依赖 `session_v2`**
   - 当前本机 `session_v2` 行数为 0；
   - 未实现旧 schema/JSON 布局兜底；
   - `time_created` 归属会话开始日，跨午夜会话会计入开始日。

4. **Codex Token 索引不落盘**
   - 首次打开约 2.7–3.3 秒；
   - 300 秒后下一次请求重新构建；
   - 超长单行（最大约 69 MB）会放大 carry 的 `memchr` 重复扫描；审查员测得 4.4 GB 数据约 3.3 秒。

5. **历史额度计数口径**
   - “N 家平均消耗”包含有可计算 `consumptionPercent` 的记录；
   - 零消耗服务折叠后右侧只显示正消耗行，可能出现“5 家平均”但列表只显示 1 行、另 3 家折叠、剩余 1 家无可显示行的组合。

6. **设置页与 CC Switch 的差异**
   - 当前是 6 页/4 组，不是 CC Switch 的“通用/应用配置/本地路由/网络/数据/关于”原样结构；
   - 未实现“额度显示 剩余/已用”“界面密度”“界面缩放”。

7. **发布与签名**
   - `build_app.sh` 产出 ad-hoc 签名；
   - 未 notarize；
   - 无内置自动更新；
   - 无 CI 配置。

8. **文档不一致**
   - README 仍有多处历史截图和旧描述；
   - README 的架构章节写“五家 adapter”，当前代码为 7 个内置 provider。

9. **review 工具不可用**
   - 本会话调用 `review` 时返回 `Error: subagents.list is not a function`；
   - 实际改用 3 个隔离子审查员，报告已用于上述修复。

## 12. 数据路径

| 路径 | 内容 |
|---|---|
| `~/.config/agent-quota/config.json` | 配置、凭据，600 |
| `~/.config/agent-quota/last-snapshot.json` | 最近成功快照 |
| `~/.config/agent-quota/history.json` | 35 天历史，600 |
| `~/.config/agent-quota/usage.json` | 今日消费状态 |
| `~/.config/agent-quota/history/YYYY-MM-DD.json` | CLI 兜底历史记录 |
| `~/.config/agent-quota/backups/` | 配置/历史备份 |
| `~/.config/agent-quota/workbuddy-at-rest` | WorkBuddy 静态密钥缓存，600 |
| `~/.config/agent-quota/checkin.log` | 后台签到日志 |
| `~/.config/agent-quota/usage.log` | 后台采样日志 |
| `~/.codex/sessions/` | Codex rollout JSONL |
| `~/.local/share/opencode/opencode.db` | OpenCode 本地库 |

## 13. 可复现命令

```bash
cd /Users/tommin/Documents/DSH/agent-quota-bar

git status --short --branch
git log --oneline -12

./scripts/test.sh

./scripts/build_app.sh
./scripts/install.sh

AQB_LOG=1 AQB_OPEN_HISTORY=1 \
  AQB_HISTORY_SNAPSHOT_DELAY=8 \
  AQB_HISTORY_SNAPSHOT=/tmp/history.png \
  /Applications/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar
```

调试环境变量：
- `AQB_OPEN_SETTINGS=1`
- `AQB_SETTINGS_PAGE=0...5`
- `AQB_SETTINGS_SNAPSHOT=/path.png`
- `AQB_OPEN_HISTORY=1`
- `AQB_HISTORY_SNAPSHOT=/path.png`
- `AQB_HISTORY_SNAPSHOT_DELAY=8`
- `AQB_SHOW_POPOVER=1`
- `AQB_SNAPSHOT=/path.png`
