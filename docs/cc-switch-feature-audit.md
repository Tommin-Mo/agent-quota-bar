# CC Switch 参考审查

审查对象：[farion1231/cc-switch](https://github.com/farion1231/cc-switch)，`v4.0.51`，MIT。
它是 Tauri 2 + Rust + React 的完整管理台，不是 Swift 库；可复用的是配额算法、数据模型和交互规则，不是运行时依赖。

## 已采用

- Codex 套餐名：`prolite → Pro 100`、`pro → Pro 200`、`promax → Pro 500`，以及 Business / Enterprise / Edu。来源：`src-tauri/src/services/subscription.rs` 的 `codex_plan_label`。
- 消耗节奏：已用百分比对比周期已过时间，分为宽裕 / 正常 / 偏快 / 极快。参考 `src/components/quota/quotaPace.ts`。
- 零用量隐藏占位重置时间；重置券查询与最早到期日。参考 `subscription.rs` 的 `query_codex_reset_credits`。

## 值得继续采用

| 能力 | CC Switch 位置 | 对 AgentQuotaBar 的价值 | 建议 |
|---|---|---|---|
| Claude / Gemini 官方订阅额度 | `services/subscription.rs` 的 `query_claude_quota`、`query_gemini_quota` | 补齐当前只有 Codex / OpenCode / DeepSeek 等服务的覆盖 | 优先做 Claude |
| 本地会话用量扫描 | `session_manager/providers/*`、`commands/usage.rs` | 显示 Token、模型、缓存命中、成本趋势，而不只是剩余百分比 | 先做 Codex/OpenCode |
| 用量仪表盘 | `src/components/usage/UsageDashboard.tsx` | 趋势、热力图、按服务/模型统计 | 与现有历史窗口合并，不另起一套 |
| 账号授权中心 | `src/components/settings/auth`、`commands/auth.rs` | 多 ChatGPT/Claude 账号、套餐和额度状态 | 复用我们的 AccountStore 壳 |
| 首次写入备份 / 原子写 | `database/backup`、配置写入路径 | 防止切换主题/账号时损坏配置 | 低成本补齐 |
| 版本与安装诊断 | README「CLI 工具管理」 | 检测重复安装、版本落后 | 可选 |
| 端点测速 | `EndpointSpeedTest` | 判断本地 Agent 接入地址是否可用 | 可选 |

## 不建议复制

- 本地路由、协议转换、故障转移、聚合模式：属于代理运行时，和只读额度监控是两种产品。
- 90+ 供应商预设、供应商切换、项目快照：直接使用 CC Switch，不在 AgentQuotaBar 里重建。
- MCP / Skills / 提示词 / 会话管理 / 云同步：体量大且不服务于“哪个服务先耗尽”。
- CLI 升级、WSL、Deep Link：与核心目标无关。

## 建议顺序

1. Claude 官方订阅额度；
2. Codex / OpenCode 本地会话用量（Token、模型、缓存、成本）；
3. 设置备份 / 原子写；
4. 端点测速与安装诊断。

原则：AgentQuotaBar 保持“只读额度监控 + 消耗判断”，配置切换和代理能力交给 CC Switch，避免重复造轮子。
