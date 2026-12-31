# 隔离版 macOS 交互和内存检查

`aqb-qa` 是单独的 Rust 工具，不链接到产品。默认只能指定一个已启动的预览进程，Bundle ID 必须完全等于 `com.tommin.agentquotabar.rustqa`。先确认测试实例使用隔离目录和脱敏样本，保留启动时的 PID。不要用模糊进程名匹配。

## 离线编译

在仓库根目录执行。工具使用独立 Cargo 工作区，不修改主程序依赖。

```sh
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_TARGET_DIR="$(mktemp -d /private/tmp/aqb-qa-build.XXXXXX)"
cargo test --release --offline --locked --manifest-path rust/tests-mac/Cargo.toml
cargo build --release --offline --locked --manifest-path rust/tests-mac/Cargo.toml
Q="$CARGO_TARGET_DIR/release/aqb-qa"
```

离线测试覆盖参数、生产标识拒绝、动态标签去除隐私信息和同名控件拒绝。测试不会查找运行中的软件或发起辅助功能交互。

## 使用范围

- 只读取指定 PID 的进程标识、资源计数和测试 UI 的必要 AX 元数据。操作前复核 Bundle ID、PID、进程启动时刻和可执行映像 UUID。所有 AX 元素必须属于同一 PID。
- `sample` 仅用系统进程计数器，其他命令还要求现有辅助功能权限。权限不足会返回错误，不申请权限、不激活其他软件、不使用全局按键或鼠标事件。
- `dump` 只打印允许的窗口、按钮和菜单项角色及过滤后的名称。日期只保留年月日，服务消耗行只保留服务名与固定动作名。跳过账户值、余额、输入框、静态文字、帮助文本及未知标签。
- 隔离模式不支持验证码、保存凭据、签到、真实刷新、外链、复制、目录操作、退出或在生产版运行。切换主题或明暗会影响测试实例的外观，使用同一份隔离样本对比时保持外观一致。
- 按钮只支持完整匹配或唯一前缀。多个同名按钮、AX 无响应或窗口未出现时立即失败。失败后检查当前界面，工具不会重试点击。

## 交互

以下命令假设 `PID` 已由本次隔离版启动流程明确设置。每条操作前可以用 `dump` 核对可见控件。首次冷启动测速时先运行下一节的 `cycle`。

```sh
"$Q" "$PID" dump
"$Q" "$PID" menu
"$Q" "$PID" wait 额度概览
"$Q" "$PID" press 设置
"$Q" "$PID" wait 'Agent 额度设置'
"$Q" "$PID" press 服务与账户
"$Q" "$PID" prefix 'Claude 账户'
"$Q" "$PID" wait 账户管理
"$Q" "$PID" press 添加账户
"$Q" "$PID" press 取消
"$Q" "$PID" close 账户管理
"$Q" "$PID" close 'Agent 额度设置'
```

`menu` 点击测试进程唯一的状态栏控件，切换额度概览。若其菜单已展开，可用 `item 设置…` 等命令选择可见的导航项。工具不发右键事件。普通窗口通过 AXCloseButton 关闭。额度概览没有系统关闭按钮，须先确认概览已打开，再由同一状态栏控件收起。

```sh
"$Q" "$PID" menu
"$Q" "$PID" wait 额度概览
"$Q" "$PID" press 用量历史
"$Q" "$PID" wait 用量历史
"$Q" "$PID" press 前一天
"$Q" "$PID" press 今天
"$Q" "$PID" close 用量历史
```

月历日期按 `dump` 输出的 ISO 日期匹配，如 `press 2026-12-27`。额度行仅在有可展开内容时出现，如 `press OpenCode`。同一前缀命中多个目标时改用完整标签。可以单独使用 `wait` 等待窗口出现，超时为 3 秒。

## 内存与打开时延

为每个场景指定全新 PID，使用相同的预览样本、主题、屏幕缩放、系统动效选项及静置时长。运行前关闭该实例其他窗口。保存本次测试的工具版本与系统版本。以下每个场景独立执行。

```sh
out="$(mktemp -d /private/tmp/aqb-qa-results.XXXXXX)"
"$Q" "$PID" sample 10 20 > "$out/idle.tsv"
"$Q" "$PID" cycle 6 menu 额度概览 350 2000 > "$out/quota.tsv" 2> "$out/quota.log"
"$Q" "$PID" cycle 6 设置 'Agent 额度设置' 350 2000 > "$out/settings.tsv" 2> "$out/settings.log"
"$Q" "$PID" cycle 6 用量历史 用量历史 350 2000 > "$out/history.tsv" 2> "$out/history.log"
```

