import AppKit
import UniformTypeIdentifiers

final class SetupWindowController: NSWindowController, NSWindowDelegate {
    private let providerID: String
    private let service: QuotaService
    private let onSaved: () -> Void
    var onClose: (() -> Void)?

    private var fields: [String: NSTextField] = [:]
    private var loginWindows: [WebLoginWindowController] = []
    private let statusLabel = NSTextField(labelWithString: "")
    private var validationRevision = UUID()
    private let saveButton = NSButton()
    private let container = ThemedSurfaceView()
    private let stack = NSStackView()
    private var segmented: NSSegmentedControl?
    private var goGroup: NSView?
    private var zenGroup: NSView?
    private var manualGroup: NSView?
    private var manualToggle: NSButton?
    private var traePopup: NSPopUpButton?
    private weak var actionText: NSTextField?
    private weak var actionButton: NSButton?
    private weak var browserButton: NSButton?
    private var startZen = false

    private var style: ProviderStyle { ProviderStyles.style(for: providerID) }

    private let openURLs: [String: String] = [
        "claude": "https://claude.ai/",
        "deepseek": "https://platform.deepseek.com/api_keys",
        "opencode": "https://opencode.ai/auth",
        "workbuddy": "https://www.workbuddy.cn/login/",
        "codex": "https://chatgpt.com/",
        "trae": "https://www.trae.cn/",
        "doubao": "https://www.doubao.com/",
    ]

