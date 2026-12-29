# AgentQuotaBar 命令行

仓库入口 `scripts/quota` 会先验证正式包的标识、运行时和签名。默认优先 `/Applications/AgentQuotaBar.app`，其次 `dist/rust/AgentQuotaBar.app`。设置 `AQB_OUTPUT_DIR` 后只使用该目录中的包。旧 Swift 包及隔离预览包不会作为后备启动。

```bash
./scripts/quota help
./scripts/quota snapshot --only=codex --pretty
./scripts/quota usage --only=workbuddy
./scripts/quota cost --only=deepseek --pretty
./scripts/quota history --limit=7
./scripts/quota accounts --only=claude
```

| 任务 | 入口和数据来源 |
| --- | --- |
| 查询额度 | `snapshot` 读取指定服务。逐行检查 `status` 与 `sampledAt`。退出码 0 不保证每个服务都已连接。 |
| 查看消耗 | `usage` 读取当日采样累计。`cost` 默认读取本地数据，`--live` 为有相应数据源的服务查询新读数。 |
| 查看历史 | `history` 读取日历归档与独立的命令行记录。`--limit` 仅限制后者，默认 30。 |
| 追加当日日结 | `history --record` 写入配置旁的 `history/YYYY-MM-DD.json`。同日再次记录将替换该文件。无可记录成本时不写，旧日采样默认拒绝。 |
| 查看账户 | `accounts` 返回活动账户、名称和已有字段名。凭据值不输出。 |
| 连接扩展 | `server` 以前台进程监听 `http://127.0.0.1:17890/snapshot`。只返回可见服务的精简读数。 |
| 生成菜单 | `swiftbar` 输出一份可见服务摘要。与 `server` 一样默认读应用快照，加 `--live` 才独立查询。 |

命令行和应用使用同一 Rust 可执行文件。可直接运行 `/Applications/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar --cli help`。默认配置为 `~/.config/agent-quota/config.json`。需要隔离数据时，指定 `AGENT_QUOTA_CONFIG`，历史和快照与其同目录。实际登录来源还可能来自配置授权的客户端或文件，单独指定配置路径无法替代网络隔离。

JSON 默认一行输出，`--pretty` 缩进。参数错误退出码 2，执行失败退出码 1。原始快照、账户名称、配置路径以及历史都可能涉及个人信息，请勿直接分享命令输出。更多字段和回环端点限制见 [Rust CLI 说明](../rust/cli/README.md)。