- `sample <秒数> [间隔毫秒]` 支持 1–300 秒，采样间隔 10–1000 毫秒，默认 20 毫秒。可单独运行并在测试版人工操作，以观察操作者路径峰值。
- `cycle <次数> <打开按钮或 menu> <窗口标题> [停留毫秒] [关闭后等待毫秒]` 支持 1–50 次。默认停留 350 毫秒、关闭后等待 1400 毫秒。设置和历史会先打开概览，单独记录宿主面板阶段。目标窗口已经打开则退出。
- TSV 每行依次是 Unix 毫秒、单调时钟微秒、轮次、阶段、物理内存占用字节和驻留字节。物理占用取 ri_phys_footprint，RSS 取 ri_resident_size。两者分别报告，不相加。只覆盖目标进程。后台每 20 毫秒采样，短于采样间隔的峰值可能漏记。
- 阶段依次包括 baseline、host_open（可选）、open_begin、visible、settled、closed、idle。sample 是独立线程采样。对照基线、可见后稳定值、轮次峰值和关闭后指定等待时刻的值。若关窗后仍高，可继续 `sample 30 100` 核对回落。
- stderr 报告从 AXPress 调用到首次观察到目标窗口的时间，排除定位控件和身份校验。轮询间隔约 8 毫秒，包含 AX 通信时间，不能作为帧率、首帧完成时间或动画结束时间。首轮只有在新进程首次打开目标界面时才算冷开，复开 P50/P95 排除首轮，按最近秩计算。记录失败的轮次应单列。
- 隔离预览只能说明原生窗口交互路径的开销。不能推断实际账号联网、真实后台采集、系统授权或运行整天后的内存表现。


## 连续开合回归

先启动隔离的 RustQA 实例并关闭其所有面板。脚本只接收本次已知的 PID，不会搜索进程、启动应用或申请权限。默认把工具与此次独立结果目录放在本目录的 `target/`，也可指定 `CARGO_TARGET_DIR`。

```sh
rust/tests-mac/release-cycle.sh "$PID"
```

脚本先离线测试并编译 release 工具，再执行 12 次额度概览开合，每次停留 350 毫秒，关闭后等待 2 秒。只有完整观察到 12 次显示、关闭及空闲采样才会输出基线、峰值与末次空闲的物理占用（MiB）。失败会保留原始日志和样本，不会重新点击。

旧的 `status bar not ready` 表示本次查询没有拿到 AXExtrasMenuBar。它本身不能证明应用删除了状态栏按钮。工具在发出动作之前遇到此属性缺失、暂时没有子项、失效引用或临时通信失败时，每隔 40 毫秒重新核对进程身份并获取新的 AX 引用，最多查询 11 次。stderr 的 `status_lookups` 和 `lookup_ms` 记录额外查找，查找耗时单列，不计入 AXPress 后的开窗耗时。等待中若概览状态改变、目标不唯一、权限失效或 AX 动作报错，立即停止。


## 生产版只读验收

用户明确授权真机验收后，可以在首个参数使用 `--installed-readonly`。只接受明确 PID，目标必须是 `/Applications/AgentQuotaBar.app/Contents/MacOS/AgentQuotaBar`，通过动态、静态及嵌套代码签名检查，签名和包标识均为 `com.tommin.agentquotabar`，签名元数据要求生产版、Rust、build 87。签名检查验证本机 ad-hoc 包完整性，不能证明发布者身份。工具不自动搜索或启动目标。默认 QA 和生产只读模式互斥。

```sh
"$Q" --installed-readonly "$PID" sample 60 100
"$Q" --installed-readonly "$PID" cycle 3 menu 额度概览 350 60000
"$Q" --installed-readonly "$PID" menu
"$Q" --installed-readonly "$PID" press 设置
"$Q" --installed-readonly "$PID" press 服务与账户
"$Q" --installed-readonly "$PID" press 'Codex 账户管理'
"$Q" --installed-readonly "$PID" close 账户管理
"$Q" --installed-readonly "$PID" close 'Agent 额度设置'
```

生产模式只精确匹配白名单动作和对应的窗口，不支持前缀。额外允许日期切换、显示用量明细、概览展开，以及在概览按 `press 刷新额度`。刷新会触发应用本来就有的账户查询及历史和缓存更新。测试工具不编辑配置、读写凭据、签到或发起授权。可从服务列表打开「豆包 配置」概览。进入账户概览或列表后只允许关闭，不遍历其中的账户控件。dump 仅输出固定导航标签、内建服务名和标准日期。等待关窗后的空闲阶段可达 60000 毫秒，这期间只进行资源采样，不轮询 AX。

### 打开耗时

`cycle` 的 `ax_open_ms` 从发送 AXPress 开始，到目标窗口能从辅助功能树读到为止。包括 `ax_press_ms`（动作调用返回）和 `ax_wait_ms`（随后等到窗口可见）。调用返回前就可能执行应用代码。该计时无法直接反映屏幕首帧、帧率或动画结束。窗口定位和签名检查在计时范围外。首次与重复打开分列。采样列同时报告物理占用和 RSS，两者不要相加。

窗口关闭时，系统可能先返回待释放的窗口引用，读取标题时该引用已经失效。此时只在原有 3 秒内再读一次窗口树并核对预期状态。失效引用不能证明窗口已关闭，验证程序不会重发点击。进程不匹配、授权异常或目标不唯一仍立即终止。