    init(provider: String, service: QuotaService, onSaved: @escaping () -> Void) {
        self.providerID = provider
        self.service = service
        self.onSaved = onSaved
        self.startZen = service.config.string("providers.opencode.mode", default: "go") == "zen"

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 560, height: 520),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        window.title = "配置 \(ProviderStyles.style(for: provider).shortName)"
        window.isReleasedWhenClosed = false
        window.isOpaque = true
        // 不再硬编码白色：窗口/内容背景都跟随当前外观。
        window.backgroundColor = .windowBackgroundColor
        window.center()
        super.init(window: window)
        window.delegate = self
        buildContent()
        window.contentView = container
    }

    required init?(coder: NSCoder) { fatalError() }

    // MARK: - 构建

    private func buildContent() {
        container.frame = NSRect(x: 0, y: 0, width: 560, height: 520)

        container.wantsLayer = true
        container.surfaceColor = Theme.background

        stack.orientation = .vertical
        stack.alignment = .centerX
        stack.spacing = 18
        stack.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(stack)

        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: container.topAnchor, constant: 24),
            stack.leadingAnchor.constraint(equalTo: container.leadingAnchor, constant: 28),
            stack.trailingAnchor.constraint(equalTo: container.trailingAnchor, constant: -28),
        ])

        let heading = header()
        stack.addArrangedSubview(heading)
        heading.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true

        if isAutomaticProvider {
            let info = infoCard()
            stack.addArrangedSubview(info)
            info.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        } else {
            let action = actionPanel()
            stack.addArrangedSubview(action)
            action.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
            let fields = fieldsCard()
            stack.addArrangedSubview(fields)
            fields.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        }

        let foot = footer()
        stack.addArrangedSubview(foot)
        foot.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        container.layoutSubtreeIfNeeded()
        resizeWindowToFit()
    }

    private var isAutomaticProvider: Bool {
        providerID == "codex" || providerID == "trae" || providerID == "workbuddy"
    }

    private func header() -> NSView {
        let badge = ProviderMarkView(provider: providerID, size: 36)
        let title = label(style.shortName, size: 24, weight: .bold)
        title.font = Theme.providerFont(size: 24, weight: .bold)
        title.themeFont = { Theme.providerFont(size: 24, weight: .bold) }
        let subtitle = label(headerSubtitle(), size: 11, color: Theme.secondary)
        let info = NSStackView(views: [title, subtitle])
        info.orientation = .vertical
        info.alignment = .leading
        info.spacing = 3
        let row = NSStackView(views: [badge, info, NSView()])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 14
        return row
    }

    private func headerSubtitle() -> String {
        switch providerID {
        case "claude": return "自动读取 Claude Code 登录态"
        case "deepseek": return "API Key · 查询账户余额"
        case "workbuddy": return "积分余额 · 自动读取"
        case "opencode": return "Go 订阅用量，或 Zen 预付余额"
        case "codex": return "自动读取本机 Codex 登录态"
        case "trae": return "自动读取并解密本机 Trae 登录态"
        case "doubao": return "Cookie 登录态 · 每日签到 / 累计额度"
        default: return ""
        }
    }

    private func actionPanel() -> NSView {
        let card = makePaperPanel(cornerRadius: 14)
        let panel = NSStackView()
        panel.orientation = .vertical
        panel.alignment = .centerX
        panel.spacing = 10
        panel.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(panel)
        NSLayoutConstraint.activate([
            panel.topAnchor.constraint(equalTo: card.topAnchor, constant: 16),
            panel.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -16),
            panel.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 18),
            panel.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -18),
        ])

        let desc = wrappingLabel(actionDescription(), size: 11.5, color: Theme.secondary, width: 450)
        actionText = desc
        desc.alignment = .center
        panel.addArrangedSubview(desc)

        let primary = NSButton(title: primaryActionTitle(), target: self, action: #selector(primaryAction))
        actionButton = primary
        primary.bezelStyle = .rounded
        primary.controlSize = .large
        primary.bezelColor = Theme.accent
        primary.keyEquivalent = "\r"

        let browser = NSButton(title: "用浏览器打开", target: self, action: #selector(openPage))
        browserButton = browser
        browser.isHidden = providerID == "deepseek" || (providerID == "opencode" && !startZen)
        browser.bezelStyle = .inline
        browser.isBordered = false
        browser.contentTintColor = Theme.secondary
        browser.font = .systemFont(ofSize: 11)

        let copy = NSButton(title: "复制步骤", target: self, action: #selector(copySteps))
        copy.bezelStyle = .inline
        copy.isBordered = false
        copy.contentTintColor = Theme.secondary
        copy.font = .systemFont(ofSize: 11)

        let actions = NSStackView(views: providerID == "workbuddy" ? [primary, copy] : [primary, browser, copy])
        actions.orientation = .horizontal
        actions.alignment = .centerY
        actions.spacing = 12
        panel.addArrangedSubview(actions)
        return card
    }

    private func fieldsCard() -> NSView {
        var rows: [NSView] = []

        switch providerID {
        case "claude":
            rows.append(fieldGroup(title: "Access Token（可选）", key: "providers.claude.token",
                                   placeholder: "默认自动读取本机 Claude Code 登录态", secure: true))
            rows.append(wrappingLabel("优先读取 macOS 钥匙串中的 Claude Code 凭据；没有时读取 ~/.claude/.credentials.json。也可在这里手动粘贴 OAuth access token。", size: 10.5, color: Theme.tertiary, width: 450))
        case "deepseek":
            rows.append(fieldGroup(title: "API Key", key: "providers.deepseek.apiKey",
                                   placeholder: "sk-...", secure: true))
        case "opencode":
            let control = NSSegmentedControl(
                labels: ["Go 订阅", "Zen 余额"],
                trackingMode: .selectOne,
                target: self,
                action: #selector(openCodeModeChanged)
            )
            control.selectedSegment = startZen ? 1 : 0
            control.translatesAutoresizingMaskIntoConstraints = false
            rows.append(control)
            segmented = control

            let go = NSStackView()
            go.orientation = .vertical
            go.alignment = .leading
            go.spacing = 12
            go.addArrangedSubview(fieldGroup(title: "Go API Key", key: "providers.opencode.apiKey",
                                             placeholder: "sk-...", secure: true))
            goGroup = go
            go.isHidden = startZen
            rows.append(go)

            let zen = NSStackView()
            zen.orientation = .vertical
            zen.alignment = .leading
            zen.spacing = 12
            zen.addArrangedSubview(fieldGroup(title: "Console Cookie（__Host-console_session）",
                                              key: "providers.opencode.cookie",
                                              placeholder: "粘贴 Zen Cookie", secure: true))
            zen.addArrangedSubview(fieldGroup(title: "Workspace ID（可选）", key: "providers.opencode.workspaceId",
                                              placeholder: "wrk_...，留空自动获取", secure: false))
            zenGroup = zen
            zen.isHidden = !startZen
            rows.append(zen)
        case "workbuddy":
            let tokenField = fieldGroup(title: "Access Token", key: "providers.workbuddy.token",
                                        placeholder: "eyJ... 或 Bearer eyJ...", secure: true)
            let uidField = fieldGroup(title: "UID（可选）", key: "providers.workbuddy.uid",
                                      placeholder: "留空自动识别", secure: false)
            let steps = wrappingLabel(workbuddyManualSteps(), size: 10.5, color: Theme.tertiary, width: 450)
            return card([tokenField, uidField, steps])
        case "doubao":
            let cookieField = fieldGroup(title: "豆包 Cookie", key: "providers.doubao.cookie",
                                         placeholder: "sessionid=...; sessionid_ss=...", secure: true)
            let steps = wrappingLabel(doubaoManualSteps(), size: 10.5, color: Theme.tertiary, width: 450)
            return card([cookieField, steps])
        default:
            break
        }

        return card(rows)
    }

    private func infoCard() -> NSView {
        var rows: [NSView] = []
        let status = label(automaticDescription(), size: 11.5, color: Theme.secondary)
        status.maximumNumberOfLines = 3
        status.lineBreakMode = .byWordWrapping
        status.preferredMaxLayoutWidth = 450
        rows.append(status)

        if providerID == "codex" {
            let auth = label(codexAuthSummary(), size: 10.5, color: Theme.tertiary)
            auth.maximumNumberOfLines = 2
            auth.lineBreakMode = .byTruncatingMiddle
            rows.append(auth)

            if let error = codexCurrentError() {
                let errorLabel = label(ProviderErrorText.display(error), size: 10.5, color: Theme.warning)
                errorLabel.maximumNumberOfLines = 2
                errorLabel.lineBreakMode = .byWordWrapping
                errorLabel.preferredMaxLayoutWidth = 450
                rows.append(errorLabel)
            }

            let importButton = codexLinkButton("导入 auth.json", action: #selector(importCodexAuth))
            let loginButton = codexLinkButton("复制 codex login", action: #selector(copyCodexLogin))
            let browserButton = codexLinkButton("打开 ChatGPT", action: #selector(openPage))
            let actions = NSStackView(views: [importButton, loginButton, browserButton])
            actions.orientation = .horizontal
            actions.alignment = .centerY
            actions.spacing = 12
            rows.append(actions)
        }

        if providerID == "trae" {
            let popup = NSPopUpButton()
            popup.bezelStyle = .texturedRounded
            for (code, title) in ProviderRegistry.traeEditions {
                popup.addItem(withTitle: title)
                popup.lastItem?.representedObject = code
            }
            let current = service.config.string("providers.trae.edition", default: "cn")
            if let index = popup.itemArray.firstIndex(where: { ($0.representedObject as? String) == current }) {
                popup.selectItem(at: index)
            }
            popup.font = .systemFont(ofSize: 12)
            popup.translatesAutoresizingMaskIntoConstraints = false
            popup.widthAnchor.constraint(equalToConstant: 240).isActive = true
            traePopup = popup
            let row = NSStackView(views: [label("版本", size: 10.5, color: Theme.secondary), popup])
            row.orientation = .horizontal
            row.alignment = .centerY
            row.spacing = 10
            rows.append(row)
        }

        return card(rows)
    }

    private func footer() -> NSView {
        statusLabel.font = .systemFont(ofSize: 10.5)
        statusLabel.textColor = Theme.secondary
        statusLabel.maximumNumberOfLines = 2
        statusLabel.lineBreakMode = .byWordWrapping
        statusLabel.isHidden = true

        let paste = NSButton(title: "从剪贴板粘贴", target: self, action: #selector(pasteFromClipboard))
        paste.bezelStyle = .inline
        paste.isBordered = false
        paste.font = .systemFont(ofSize: 10.5)
        paste.contentTintColor = Theme.secondary

        saveButton.title = isAutomaticProvider ? "重新检测" : "保存并验证"
        saveButton.bezelStyle = .rounded
        saveButton.controlSize = .large
        saveButton.bezelColor = Theme.accent
        saveButton.target = self
        saveButton.action = #selector(saveAndVerify)

        let buttons = NSStackView(views: isAutomaticProvider ? [saveButton] : [paste, saveButton])
        buttons.orientation = .horizontal
        buttons.alignment = .centerY
        buttons.spacing = 16

        let column = NSStackView(views: [statusLabel, buttons])
        column.orientation = .vertical
        column.alignment = .centerX
        column.spacing = 10
        return column
    }

    private func fieldGroup(title: String, key: String, placeholder: String, secure: Bool) -> NSView {
        let titleLabel = label(title, size: 10.5, color: Theme.secondary)
        let field: NSTextField = secure ? NSSecureTextField() : NSTextField()
        field.font = .monospacedSystemFont(ofSize: 11.5, weight: .regular)
        let stored = service.config.string(key)
        field.placeholderString = secure && !stored.isEmpty ? "已保存，留空保留" : placeholder
        field.stringValue = secure ? "" : stored
        field.setAccessibilityLabel(title)
        field.translatesAutoresizingMaskIntoConstraints = false
        field.heightAnchor.constraint(equalToConstant: 26).isActive = true
        fields[key] = field

        let group = NSStackView(views: [titleLabel, field])
        group.orientation = .vertical
        group.alignment = .leading
        group.spacing = 5
        group.translatesAutoresizingMaskIntoConstraints = false
        field.widthAnchor.constraint(equalTo: group.widthAnchor).isActive = true
        return group
    }

    private func card(_ rows: [NSView]) -> NSView {
        let box = ThemedSurfaceView()
        box.wantsLayer = true
        box.surfaceColor = Theme.surface
        box.surfaceBorderColor = NSColor.separatorColor.withAlphaComponent(0.12)
        box.surfaceBorderWidth = 1
        box.layer?.cornerRadius = 12
        box.layer?.cornerCurve = .continuous
        box.translatesAutoresizingMaskIntoConstraints = false

        let inner = NSStackView(views: rows)
        inner.orientation = .vertical
        inner.alignment = .leading
        inner.spacing = 14
        inner.translatesAutoresizingMaskIntoConstraints = false
        box.addSubview(inner)
        NSLayoutConstraint.activate([
            inner.topAnchor.constraint(equalTo: box.topAnchor, constant: 16),
            inner.bottomAnchor.constraint(equalTo: box.bottomAnchor, constant: -16),
            inner.leadingAnchor.constraint(equalTo: box.leadingAnchor, constant: 18),
            inner.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -18),
        ])
        for row in rows {
            row.widthAnchor.constraint(equalTo: inner.widthAnchor).isActive = true
        }
        return box
    }

    private func codexLinkButton(_ title: String, action: Selector) -> NSButton {
        let button = NSButton(title: title, target: self, action: action)
        button.bezelStyle = .inline
        button.isBordered = false
        button.font = .systemFont(ofSize: 10.5, weight: .medium)
        button.contentTintColor = Theme.accent
        return button
    }

    private func codexAuthPath() -> URL {
        let home = FileManager.default.homeDirectoryForCurrentUser
        let store = AccountStore(config: service.config)
        let active = store.activeAccount(for: "codex")?.credentials ?? [:]
        let expand = { (raw: String) -> String in
            if raw == "~" { return home.path }
            if raw.hasPrefix("~/") { return home.appendingPathComponent(String(raw.dropFirst(2))).path }
            return raw
        }
        if let raw = active["authPath"], !raw.isEmpty {
            return URL(fileURLWithPath: expand(raw))
        }
        if let raw = active["codexHome"], !raw.isEmpty {
            return URL(fileURLWithPath: expand(raw)).appendingPathComponent("auth.json")
        }
        return home.appendingPathComponent(".codex/auth.json")
    }

    private func codexAuthSummary() -> String {
        let path = codexAuthPath().path
        guard FileManager.default.fileExists(atPath: path),
              let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let tokens = object["tokens"] as? [String: Any],
              let access = tokens["access_token"] as? String,
              !access.isEmpty
        else {
            return "登录态：未找到 \(path)"
        }
        return "登录态：已找到（\(path)）"
    }

    private func codexCurrentError() -> String? {
        guard let provider = service.snapshot?.providers.first(where: { $0.id == "codex" }) else { return nil }
        return provider.error ?? provider.detail
    }

    @objc private func importCodexAuth() {
        guard let window else { return }
        let panel = NSOpenPanel()
        panel.title = "选择 Codex auth.json"
        panel.message = "验证成功后导入至 " + codexAuthPath().path + "，原文件保留备份。"
        panel.allowedContentTypes = [.json]
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.beginSheetModal(for: window) { [weak self] response in
            guard let self, response == .OK, let source = panel.url else { return }
            guard let data = try? Data(contentsOf: source),
                  let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let tokens = object["tokens"] as? [String: Any],
                  let access = tokens["access_token"] as? String,
                  !access.isEmpty
            else {
                self.showStatus("不是有效的 Codex auth.json", color: Theme.danger)
                return
            }
            let destination = self.codexAuthPath()
            let original = try? Data(contentsOf: destination)
            let selection = self.service.config.string("providers.codex.selectionRevision")
            let revision = UUID()
            self.validationRevision = revision
            self.showStatus("正在验证候选登录文件…", color: Theme.secondary)
            self.service.verify(provider: "codex", candidate: ["enabled": true, "authPath": source.path]) { [weak self] result in
                guard let self, self.validationRevision == revision else { return }
                guard case .success(let status) = result, status.isUsable,
                      self.codexAuthPath() == destination,
                      self.service.config.string("providers.codex.selectionRevision") == selection,
                      (try? Data(contentsOf: destination)) == original,
                      (try? Data(contentsOf: source)) == data else {
                    self.showStatus("登录文件验证失败或账户已变更，原文件已保留", color: Theme.danger)
                    return
                }
                do {
                    try Self.installVerifiedLogin(data, at: destination) {
                        try self.service.config.withRollback {
                            self.service.config.set("providers.codex.quotaRevision", UUID().uuidString)
                            try self.service.config.save()
                        }
                    }
                    self.showStatus("✓ 已导入验证通过的登录文件", color: Theme.success)
                    self.onSaved()
                } catch {
                    self.showStatus("导入失败，请检查文件和备份的写入权限", color: Theme.danger)
                }
            }
        }
    }

    static func installVerifiedLogin(_ data: Data, at destination: URL, commit: () throws -> Void = {}) throws {
        let fm = FileManager.default
        let parent = destination.deletingLastPathComponent()
        try fm.createDirectory(at: parent, withIntermediateDirectories: true)
        let staging = parent.appendingPathComponent(".agent-quota-" + UUID().uuidString, isDirectory: true)
        try fm.createDirectory(at: staging, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        defer { try? fm.removeItem(at: staging) }
        func stage(_ contents: Data, name: String) throws -> URL {
            let file = staging.appendingPathComponent(name)
            try contents.write(to: file)
            try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
            return file
        }
        func replace(_ file: URL, _ target: URL) throws {
            guard rename(file.path, target.path) == 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        }
        let next = try stage(data, name: "candidate")
        let backup = destination.appendingPathExtension("agent-quota.bak")
        var rollback: URL?
        var earlierBackup: URL?
        if fm.fileExists(atPath: destination.path) {
            let previous = try Data(contentsOf: destination)
            if previous == data { return }
            rollback = try stage(previous, name: "original")
            if fm.fileExists(atPath: backup.path) {
                earlierBackup = try stage(Data(contentsOf: backup), name: "prior-backup")
            }
            try replace(try stage(previous, name: "backup"), backup)
        }
        do {
            try replace(next, destination)
            do { try commit() }
            catch {
                if let rollback { try replace(rollback, destination) } else { try fm.removeItem(at: destination) }
                throw error
            }
        } catch {
            if let earlierBackup { try replace(earlierBackup, backup) }
            else if rollback != nil { try fm.removeItem(at: backup) }
            throw error
        }
    }

    @objc private func copyCodexLogin() {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString("codex login", forType: .string)
        showStatus("已复制：codex login", color: Theme.secondary)
    }

    private func resizeWindowToFit() {
        guard let window else { return }
        container.layoutSubtreeIfNeeded()
        stack.layoutSubtreeIfNeeded()
        let height = min(720, max(280, stack.fittingSize.height + 48))
        window.setContentSize(NSSize(width: 560, height: height))
        container.setFrameSize(NSSize(width: 560, height: height))
        container.layoutSubtreeIfNeeded()
    }

    // MARK: - 文案

    private func actionDescription() -> String {
        switch providerID {
        case "claude":
            return "自动读取本机 Claude Code 登录态；也可以手动粘贴 OAuth Access Token。"
        case "deepseek":
            return "在 DeepSeek 开放平台创建一个 API key，粘贴到下方即可查询余额。"
        case "workbuddy":
            return "在 WorkBuddy 中获取 access token 后粘贴到下方。"
        case "opencode":
            return startZen
                ? "Zen 余额：点「登录并自动获取」→ 登录 opencode.ai，自动抓取 __Host-console_session 和 workspaceId。"
                : "Go 订阅：在 opencode.ai 创建 API Key 填到下方；也可以切到 Zen 余额用网页登录自动抓取。"
        default:
            return ""
        }
    }

    private func primaryActionTitle() -> String {
        switch providerID {
        case "claude": return "打开 Claude"
        case "deepseek": return "打开 API Keys 页面"
        case "workbuddy": return "打开 WorkBuddy"
        case "opencode": return startZen ? "登录并自动获取" : "打开 opencode.ai"
        case "doubao": return "打开豆包网页"
        default: return "打开页面"
        }
    }

    private func automaticDescription() -> String {
        switch providerID {
        case "claude":
            return "Claude Code 使用 OAuth 登录态。优先读取 macOS 钥匙串中的 Claude Code 凭据，其次读取 ~/.claude/.credentials.json。"
        case "codex":
            return "Codex 使用 OAuth 登录态，不使用 API Key。可导入 ~/.codex/auth.json，或复制命令运行 codex login 重新登录。"
        case "trae":
            return "读取本机 Trae 登录态。"
        case "workbuddy":
            return "读取 WorkBuddy 本机登录态。"
        default:
            return ""
        }
    }

    private func workbuddyManualSteps() -> String {
        """
        在 WorkBuddy 中复制 access token 后粘贴；网页版可在 F12 → 网络（Network）→ 请求头里找到 Authorization。
        """
    }

    private func doubaoManualSteps() -> String {
        """
        1. 在豆包网页版或客户端登录个人账号。
        2. 用浏览器开发者工具 → Application → Cookies → doubao.com，复制 sessionid 和 sessionid_ss，拼成 `sessionid=...; sessionid_ss=...`。
        3. 粘贴后保存并验证；签到接口只支持个人账号，工作/企业账号可能没有每日签到活动。
        """
    }

    // MARK: - 动作

    @objc private func primaryAction() {
        switch providerID {
        case "workbuddy":
            openWorkBuddyApp()
        case "opencode":
            if startZen { startAutoLogin() } else { openPage() }
        default:
            openPage()
        }
    }

    @objc private func startAutoLogin() {
        let kind: WebLoginWindowController.Kind = providerID == "workbuddy" ? .workbuddy : .opencode
        let controller = WebLoginWindowController(kind: kind, service: service) { [weak self] credential, secondary in
            self?.applyCredential(credential, secondary: secondary)
        }
        controller.onClose = { [weak self, weak controller] in
            guard let self, let controller else { return }
            self.loginWindows.removeAll { $0 === controller }
        }
        loginWindows.append(controller)
        controller.showWindow(nil)
        controller.window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func applyCredential(_ credential: String, secondary: String?) {
        if providerID == "workbuddy" {
            fields["providers.workbuddy.token"]?.stringValue = credential
            if let secondary { fields["providers.workbuddy.uid"]?.stringValue = secondary }
        } else {
            fields["providers.opencode.cookie"]?.stringValue = credential
            if let secondary { fields["providers.opencode.workspaceId"]?.stringValue = secondary }
            segmented?.selectedSegment = 1
            openCodeModeChanged()
        }
        showStatus("✓ 已自动获取并保存", color: Theme.success)
        onSaved()
    }

    private func openWorkBuddyApp() {
        guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.tencent.workbuddy.mac") else {
            openPage()
            return
        }
        NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration())
    }

    private var currentPage: String? {
        if providerID == "opencode" && !startZen { return "https://opencode.ai/go" }
        return openURLs[providerID]
    }

    @objc private func openPage() {
        guard let urlString = currentPage, let url = URL(string: urlString) else { return }
        NSWorkspace.shared.open(url)
    }

    @objc private func copySteps() {
        let url = currentPage ?? ""
        let text = stepsText() + "\n\n页面：\(url)"
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
        showStatus("步骤已复制", color: Theme.secondary)
    }

    private func stepsText() -> String {
        switch providerID {
        case "deepseek":
            return "1. 打开 DeepSeek 开放平台并登录。\n2. API keys → 创建 API key，复制 sk- 开头的字符串。\n3. 粘贴到下方，点「保存并验证」。"
        case "workbuddy":
            return workbuddyManualSteps()
        case "opencode":
            return "Go 订阅：在 opencode.ai 创建 API Key 填入。\nZen 余额：登录 opencode.ai 后点「登录并自动获取」。"
        case "doubao":
            return doubaoManualSteps()
        case "claude":
            return "自动读取 Claude Code 登录态；过期后运行 claude 重新登录。"
        case "codex":
            return "自动读取 ~/.codex/auth.json；过期后打开 ChatGPT 重登。"
        case "trae":
            return "自动读取本机 Trae 登录态；失败时确认 Trae 已登录或切换版本。"
        default:
            return ""
        }
    }

    @objc private func toggleManual() {
        guard let manualGroup else { return }
        manualGroup.isHidden.toggle()
        if !manualGroup.isHidden { QuotaMotion.show(manualGroup, offset: 2) }
        manualToggle?.title = manualGroup.isHidden ? "手动填写 Token / 查看 F12 步骤" : "收起手动填写"
        resizeWindowToFit()
    }

    @objc private func pasteFromClipboard() {
        pasteCredential(from: .general)
    }

    func pasteCredential(from board: NSPasteboard) {
        guard var text = board.string(forType: .string), !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            showStatus("剪贴板中没有可粘贴的文本", color: Theme.warning)
            return
        }
        text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.lowercased().hasPrefix("bearer ") {
            text = String(text.dropFirst(7)).trimmingCharacters(in: .whitespaces)
        }
        let key: String
        switch providerID {
        case "claude": key = "providers.claude.token"
        case "deepseek": key = "providers.deepseek.apiKey"
        case "workbuddy": key = "providers.workbuddy.token"
        case "doubao": key = "providers.doubao.cookie"
        case "opencode":
            key = (segmented?.selectedSegment ?? 0) == 0
                ? "providers.opencode.apiKey"
                : "providers.opencode.cookie"
        default: return
        }
        if providerID == "workbuddy", manualGroup?.isHidden == true {
            manualGroup?.isHidden = false
            manualToggle?.title = "收起手动填写"
            resizeWindowToFit()
        }
        guard !text.isEmpty else { showStatus("剪贴板中没有可粘贴的文本", color: Theme.warning); return }
        fields[key]?.stringValue = text
        showStatus("已从剪贴板粘贴", color: Theme.secondary)
    }

    @objc private func openCodeModeChanged() {
        let goMode = (segmented?.selectedSegment ?? 0) == 0
        startZen = !goMode
        actionText?.stringValue = actionDescription()
        actionButton?.title = primaryActionTitle()
        browserButton?.isHidden = goMode
        let wasGoHidden = goGroup?.isHidden ?? true
        let wasZenHidden = zenGroup?.isHidden ?? true
        if goMode {
            goGroup?.isHidden = false
            if wasGoHidden, let goGroup { QuotaMotion.show(goGroup, offset: 0) }
            zenGroup?.isHidden = true
        } else {
            zenGroup?.isHidden = false
            if wasZenHidden, let zenGroup { QuotaMotion.show(zenGroup, offset: 0) }
            goGroup?.isHidden = true
        }
        resizeWindowToFit()
    }

    private func showStatus(_ text: String, color: NSColor) {
        statusLabel.isHidden = false
        statusLabel.stringValue = text
        statusLabel.textColor = color
        resizeWindowToFit()
    }

    @objc private func saveAndVerify() {
        let config = service.config
        let prefix = "providers.\(providerID)."
        var changed: [String: String] = [:]
        for (key, field) in fields {
            // 空白表示“保留原值”，避免打开配置页点保存就把已有密钥清空。
            let value = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !value.isEmpty || key.hasSuffix(".workspaceId") || key.hasSuffix(".uid") else { continue }
            if providerID == "opencode" && ((startZen && key.hasSuffix(".apiKey")) || (!startZen && !key.hasSuffix(".apiKey"))) { continue }
            if key.hasPrefix(prefix) { changed[String(key.dropFirst(prefix.count))] = value }
        }
        if providerID == "opencode" {
            changed["mode"] = startZen ? "zen" : "go"
        }
        if providerID == "trae", let popup = traePopup {
            let edition = popup.selectedItem?.representedObject as? String ?? "cn"
            changed["edition"] = edition
        }
        var candidate = config.dictionary("providers." + providerID) ?? [:]
        let accountID = AccountStore(config: config).activeAccountID(for: providerID)
        for (key, value) in changed { candidate[key] = value }

        let revision = UUID()
        validationRevision = revision
        let draft = fields.mapValues(\.stringValue)
        let mode = startZen
        let edition = traePopup?.indexOfSelectedItem
        let selection = config.string(prefix + "selectionRevision")
        let sourceRevision = config.string(prefix + "quotaRevision")
        candidate["enabled"] = true
        showStatus("正在验证…", color: Theme.secondary)
        saveButton.isEnabled = false
        service.verify(provider: providerID, candidate: candidate) { [weak self] result in
            guard let self, self.validationRevision == revision else { return }
            self.saveButton.isEnabled = true
            guard self.fields.mapValues(\.stringValue) == draft, self.startZen == mode,
                  self.traePopup?.indexOfSelectedItem == edition,
                  config.string(prefix + "selectionRevision") == selection,
                  config.string(prefix + "quotaRevision") == sourceRevision else {
                self.showStatus("输入或当前账户已变更，请重新验证", color: Theme.warning)
                return
            }
            switch result {
            case .success(let status):
                if status.status == "ok" || status.status == "warn" {
                    let store = AccountStore(config: config)
                    guard store.activeAccountID(for: self.providerID) == accountID else {
                        self.showStatus("当前账户已变更，请重新验证", color: Theme.warning)
                        return
                    }
                    do {
                        try config.withRollback {
                            if changed.contains(where: { key, value in
                                config.string(prefix + key) != value
                            }) { config.set(prefix + "quotaRevision", UUID().uuidString) }
                            for (key, value) in changed { config.set(prefix + key, value) }
                            if !changed.isEmpty, var active = store.activeAccount(for: self.providerID), !active.isLegacy {
                                active.credentials.merge(changed) { _, new in new }
                                try store.updateAccount(active, for: self.providerID)
                            } else if !changed.isEmpty { try config.save() }
                        }
                    } catch {
                        self.showStatus("配置保存失败", color: Theme.danger)
                        return
                    }
                    if self.providerID == "doubao", changed["cookie"] != nil {
                        // 换号后旧账号的 inactive/失败结果不能继续算今天已完成。
                        config.set("checkin.results.doubao", "")
                        config.set("checkin.lastDate", "")
                        config.set("checkin.lastSummary", "")
                        config.set("checkin.resultDate", "")
                        try? config.save()
                    }
                    let value = status.primaryMetric.map(status.valueText) ?? status.detail ?? "已连接"
                    self.showStatus("✓ 已连接 · \(value)", color: status.status == "warn" ? Theme.warning : Theme.success)
                    self.onSaved()
                } else {
                    let summary = ProviderErrorText.display(status.error ?? status.detail)
                    self.showStatus("✗ " + summary, color: Theme.danger)
                }
            case .failure(let error):
                self.showStatus("✗ " + error.localizedDescription, color: Theme.danger)
            }
        }
    }

    override func showWindow(_ sender: Any?) {
        super.showWindow(sender)
        let currentStatus = service.snapshot?.providers.first(where: { $0.id == providerID })?.status
        _ = currentStatus
    }

    func windowWillClose(_ notification: Notification) {
        validationRevision = UUID()
        saveButton.isEnabled = true
        onClose?()
    }
}
