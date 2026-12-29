# aqb-services

Rust 2021 的共享本地服务。调用方传入配置文件路径、快照目录与 Unix 秒。不发出网络请求，也不读取凭据文件。Codex 在比较重复来源时会展开当前用户主目录。不要记录配置和账户对象，也不要把它们传到前端日志或写入快照。调用后台、磁盘和网络操作时离开 AppKit 主线程。

## 配置与账户

- `load_config(&config_path)` 首次初始化。损坏时先保留同目录的 `.corrupt-日期`。运行中重新读取用 `read_config(&config_path)`，失败则保留内存配置。首次展示用 `effective_config(&cfg)` 深合并缺省值，仅用于展示，保存始终传入原配置。
- `save_config(&config_path,&base,&json!({"appearance":"system","style.warningPercent":45}))` 在锁中重读文件，使用点分路径合并并返回最新配置。先在内存检查可用 `validate_settings(&base,&changes)`。每小时一次滚动备份，每个文件 20 份。写入设置时传 JSON 数字和布尔值，不传数字字符串。
- 外观 `appearance` 为 system/light/dark，`designTheme` 为 original/ink/glass/claude。菜单模式 `menuBarMode` 为 auto/fixed/merged，固定模式同写 `menuBarProvider`。图标相对缩放 `menuBarIconScaleFactor` 取 0.5–1.5。顺序和隐藏列表用 `providerOrder`、`hiddenProviders`，均为去重的服务 ID 数组。可用 `display_order(&cfg,&snap)` 得到补齐后的 ID 列表。
- `style.warningPercent` 2–99，`style.dangerPercent` 1 至警戒值减 1。降低警戒线时自动下调危险线。积分和人民币余额 `style.thresholds.trae/workbuddy/deepseek` 0–100000。自定义颜色用 `style.healthyColor/warningColor/dangerColor` 的 #RRGGBB 或空串，同步 `style.customColors.<key>` 布尔值。通知开关 `notifications.enabled`，刷新间隔 `refreshSeconds` 至少 30。代理 `proxy` 接受 auto/off/none 或合法 HTTP、HTTPS、SOCKS 地址。
- `accounts(&cfg,"claude")` 返回数组，`active_account(&cfg,"claude")` 返回对象或 null。账户对象为 `{id,label,account,credentials,isLegacy,createdAt?,updatedAt?,lastUsedAt?}`。 `credential_keys("claude")` 获取字段。单一豆包登录态使用 `save_config` 写 `providers.doubao.cookie`。凭据不允许换行或控制字符。
- `account_mirror_matches(id,&cfg["providers"][id])` 核对列表中的当前账户与顶层查询凭据。只有旧扁平配置时沿用既有字段，默认 Trae 版本本身不算账户。检测到不一致时应提示用户重新选择或编辑，停止请求并丢弃对应缓存。对已选账户执行 activate 会重建顶层凭据并在必要时更新版本。
- `account_candidate(&base,&action)` 只在内存生成候选完整配置，可传给单服务验证。验证通过后把原基线和原操作传给 `update_account(&config_path,&base,&action)`，返回最新配置。操作格式 `{"op":"add","provider":"claude","label":"工作","credentials":{"token":"<占位符>"},"makeActive":true}`。添加可指定 id 和 account。update 需 id，可省略 label、account、credentials，传入 credentials 时为整组替换。activate/remove 仅需 op/provider/id。不要传入空白密钥覆盖现有值。凭据变更和切换会更新版本以隔离快照。
- 用 [AccountSwitch](src/accounts.rs) 完成实际选择。旧单账户首次转成默认卡会加 `fromSingleAccount` 标记，继续使用迁移前的预算归属。后台回执与本机计量共用该规则。有备用账户时，先切换再移除当前选择。对并发新增，仅当磁盘只多了账户且活动选择与其余配置不变时合并。
- `checkin.auto` 只对 Trae 和 WorkBuddy 生效。`checkin.hour` 为 0–23 的本地小时，豆包使用相同数字的北京时间。单独设置 `checkin.doubao.enabled` 为 true 自动绑定当前配置的版本和北京时间明天。修改豆包登录态后需重新确认。签到记录为内部字段，设置页不写。
- 只有 Trae 和 WorkBuddy 可设置 `providers.<id>.clientMode`，取值 `installed` 或 `manual`。前者须显式选择。`installed_client(id,provider)` 只在未设置账户列表、未指定当前账户且登录字段均为空时成立。移除最后一个手动账户时保留 `manual`，用户仍可主动重新连接。旧版本留下的空数组也视为用户已管理过账户，不能自动改用客户端。该布尔值不表示已登录或已签到。

