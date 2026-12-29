# <img src="icons/128.png" width="40" height="40" align="middle" alt=""> AgentQuotaBar 浏览器扩展

1. 构建或安装 Rust 正式包。在仓库根目录运行 `./scripts/quota server`，保持前台进程运行。
2. 在 Chrome 的 `chrome://extensions` 启用开发者模式，选择“加载已解压的扩展程序”，打开此目录。
3. 点击扩展图标读取当前快照。终端按 Control-C 结束服务。

扩展读取 `http://127.0.0.1:17890/snapshot`。默认使用已保存的可见服务摘要，不读取网页 Cookie。旧的 `node scripts/quota-server.js` 调用方式仍会转交 Rust 程序。
