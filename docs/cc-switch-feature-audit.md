# CC Switch 源码核对与账户切换

本次对照了 [farion1231/cc-switch 的 c4c6674](https://github.com/farion1231/cc-switch/tree/c4c6674d53fcbe511d9880bd089f2ee062ab169a)，2026 年 12 月 29 日取得，MIT。对照仓库留在开发目录外。下述功能用 AgentQuotaBar 的 Rust 服务和 AppKit 控件独立实现。没有引入 CC Switch 的运行时、数据库和登录状态。

## 采用的做法

| 上游代码 | 这里的实现 | 验证 |
| --- | --- | --- |
| [一个登录对应一张卡](https://github.com/farion1231/cc-switch/blob/c4c6674d53fcbe511d9880bd089f2ee062ab169a/src-tauri/src/services/provider/official_account_cards.rs) | [账户列表](../rust/src/accounts/layout.rs)直接显示登录来源、活动状态和当前额度。多账户时额度页提供切换入口。 | 两个 Codex 来源、四主题及深浅模式。选择同一本机登录文件会被拒绝。 |
| [选择与提交](https://github.com/farion1231/cc-switch/blob/c4c6674d53fcbe511d9880bd089f2ee062ab169a/src-tauri/src/services/provider/mod.rs#L8196-L8358) | [准备与确认](../rust/services/src/accounts.rs)先在内存构造单账户查询，取得真实有效读数后再比较磁盘配置并提交。 | 失效、超时、取消、陈旧数据、选错目标和并发变更均不覆盖原选择。 |
| [核对账户归属](https://github.com/farion1231/cc-switch/blob/c4c6674d53fcbe511d9880bd089f2ee062ab169a/src-tauri/src/services/workbuddy_account/mod.rs#L909-L968) | [复用验证读数](../rust/runtime-core/src/account.rs)核对服务、账户、凭据版本与选择版本。当天计量和签到回执分别检查归属。 | A → B → A 后迟到的旧响应无效。插入备用账户不会丢掉原账户当天已记的消耗。 |

切换作用于 AgentQuotaBar 自身。用户可以选择本机 CLI、指定登录文件、独立目录或已保存的手动来源。外部 IDE、浏览器与 CLI 的当前登录不变。本机路径按明确位置比较，不读取凭据来判断两个文件是否属于同一人，也不会因标签不同而重复添加相同路径。不同文件、符号链接或手动令牌可能仍对应同一外部账户。

## 失败处理

- 网络核验只带目标服务必要的配置。目标没有可用额度、返回了缓存、采样超过 120 秒或校验过程中活动账户已变更，都不会提交。
- 移除当前账户且仍有备选时，先明确切换到一个已验证的账户。移除最后一个手动账户后不会自动恢复曾经使用的客户端登录。
- 首次从单账户创建列表时，原来的本地归属键继续有效。迁移标记仅适用于这一步产生的默认卡。已存在且名称相同的账户不自动合并。
- 保存账户和写入历史的结果分别处理。若选择已保存而历史落盘失败，提示需重新读取额度。不会把旧账户的余额记给新账户。
- 旧版参考笔记可用 `git show 040f31d:docs/cc-switch-feature-audit.md` 回顾。套餐名另核对 [Codex 官方代码](https://github.com/openai/codex/blob/main/codex-rs/tui/src/subscription.rs)。

## 分页与重名

- 同名卡片按列表顺序编号，数字随同名项增删变化，切换仍使用本地唯一编号。登录路径、原始账号标识和凭据不作为缺失名称的回退值。
- 新增成功后按保存的编号定位，重开时定位当前账户。验证失败保留原选择和页码，删除末页最后一项会回到有效页面。
- 六张同名测试卡在隔离应用中验证翻页及重开。真实环境只有一个可用登录时，不创建第二个假登录，也不声称验证过两份真实登录间的切换。