## 运行

- `checkin_status(&cfg,now)` 给出 auto/hour/completed/due/statusText/detailText/doubaoEnabled/doubaoStatus/results，results 含 trae 和 workbuddy 的展示文本。只有正式安装版且 due 为 true 时才执行前台自动签到。自动模式用 `next_check(&cfg,now)` 取得下次唤醒时间，账号或设置变更后重新计算。调用 `run_checkin(&config_path,mode,|cfg,only,guard| aqb_providers::checkin_guarded(cfg,&home,only,guard))`，返回 schema/results/refresh/doubaoState 等，之后重读配置。manual 手动，auto 前台到期，background 为唯一注册的每小时任务。仅 background 能处理豆包。使用旧任务标签 com.agentquota.checkin 替换原 LaunchAgent，禁止并行安装两个任务。
- 同日已完成的服务不会阻塞另一项新启用的任务。无服务明细的旧回执沿用保守防重。时钟回拨不延长冷却，但有效的未来回执和异常预约仍阻止领取。豆包在北京时间到点时优先执行，避免排在慢客户端之后跨日漏签。
- 所有模式共用 `config.json.checkin.flock`。手动与前台自动任务遇锁立即返回。仅当豆包已到签到时间，后台任务可以在发起任何请求前等待锁最多 80 秒（两项串行客户端任务各最多 36 秒，预留调度时间），之后重新核对日期与授权。
- Trae 和 WorkBuddy 自动签到须已配置登录信息或已显式选用兼容模式。两种模式均在确认可领取后、提交前使用一次 `guard(id)`。兼容适配器通过子进程管道请求许可，只有收到明确允许才继续。成功时已将预约日期写入 `checkin.claimDates.<id>`，中断后当日也不重发。仅状态查询失败且尚未预约时允许在 30 分钟后自动复查。豆包单独在首次查询前写入旧版兼容的 `checkin.doubao.date` 与 `state=pending`，当日始终不重试。
- `notification_candidates(&cfg,&snap,now)` 给出对象数组。按 path 在投递期间去重，仅在系统成功接收后调用 `mark_notified(&config_path,&candidate)`，返回更新配置。
- `RefreshScheduler::default()` 的 `record(&cfg,now,full)` 登记已发起的请求。用 `next()` 安排唤醒，用 `full_due(now)` 决定全量或只查 deepseek，`on_open(now,has_snapshot,has_error,in_flight)` 控制打开时刷新。离线时调用 `set_offline(offline,now)`。 `needs_doubao_reader(&cfg)` 判断是否需单独读取。
- `load_cache(&dir,&cfg)` 返回快照，缓存不存在时返回 null。采集后使用最新配置过滤 `current_accounts(&cfg,&incoming)`，只把本次有效样本交给历史。 `merge_snapshot(&cfg,&previous,&incoming,&only)` 返回快照，额外字段 isOffline/errorMessage，空 only 表示全量刷新。整次采集异常用 `failed_snapshot(&cfg,&previous,&only)` 标记缓存。 `save_cache(&dir,&snap)` 和 `save_widget(&widget_dir,&cfg,&snap)` 均返回 Result<(),String>。
- `MenuSelector::default()` 长期保留实例，调用 `select(&cfg,&snap,now)` 返回 providerID/value/remaining/severity/tooltip/changes。changes 为非空对象才保存。severity 为 neutral/healthy/tight/critical。 `provider_presentation(&cfg,&row)` 返回 primaryMetric/riskMetric/riskTier/riskScore/health/displayPrimaryValue/unitSuffix/riskDescription/connection。还有 `effective_menu_scale(&cfg)`、`quota_percent_text(&cfg,value)` 和 `quota_pace(&metric,sampled_at,now)`。
- 启动时在后台调用 `prepare_activity(&history,opencode_ms,now)`。OpenCode 最近会话为可选 Unix 毫秒，其余时间为秒。仅把返回的近七天活动摘要交给 `selector.select_startup(&cfg,&snap,&activity,now)`，随后仍使用 `select`。已观察到真实消耗切换时保留新选择。
- 即使本地服务的采样时间未变化，读取快照后也执行 `refresh_feed_age(&mut snap,now)`。超过十五分钟的本地读数标记为缓存，不改变时间，不重复记账，不清除其他原因产生的缓存标记。
