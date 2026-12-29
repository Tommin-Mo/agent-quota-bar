# AgentQuotaBar Rust 命令行

主程序通过 `--cli` 调用此库。示例中的 `AQB` 指向已替换为 Rust 版本的 App。调试时可改成这次构建出的二进制路径。

```sh
AQB=/Applications/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar
"$AQB" --cli help
"$AQB" --cli snapshot --only=codex,opencode --pretty
"$AQB" --cli cost --only=deepseek --pretty
"$AQB" --cli usage --only=workbuddy
"$AQB" --cli history --limit=7
"$AQB" --cli accounts --pretty
```

## 读取范围

| 命令 | 数据来源与限制 |
| --- | --- |
| `snapshot` | 实时查询所选服务。单个服务不可用时在相应行返回 `error` 或 `unconfigured`。本地输出包含账户标识，分享前需脱敏。 |
| `cost` | 默认读取 `usage.json` 和当前账户的 `last-snapshot.json`。加 `--live` 更新当次查询的快照，消费差值仍来自本机采样。 |
| `usage` | 返回采样日期、累计消费、基线及采样时间。过滤按账户存储的内部索引。 |
| `history` | 同时读取 App 的 `history.json` 和命令行自己的 `history/YYYY-MM-DD.json`。App 的保留时间由 `aqb-data` 决定。`--limit=N` 限制命令行每日记录数量，默认 30，允许 1 至 3650。 |
| `history --record` | 按本地采样日期原子写入独立的命令行日结，权限为 0600，不改 App 历史文件。当天再次记录会替换整份日结，`--only` 也只写所选服务。若同一服务的新采样缺失或时间倒退，保留原记录。 |
| `accounts` | 返回账号标签、活动账号 ID、已填凭据字段名称。不会输出凭据值或原始账号地址字段。已选 ID 失效、重复或与实际配置不匹配时，活动账号为 `null`。旧配置省略活动 ID 且凭据匹配时保留首项规则。 |
| `server` | 前台运行本机只读端点，按 Control-C 停止。 |
| `swiftbar` | 输出一次 SwiftBar 或 xbar 菜单文本。 |

`history --record` 默认拒绝旧日用量。`--allow-stale` 只允许为原采样日补建缺失的日结，标记 `stale=true`，不会覆盖已有日结，也不会混入当天的 OpenCode 成本或其他日期的余额与累计读数。未来日期、非法日期和跨日冲突均不写入。

`--only=id,id` 支持七家内建服务和配置目录 `agents/` 下的有效 JSON 数据源。成本差值覆盖 DeepSeek、Trae、WorkBuddy，OpenCode 查询本机数据库。不同币种和积分不能相加。没有可归属的有效读数时，`todaySpent` 返回 `null`。旧账户的快照不会替代当前账户的读数。OpenCode 单独执行 `cost` 时没有每日采样文件，兼容旧版的 `day` 和 `stale` 空值。使用 `history --record --only=opencode` 时从当日有效的 OpenCode 快照取得本地日期，记录 `stale=false`。若所选服务全都缺失今日成本数值，命令返回 `no_cost` 并保留原记录。真实零成本可以记录。

JSON 默认单行输出，`--pretty` 使用两格缩进。退出码 0 表示已输出结果，1 表示数据或执行失败，2 表示参数有误。错误 JSON 含 `schema`、`ok`、`error.code` 和 `error.message`。配置路径由主程序传入，默认 `~/.config/agent-quota/config.json`。迁移后不再执行 `AGENT_QUOTA_COLLECTOR` 指定的外部命令。

## 浏览器扩展

```sh
"$AQB" --cli server
```

固定监听 IPv4 回环地址 `127.0.0.1`，默认端口 17890。可通过 `AGENT_QUOTA_PORT` 或 `--port=N` 修改，浏览器扩展的端口需与之匹配。端点只接受 `/snapshot` 的 GET、HEAD 和 OPTIONS。Host 必须是回环地址或 localhost 且端口匹配。普通网页来源会被拒绝。无 Origin 的本机程序和扩展来源可读取，端点不提供逐个扩展或本机进程的身份鉴别。

服务默认读取 App 快照。只有在启动时加入 `--live` 才会按请求联网，同一配置的成功和失败结果均缓存 30 秒，配置变化立即使旧结果失效。查询过程中配置变化会丢弃当次结果。对外仅返回时间、可见服务名称与 ID、状态和用于显示的额度摘要，不发送账号、方案详情、错误原文或原始凭据。实时模式在查询前排除隐藏或停用的服务，不额外查询本机成本与服务健康状态。自定义服务的显示名称与额度标签也会在扩展中呈现，勿在其中填写敏感数据。使用完毕后可直接结束进程。

摘要按服务返回 `sampledAt`、`cached`、`stale` 和 `refreshFailed`。`cached` 表示数据取自缓存，仍在刷新周期内的有效读数正常显示。读数超过该服务的刷新周期、跨日、离线、缺少可信采样时间或刷新失败时，浏览器与 SwiftBar 才提示缓存状态。标注的时间对应上次采样。

## SwiftBar 与 xbar

将以下内容保存为插件目录中的 `agent-quota.1m.sh`，赋予该文件执行权限。启动器直接运行 Rust 二进制。

```sh
#!/bin/sh
exec /Applications/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar --cli swiftbar
```

默认读取 App 快照，避免两个程序重复采集。若需独立采集，可在命令末尾添加 `--live`。自定义服务名称或额度标签中的分隔符和控制字符会被处理为纯文本，避免变成可执行菜单项。

## 离线验证

在仓库根目录执行以下检查。测试创建临时目录、合成账号与历史，回环测试只在随机本机端口接受一次请求，不使用真实账户。

```sh
cargo test --offline --manifest-path rust/cli/Cargo.toml
cargo clippy --offline --manifest-path rust/cli/Cargo.toml --no-deps --all-targets -- -D warnings
```
