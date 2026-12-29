# 1.0.0 build 81 发布核验

主程序通过 [objc2 的 AppKit 绑定](https://docs.rs/objc2-app-kit/latest/objc2_app_kit/)运行原生菜单栏、窗口和控件。CLI、网络请求、历史、设置、提醒、登录项与任务调度由 Rust 实现。桌面小组件使用 [WidgetKit 的 SwiftUI 视图](https://developer.apple.com/documentation/widgetkit/swiftui-views)，浏览器扩展保留网页外壳。Trae、WorkBuddy 复用已登录客户端时仍有兼容子进程。应用不内置 Node 或 Electron。

## 本机构建

macOS 27.3.1 arm64。部署目标 14.0。工具链与所有依赖锁定文件见 [打包说明](../rust/Packaging.md)。安装包为当前 Mac 架构的本地 ad-hoc 签名。没有在 Intel、macOS 14 或另一台 Mac 上做安装验收。

```bash
export MACOSX_DEPLOYMENT_TARGET=14.0
./scripts/test.sh --offline --locked
./scripts/test.sh --legacy --offline --locked
cargo fmt --manifest-path rust/Cargo.toml --all -- --check
cargo clippy --manifest-path rust/Cargo.toml --offline --locked --workspace --all-targets -- -D warnings
cargo test --manifest-path rust/Cargo.toml --release --offline --locked --workspace -- --include-ignored
cargo test --manifest-path rust/tests-mac/Cargo.toml --offline --locked
./scripts/build_app.sh
./scripts/install.sh --verify-only
./scripts/install.sh --rehearse
./scripts/install.sh --rehearse-rollback
```

| 检查 | 结果 | 边界 |
| --- | --- | --- |
| Rust 工作区 | 调试 272 通过，4 个大样本默认跳过。发布 276 通过，含大样本 | 两种构建重复覆盖同一组逻辑，不合计 |
| 辅助工具与旧入口 | 窗口工具 7，Node 31，Swift 旧版回归 1017，均通过 | 旧版回归检验对照基线，不能据此声称两种程序行为完全一致 |
| UI | 四主题深浅、短窗口、账户列表与空状态等共 94 个原生画面 | 额外用正式版菜单栏打开历史、五页设置、七个服务的账户或配置窗口，未在真账户上执行删除或切换 |
| 数据 | 旧记录逐条比对。按相同文件断点独立核对 Codex 总量、输入、缓存、输出 | 只验证可读取的本机记录。缺少来源时不补零，不代表服务端全量账单 |
| 安装 | 对已签名包、资源和六份本机数据逐个核对。模拟覆盖失败后恢复并重新验签 | 保留原应用和数据的独立备份。回滚需同时检查两个 LaunchAgent 的参数和当日签到状态 |

## 窗口与内存

用[独立测试程序](../rust/tests-mac/README.md)操作已安装的进程。下表测的是辅助功能动作发出到窗口可见，计时不包含寻找目标。屏幕首帧、帧率和交互反馈应分别评估，参考 [Apple 的响应性指南](https://developer.apple.com/documentation/xcode/improving-app-responsiveness)。

| 场景 | 次数 | 本轮首次 ms | 其余中位数 ms | 其余 P95 ms | 主程序物理占用采样峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 额度 | 12 | 66.58 | 33.44 | 37.66 | 18.70 |
| 历史 | 8 | 105.15 | 68.45 | 84.17 | 30.69 |
| 设置 | 8 | 88.64 | 56.72 | 82.13 | 29.34 |
| 完成其他页面后再开额度 | 20 | 33.03 | 35.42 | 40.00 | 31.14 |

- 连接已有服务并完成初次采集后为 13.88 MiB。首轮 28 次开关结束后为 22.88 MiB。连续选日并查看服务和 Token 明细后为 24.30 MiB。打开全部账户页后为 26.50 MiB。最后 20 次反复开关额度前后为 27.81 和 27.92 MiB。
- 手动刷新叠加选日、再打开设置，25 ms 一次，共 630 个采样点。build 77 与 81 的进程树物理占用同时点峰值分别为 62.68 和 57.28 MiB。后者未采到 Node 与 Electron 同时驻留。该场景主程序单独峰值为 37.22 MiB，关窗后为 27.81 MiB。采样间隔内的极短重叠无法排除，单次差值不代表稳定降幅。
- 「运行与关于 → 检查」原先会启动 CLI 读取版本。本机新版核对 [npm 包绑定的入口](https://docs.npmjs.com/cli/v11/configuring-npm/package-json/#bin)、包名和完整版本后可直接读取安装清单。这一项的进程树采样峰值从 build 79 的 88.69 MiB 降为 28.75 MiB。其他安装方式保留限时查询。
- 物理占用以 `phys_footprint` 计。首轮 28 次后 RSS 为 87.8 MiB，最终 20 次后为 97.4 MiB，两种口径不可混用。测试不能证明所有硬件或任意操作都低于 30 MiB。
- 实机指标可因当前服务数、屏幕比例、缓存、网络、可用字体与系统内存压力而变。账户与设备专属截图、读数、原始日志、私有配置和备份均不进入仓库。

## 故障回归

| 场景 | 必须保持的行为 |
| --- | --- |
| 数值输入 | 编辑后点击页签、使用 ⌘1–5 或关闭窗口，先提交有效数字。测试同时覆盖字母与越界数值。 |
| 扩展服务 | 9 项在同页排序。超过 9 项后，鼠标可拖过上下边界，列表跟随移入的服务，键盘方向键保留。 |
| 账户分页 | 用 6 张同名测试卡验证全列表编号、进入时定位当前卡、新增定位、末页删除、失败保留原选择。 |
| 进程互斥 | 子进程暂持同一文件描述符的副本时，持有者离开仍显式解除锁。参见 [Rust 文件锁语义](https://doc.rust-lang.org/std/fs/struct.File.html#method.try_lock)。 |
| 账户变更 | 并发选择变化后拒绝迟到的新增。移除多账户中的当前项前必须先切换。原单账户新增备用卡保持用量归属。详见[源码对照](cc-switch-feature-audit.md)。 |
| 跨日、跨币、跨账户 | 钱包缺失整日后首笔重建基线。混合币种无统一占比。未知账户来源不用本地周额度补算。 |
| 本机日志 | 对累计值及四项计数去重，追加前核验事件前缀，未改动文件复用断点。日历选日只使用内存账目。 |
| 断网与过期 | 显示上次成功读数及失败原因。错误详情使用本地短语。失败不生成一个假的零值或新历史记录。 |
| 签到 | 进程锁与提交前日期预约分别覆盖并发和崩溃。无回执时避免重复提交。跨时区及午夜竞争使用受控时钟测试。签到状态和实际余额变化分别核对。 |

桌面小组件在本机包中验签。未将系统桌面添加、另一显示器交互、通知送达或未授权的外部账号声明为通过。提供者接口可能变化。
