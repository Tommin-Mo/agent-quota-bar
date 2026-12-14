import AppKit

// MARK: - 弹出面板

final class ThemedRootView: ThemedSurfaceView {
    var onAppearanceChange: (() -> Void)?

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        onAppearanceChange?()
    }
}

final class QuotaPopoverViewController: NSViewController {
    private let service: QuotaService
    var onConfigure: ((String) -> Void)?
    var onOpenSettings: (() -> Void)?
    var onSelectServices: (() -> Void)?
    var onRefresh: (() -> Void)?
    var onCheckin: (() -> Void)?
    var onHistory: (() -> Void)?
    var onToggleAppearance: (() -> Void)?
    var onReorder: (([String]) -> Void)?

    private let root = ThemedRootView()
    private let titleLabel = ThemedLabel(labelWithString: "额度概览")
    private let subtitleLabel = ThemedLabel(labelWithString: "")
    private let masthead = ThemedSurfaceView()
    private let footer = NSStackView()
    private let pager = NSStackView()
    private let pageLabel = NSTextField(labelWithString: "")
    private let previousPage = ThemeButton()
    private let nextPage = ThemeButton()
    private var pageIndex = 0
    private var pageAnchor: String?
    var availableHeight: CGFloat = 720 { didSet { if isViewLoaded && !rowsStack.arrangedSubviews.isEmpty { updatePreferredSize() } } }
    private let rowsStack = NSStackView()
    private let footerLabel = NSTextField(labelWithString: "")
    private let headerActions = NSStackView()
    private var headerInset: NSLayoutConstraint?
    private let themeButton = HeaderIconButton(symbol: "moon")
    private let refreshButton = HeaderIconButton(symbol: "arrow.clockwise")
    private let checkinButton = HeaderIconButton(symbol: "checkmark.circle")
    private var checkinDone = false
    private var checkinDetailText = ""
    private var checkinRunning = false
    private var expandedID: String?
    private var lastSnapshot: QuotaSnapshot?
    private var lastError: String?
    private var lastRefreshing = false
    private var lastOffline = false
    private var lastReportedPreferredSize: NSSize = .zero
    private let spinner = NSProgressIndicator()
    private var refreshDelay: DispatchWorkItem?
    private var showingRefreshMark = false
    private var panelVisible = false
    private let headerHint = HeaderHint()
    private var draggingRow: ProviderRowView?
    private var dragStart: Int?
    private var lastRowOrderSignature = ""
    private var renderedProviders: [ProviderStatus] = []
    private var lastRowRenderSignature = ""

    /// 单个服务卡片的成本行（如 OpenCode）：由 AppDelegate/CostStore 读取
    /// `ProviderStatus` 的可选嵌套 `cost` 后返回文本；nil 表示该卡片不显示成本行。
    var providerCostTextProvider: ((ProviderStatus) -> String?)? {
        didSet {
            if let snapshot = lastSnapshot {
                update(
                    snapshot: snapshot,
                    error: lastError,
                    isRefreshing: lastRefreshing,
                    isOffline: lastOffline
                )
            }
        }
    }

    /// NSPopover 不会持续跟随 preferredContentSize；AppDelegate 可消费此回调/通知，
    /// 在面板已展开且内容高度变化时同步 popover.contentSize。
    var onPreferredContentSizeChange: ((NSSize) -> Void)?
    static let preferredContentSizeChanged = Notification.Name("AgentQuotaBar.popoverPreferredSizeChanged")

    init(service: QuotaService) {
        self.service = service
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() {
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(updateRefreshMark),
            name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
        root.onAppearanceChange = { [weak self] in
            guard let self, self.view.window != nil else { return }
            self.refreshAppearance()
        }
        root.isWindowCanvas = true
        root.wantsLayer = true
        root.surfaceColor = Theme.surface
        root.frame = NSRect(x: 0, y: 0, width: 380, height: 520)

        titleLabel.stringValue = "额度概览"
        titleLabel.themeFont = { Theme.headingFont(size: Theme.design == .claude ? 25 : 19, weight: .bold) }
        titleLabel.tracking = Theme.design == .original ? 0.2 : 0
        titleLabel.refreshThemeFont()
        titleLabel.textColor = Theme.text

        subtitleLabel.themeFont = { Theme.bodyFont(size: 11, weight: .regular) }
        subtitleLabel.tracking = Theme.design == .original ? 0.2 : 0
        subtitleLabel.refreshThemeFont()
        subtitleLabel.textColor = Theme.secondary
        subtitleLabel.isHidden = true
        subtitleLabel.lineBreakMode = .byTruncatingTail
        subtitleLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        subtitleLabel.widthAnchor.constraint(lessThanOrEqualToConstant: 150).isActive = true

        let titles = NSStackView(views: [titleLabel, subtitleLabel])
        titles.orientation = .vertical
        titles.alignment = .leading
        titles.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        titles.spacing = 1
        titles.detachesHiddenViews = true

        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false
        spinner.translatesAutoresizingMaskIntoConstraints = false
        refreshButton.addSubview(spinner)
        NSLayoutConstraint.activate([
            spinner.widthAnchor.constraint(equalToConstant: 15), spinner.heightAnchor.constraint(equalToConstant: 15),
            spinner.centerXAnchor.constraint(equalTo: refreshButton.centerXAnchor),
            spinner.centerYAnchor.constraint(equalTo: refreshButton.centerYAnchor)
        ])

        themeButton.target = self
        themeButton.action = #selector(themeTapped)
        themeButton.toolTip = "切换明暗"
        themeButton.setIconAccessibilityLabel("切换明暗外观")

        checkinButton.target = self
        checkinButton.action = #selector(checkinTapped)
        checkinButton.toolTip = "一键签到 Trae / WorkBuddy"
        checkinButton.setIconAccessibilityLabel("一键签到 Trae 和 WorkBuddy")

        refreshButton.target = self
        refreshButton.action = #selector(refreshTapped)
        refreshButton.toolTip = "立即刷新"
        refreshButton.setIconAccessibilityLabel("立即刷新")
        let history = iconButton("calendar", tooltip: "用量历史", action: #selector(historyTapped))
        let gear = iconButton("gearshape", tooltip: "设置", action: #selector(settingsTapped))

        headerActions.orientation = .horizontal
        headerActions.alignment = .centerY
        headerActions.spacing = 3
        headerActions.translatesAutoresizingMaskIntoConstraints = false
        for button in [checkinButton, history, themeButton, refreshButton, gear] { headerActions.addArrangedSubview(button) }

        let headerSpacer = NSView()
        headerSpacer.setContentHuggingPriority(NSLayoutConstraint.Priority(1), for: .horizontal)

        // 刷新状态放在 subtitle；不把空 spinner 留在 header 里，避免静止时出现灰点。
        let actions = ThemedSurfaceView()
        actions.wantsLayer = true
        actions.layer?.cornerRadius = 18
        actions.isNavigationSurface = true
        actions.surfaceColor = .clear
        actions.addSubview(headerActions)
        NSLayoutConstraint.activate([
            headerActions.leadingAnchor.constraint(equalTo: actions.leadingAnchor, constant: 5),
            headerActions.trailingAnchor.constraint(equalTo: actions.trailingAnchor, constant: -5),
            headerActions.topAnchor.constraint(equalTo: actions.topAnchor, constant: 2),
            headerActions.bottomAnchor.constraint(equalTo: actions.bottomAnchor, constant: -2)
        ])
        let header = NSStackView(views: [titles, headerSpacer, actions])
        header.orientation = .horizontal
        header.alignment = .centerY
        header.spacing = 8
        header.detachesHiddenViews = true
        header.translatesAutoresizingMaskIntoConstraints = false

        rowsStack.orientation = .vertical
        rowsStack.alignment = .leading
        rowsStack.spacing = 0
        rowsStack.translatesAutoresizingMaskIntoConstraints = false

        footerLabel.font = .systemFont(ofSize: 10)
        footerLabel.textColor = Theme.tertiary
        footerLabel.lineBreakMode = .byTruncatingTail
        footerLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        footerLabel.widthAnchor.constraint(lessThanOrEqualToConstant: 260).isActive = true

        let footerSpacer = NSView()
        footerSpacer.setContentHuggingPriority(NSLayoutConstraint.Priority(1), for: .horizontal)

        for (button, title, icon) in [(previousPage, "上一页服务", "chevron.left"), (nextPage, "下一页服务", "chevron.right")] {
            button.image = NSImage(systemSymbolName: icon, accessibilityDescription: title)
            button.imagePosition = .imageOnly
            button.bezelStyle = .rounded
            button.setAccessibilityLabel(title)
            button.target = self
            button.action = #selector(changePage(_:))
            button.widthAnchor.constraint(equalToConstant: 30).isActive = true
        }
        pageLabel.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        [previousPage, pageLabel, nextPage].forEach { pager.addArrangedSubview($0) }
        pager.spacing = 6
        pager.isHidden = true
        [footerLabel, footerSpacer, pager].forEach { footer.addArrangedSubview($0) }
        footer.orientation = .horizontal
        footer.alignment = .centerY
        footer.spacing = 6
        footer.distribution = .fill
        footer.translatesAutoresizingMaskIntoConstraints = false

        masthead.wantsLayer = true
        masthead.layer?.cornerRadius = 12
        masthead.surfaceColor = .clear
        masthead.layer?.cornerCurve = .continuous
        masthead.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(masthead)
        masthead.addSubview(header)
        root.addSubview(rowsStack)
        root.addSubview(footer)

        let inset = header.leadingAnchor.constraint(equalTo: masthead.leadingAnchor, constant: 2)
        headerInset = inset
        NSLayoutConstraint.activate([
            masthead.topAnchor.constraint(equalTo: root.topAnchor, constant: 6),
            masthead.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 10),
            masthead.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -10),
            header.topAnchor.constraint(equalTo: masthead.topAnchor, constant: 8),
            header.bottomAnchor.constraint(equalTo: masthead.bottomAnchor, constant: -8),
            inset,
            header.trailingAnchor.constraint(equalTo: masthead.trailingAnchor, constant: -8),


            rowsStack.topAnchor.constraint(equalTo: masthead.bottomAnchor, constant: 2),
            rowsStack.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 12),
            rowsStack.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),

            footer.topAnchor.constraint(greaterThanOrEqualTo: rowsStack.bottomAnchor, constant: 8),
            footer.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 12),
            footer.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),
            footer.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -10),
        ])

        root.addSubview(headerHint)
        for case let button as HeaderIconButton in headerActions.arrangedSubviews {
            button.hintText = button.toolTip ?? ""
            button.toolTip = nil
            button.onHover = { [weak self] hovered in self?.headerHint.track(hovered) }
        }
        view = root
        preferredContentSize = NSSize(width: 380, height: 520)
        refreshAppearance()
    }

    func refreshAppearance() {
        if let target = NSApp.appearance {
            if view.window?.appearance?.name != target.name {
                view.window?.appearance = target
            }
        } else if view.window?.appearance != nil {
            view.window?.appearance = nil
        }
        if let snapshot = lastSnapshot {
            update(
                snapshot: snapshot,
                error: lastError,
                isRefreshing: lastRefreshing,
                isOffline: lastOffline
            )
        }
        headerInset?.constant = 2
        updateListSurface()
        Theme.refreshViews(view)
        titleLabel.font = Theme.headingFont(size: Theme.design == .claude ? 25 : 19, weight: .bold)
        root.surfaceColor = Theme.design == .original ? Theme.surface : Theme.background
        titleLabel.textColor = Theme.text
        subtitleLabel.textColor = Theme.secondary
        footerLabel.textColor = Theme.tertiary.resolvedForAppearance()
        let dark = Theme.currentAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        themeButton.symbolName = dark ? "sun.max" : "moon"
        view.needsDisplay = true
    }

    /// 单个服务卡片的成本行：优先外部注入，否则 OpenCode 直接读 CostStore
    /// （嵌套 `ProviderStatus.cost` 优先，缺失时回退本地库）。
    func resolvedCostText(for provider: ProviderStatus) -> String? {
        if let providerCostTextProvider {
            return providerCostTextProvider(provider)
        }
        guard provider.cost != nil || provider.id == CostStore.openCodeProviderID else { return nil }
        return CostStore.shared.summaryText(for: provider, config: service.config)
    }

    func updateCheckin(status: String, detail: String, done: Bool, running: Bool) {
        checkinDone = done
        checkinDetailText = detail
        checkinRunning = running
        // 两个都签完就自动隐藏；运行中保留但禁用，避免重复点击。
        checkinButton.isHidden = done
        checkinButton.isEnabled = !running
        // Do not rebuild every provider row here: AppDelegate calls this right
        // after update(), and a second synchronous rebuild would cancel the
        // value/expand transitions before the first frame can paint.
    }

    @objc private func checkinTapped() {
        onCheckin?()
    }

    @objc private func themeTapped() {
        onToggleAppearance?()
    }

    func update(snapshot: QuotaSnapshot?, error: String?, isRefreshing: Bool, isOffline: Bool = false) {
        let previousSnapshot = lastSnapshot
        let snapshot = snapshot ?? (isRefreshing && !isOffline ? lastSnapshot : nil)
        lastSnapshot = snapshot
        lastError = error
        lastRefreshing = isRefreshing
        lastOffline = isOffline
        subtitleLabel.textColor = Theme.secondary
        refreshButton.isEnabled = !isRefreshing
        refreshButton.hintText = isRefreshing ? "正在刷新…" : "立即刷新"
        refreshButton.setAccessibilityLabel(refreshButton.hintText)
        updateRefreshMark()

        guard let snapshot else {
            clearRows()
            lastRowRenderSignature = ""
            subtitleLabel.isHidden = false
            subtitleLabel.stringValue = isOffline
                ? "网络未连接"
                : (error == nil ? "正在查询…" : "查询失败")
            if isOffline {
                addOfflineBanner()
            } else if let error {
                let label = wrappingLabel(error, size: 11, color: Theme.secondary, width: 310)
                rowsStack.addArrangedSubview(label)
                label.widthAnchor.constraint(equalTo: rowsStack.widthAnchor).isActive = true
            }
            if isOffline {
                footerLabel.stringValue = "⚠︎ 网络未连接，联网后自动刷新"
                footerLabel.textColor = Theme.warning
            } else {
                footerLabel.stringValue = isRefreshing ? "正在查询…" : "尚未刷新"
                footerLabel.textColor = Theme.tertiary
            }
            updatePreferredSize()
            return
        }


        let ordered = orderedProviders(snapshot)
        if isOffline {
            subtitleLabel.stringValue = "离线 · 显示上次数据"
        } else if isRefreshing {
            subtitleLabel.stringValue = "正在刷新…"
        } else if let urgent = snapshot.mostUrgent.first, urgent.riskTier <= 2 {
            // 首屏先回答“谁最紧张”，而不是只报数量；不改变用户固定排序。
            let urgentCount = snapshot.mostUrgent.count
            subtitleLabel.stringValue = urgentCount == 1
                ? snapshot.riskSummary
                : "\(urgentCount) 家服务需关注 · 已显示 \(ordered.count) 项服务"
            subtitleLabel.textColor = urgent.riskTier <= 1 ? Theme.danger : Theme.warning
        } else {
            subtitleLabel.stringValue = ordered.isEmpty ? "" : "已显示 \(ordered.count) 项服务"
            subtitleLabel.textColor = Theme.secondary
        }
        subtitleLabel.isHidden = subtitleLabel.stringValue.isEmpty
        subtitleLabel.toolTip = subtitleLabel.stringValue

        if isOffline {
            footerLabel.stringValue = "⚠︎ 网络未连接，联网后自动刷新"
            footerLabel.textColor = Theme.warning
        } else if let error {
            footerLabel.stringValue = "⚠︎ " + error
            footerLabel.textColor = Theme.warning
        } else {
            footerLabel.stringValue = snapshot.updatedDate.map { "更新于 " + timeText($0) } ?? ""
            footerLabel.textColor = Theme.tertiary
        }

        footerLabel.toolTip = footerLabel.stringValue
        let visibleData = ordered.map { provider in
            var row = provider
            if row.cached != true { row.sampledAt = nil }
            return row
        }
        let style = [String(QuotaStyle.warningPercent), String(QuotaStyle.dangerPercent),
                     QuotaStyle.hex(QuotaStyle.healthyColor), QuotaStyle.hex(QuotaStyle.warningColor),
                     QuotaStyle.hex(QuotaStyle.dangerColor), String(describing: QuotaStyle.creditThresholds.sorted { $0.key < $1.key })]
        let renderSignature = ordered.map { provider in
            let checkin = CheckinService.result(for: provider.id, in: service.config)
            let pace = QuotaPace.evaluate(metric: provider.primaryMetric, sampledAt: provider.sampledAt)
            return [provider.id, pace?.status.title ?? "",
                    checkin, String(UsageTracker.shared.todaySpent(for: provider.id, identity: provider.identity) ?? -1),
                    resolvedCostText(for: provider) ?? ""].joined(separator: ":")
        }.joined(separator: ";") + "|" + Theme.design.rawValue + "|" + style.joined(separator: ",")
        if !rowsStack.arrangedSubviews.isEmpty, visibleData == renderedProviders, renderSignature == lastRowRenderSignature {
            // The minute poll usually only changes sampledAt. Do not rebuild
            // row layers, hover targets, or the expanded detail for that.
            updatePreferredSize()
            return
        }
        clearRows()
        renderedProviders = visibleData
        lastRowRenderSignature = renderSignature
        if ordered.isEmpty {
            let empty = wrappingLabel(
                "当前没有可显示的服务。",
                size: 11,
                color: Theme.secondary,
                width: 310
            )
            rowsStack.addArrangedSubview(empty)
            rowsStack.addArrangedSubview(ThemeButton(title: "选择显示的服务…", target: self, action: #selector(selectServices)))
            empty.widthAnchor.constraint(equalTo: rowsStack.widthAnchor).isActive = true
        }
        let rowSignature = ordered.map(\.id).joined(separator: "|")
        let structureChanged = !lastRowOrderSignature.isEmpty && lastRowOrderSignature != rowSignature
        lastRowOrderSignature = rowSignature
        for provider in ordered {
            let row = ProviderRowView(
                provider: provider,
                expanded: expandedID == provider.id && provider.hasExpandableDetails,
                onToggle: { [weak self] in
                    guard let self else { return }
                    let previous = self.rowPositions()
                    self.pageIndex = 0
                    self.pageAnchor = provider.id
                    self.expandedID = self.expandedID == provider.id ? nil : provider.id
                    for case let row as ProviderRowView in self.rowsStack.arrangedSubviews {
                        row.setExpanded(row.providerID == self.expandedID, animated: true)
                    }
                    self.updatePreferredSize()
                    self.animateRows(from: previous)
                    let button = self.rowsStack.arrangedSubviews.compactMap { $0 as? ProviderRowView }.first { $0.providerID == provider.id }?.toggleButton
                    if let button { button.window?.makeFirstResponder(button) }
                },
                todaySpent: UsageTracker.shared.todaySpent(for: provider.id, identity: provider.identity),
                checkinDone: CheckinService.result(for: provider.id, in: service.config) == "已签到",
                checkinStreak: service.config.int("checkin.workbuddyStreak", default: 0),
                costText: resolvedCostText(for: provider),
                onConfigure: { [weak self] in
                    self?.onConfigure?(provider.id)
                },
                onCheckin: { [weak self] in
                    self?.onCheckin?()
                },
                onStatus: { [weak self] in
                    self?.openServiceStatus(provider.id)
                },
                animateValue: previousSnapshot?.provider(withID: provider.id).map {
                    snapshot.signature(for: $0) != snapshot.signature(for: provider)
                } ?? false
            )
            row.translatesAutoresizingMaskIntoConstraints = false
            rowsStack.addArrangedSubview(row)
            row.widthAnchor.constraint(equalTo: rowsStack.widthAnchor).isActive = true
            let pan = NSPanGestureRecognizer(target: self, action: #selector(handleRowPan(_:)))
            pan.delegate = row
            row.addGestureRecognizer(pan)
        }

        if structureChanged {
            QuotaMotion.reveal(rowsStack, duration: QuotaMotion.standard, offset: 3)
        }
        let headers = rowsStack.arrangedSubviews.compactMap { ($0 as? ProviderRowView)?.summaryHeader }
        if let height = headers.map({ ceil($0.fittingSize.height) }).max() {
            for header in headers {
                header.heightAnchor.constraint(equalToConstant: height).isActive = true
            }
        }

        updatePreferredSize()
    }

    private static func category(for provider: ProviderStatus) -> String {
        provider.category
    }

    static func serviceStatusURL(_ providerID: String) -> URL? {
        let urls = [
            "codex": "https://status.openai.com",
            "opencode": "https://status.opencode.ai",
            "deepseek": "https://status.deepseek.com",
        ]
        return urls[providerID].flatMap(URL.init(string:))
    }

    func openServiceStatus(_ providerID: String) {
        if let url = Self.serviceStatusURL(providerID) {
            NSWorkspace.shared.open(url)
        }
    }

    func expandForSnapshot(_ id: String) {
        guard expandedID != id else { return }
        rowsStack.arrangedSubviews.compactMap { $0 as? ProviderRowView }.first { $0.providerID == id }?.toggleButton.performClick(nil)
    }

    func orderedProviders(_ snapshot: QuotaSnapshot) -> [ProviderStatus] {
        let stored = service.config.stringArray("providerOrder")
        let order = ProviderRegistry.displayOrder(stored)
        var result: [ProviderStatus] = []
        for id in order {
            if !result.contains(where: { $0.id == id }), let provider = snapshot.providers.first(where: { $0.id == id }), provider.status != "disabled" {
                result.append(provider)
            }
        }
        for provider in snapshot.providers where provider.status != "disabled" && !result.contains(where: { $0.id == provider.id }) {
            result.append(provider)
        }
        return result
    }

    private func addOfflineBanner() {
        let banner = wrappingLabel(
            "网络未连接，显示上次数据，联网后自动刷新",
            size: 11,
            color: Theme.warning,
            width: 310
        )
        rowsStack.addArrangedSubview(banner)
        banner.widthAnchor.constraint(equalTo: rowsStack.widthAnchor).isActive = true
    }

    private func rowPositions() -> [ObjectIdentifier: CGFloat] {
        guard panelVisible, !QuotaMotion.reducesMotion else { return [:] }
        view.layoutSubtreeIfNeeded()
        return Dictionary(uniqueKeysWithValues: rowsStack.arrangedSubviews.filter { !$0.isHidden }.map {
            (ObjectIdentifier($0), rowsStack.isFlipped ? $0.frame.minY : rowsStack.bounds.height - $0.frame.maxY)
        })
    }

    private func animateRows(from positions: [ObjectIdentifier: CGFloat]) {
        guard !positions.isEmpty else { return }
        let current = rowPositions()
        for row in rowsStack.arrangedSubviews where row !== draggingRow {
            let id = ObjectIdentifier(row)
            guard let old = positions[id], let new = current[id] else { continue }
            let delta = min(24, max(-24, old - new))
            QuotaMotion.shift(row, by: rowsStack.isFlipped ? delta : -delta)
        }
    }

    @objc private func changePage(_ sender: NSButton) {
        let old = pageIndex
        pageAnchor = nil
        pageIndex += sender === nextPage ? 1 : -1
        updatePreferredSize()
        if pageIndex != old {
            QuotaMotion.page(rowsStack, forward: pageIndex > old)
        }
    }

    private func clearRows() {
        cancelDrag()
        rowsStack.arrangedSubviews.forEach {
            rowsStack.removeArrangedSubview($0)
            $0.removeFromSuperview()
        }
    }

    private func updateListSurface() {
        let visible = rowsStack.arrangedSubviews.compactMap { $0 as? ProviderRowView }.filter { !$0.isHidden }
        let grouped = Theme.design == .glass && !visible.isEmpty
        if grouped { rowsStack.wantsLayer = true }
        rowsStack.layer?.cornerRadius = grouped ? 15 : 0
        rowsStack.layer?.cornerCurve = .continuous
        rowsStack.layer?.masksToBounds = grouped
        rowsStack.layer?.backgroundColor = grouped ? Theme.surface.resolvedCGColor() : nil
        for row in visible { row.showsSeparator = row !== visible.last }
    }

    private func updatePreferredSize() {
        let rows = rowsStack.arrangedSubviews
        for row in rows {
            row.isHidden = false
            (row as? ProviderRowView)?.showDetailRange(nil)
        }
        view.layoutSubtreeIfNeeded()
        let heights = rows.map { ceil($0.fittingSize.height) }
        let total = heights.reduce(0, +) + CGFloat(max(0, rows.count - 1)) * rowsStack.spacing
        let fixed = ceil(masthead.fittingSize.height) + (Theme.design == .glass ? 34 : 40)
        let fullHeight = fixed + ceil(footerLabel.fittingSize.height) + total
        pager.isHidden = fullHeight <= availableHeight || rows.isEmpty
        if !pager.isHidden {
            let budget = availableHeight - fixed - ceil(pager.fittingSize.height)
            var pages: [(rows: [NSView], details: Range<Int>?)] = []
            var used: CGFloat = 0
            for (row, height) in zip(rows, heights) {
                if height > budget, let provider = row as? ProviderRowView,
                   let parts = provider.detailPages(availableHeight: budget, rowHeight: height) {
                    for part in parts { pages.append(([row], part)) }
                    used = budget
                    continue
                }
                if pages.isEmpty || used + rowsStack.spacing + height > budget {
                    pages.append(([], nil))
                    used = 0
                }
                if !pages[pages.count - 1].rows.isEmpty { used += rowsStack.spacing }
                pages[pages.count - 1].rows.append(row)
                used += height
            }
            pageIndex = min(max(0, pageIndex), pages.count - 1)
            if let pageAnchor, !pages[pageIndex].rows.contains(where: { ($0 as? ProviderRowView)?.providerID == pageAnchor }) {
                pageIndex = pages.firstIndex { page in
                    page.rows.contains { ($0 as? ProviderRowView)?.providerID == pageAnchor }
                } ?? 0
            }
            let page = pages[pageIndex]
            pageAnchor = (page.rows.first as? ProviderRowView)?.providerID
            for row in rows {
                row.isHidden = !page.rows.contains(row)
                if !row.isHidden { (row as? ProviderRowView)?.showDetailRange(page.details) }
            }
            pageLabel.stringValue = "\(pageIndex + 1) / \(pages.count)"
            previousPage.isEnabled = pageIndex > 0
            nextPage.isEnabled = pageIndex + 1 < pages.count
        } else {
            pageIndex = 0
            pageAnchor = nil
        }
        updateListSurface()
        let size = NSSize(width: 380, height: pager.isHidden ? min(availableHeight, max(150, fullHeight)) : availableHeight)
        preferredContentSize = size
        view.invalidateIntrinsicContentSize()
        view.setFrameSize(size)
        // NSPopover 在 show 之后不会持续同步 preferredContentSize，这里主动通知一次。
        if abs(size.height - lastReportedPreferredSize.height) > 0.5 {
            lastReportedPreferredSize = size
            onPreferredContentSizeChange?(size)
            NotificationCenter.default.post(
                name: Self.preferredContentSizeChanged,
                object: self,
                userInfo: ["size": NSValue(size: size)]
            )
        }
    }

    private func timeText(_ date: Date) -> String {
        let formatter = DateFormatter()
        formatter.dateFormat = "HH:mm:ss"
        return formatter.string(from: date)
    }

    private func iconButton(_ symbol: String, tooltip: String, action: Selector) -> NSButton {
        let button = HeaderIconButton(symbol: symbol)
        button.target = self
        button.action = action
        button.toolTip = tooltip
        button.setIconAccessibilityLabel(tooltip)
        return button
    }

    // MARK: 拖动排序

    @objc private func handleRowPan(_ recognizer: NSPanGestureRecognizer) {
        guard let row = recognizer.view as? ProviderRowView else { return }
        switch recognizer.state {
        case .began:
            dragStart = rowsStack.arrangedSubviews.firstIndex(of: row)
            draggingRow = row
            row.setDragging(true)
        case .changed:
            reorderIfNeeded(row: row, location: recognizer.location(in: rowsStack))
        case .cancelled, .failed:
            cancelDrag()
        case .ended:
            guard draggingRow === row else { return }
            dragStart = nil
            row.setDragging(false)
            draggingRow = nil
            let order = rowsStack.arrangedSubviews.compactMap { ($0 as? ProviderRowView)?.providerID }
            if !order.isEmpty { onReorder?(order) }
            updatePreferredSize()
        default:
            break
        }
    }

    private func cancelDrag() {
        guard let row = draggingRow else { return }
        defer { draggingRow = nil; dragStart = nil }
        row.setDragging(false)
        guard let dragStart, rowsStack.arrangedSubviews.contains(row) else { return }
        rowsStack.removeArrangedSubview(row)
        rowsStack.insertArrangedSubview(row, at: min(dragStart, rowsStack.arrangedSubviews.count))
        updateListSurface()
    }

    private func reorderIfNeeded(row: ProviderRowView, location: NSPoint) {
        let height = rowsStack.bounds.height
        let y = rowsStack.isFlipped ? location.y : height - location.y
        guard draggingRow === row, let first = rowsStack.arrangedSubviews.firstIndex(where: { !$0.isHidden }) else { return }
        let others = rowsStack.arrangedSubviews.compactMap { $0 as? ProviderRowView }.filter { $0 !== row && !$0.isHidden }
        let target = first + others.filter { other in
            let mid = rowsStack.isFlipped ? other.frame.midY : height - other.frame.midY
            return mid < y
        }.count
        guard let current = rowsStack.arrangedSubviews.firstIndex(of: row), target != current else { return }
        let previous = rowPositions()
        rowsStack.removeArrangedSubview(row)
        rowsStack.insertArrangedSubview(row, at: min(target, rowsStack.arrangedSubviews.count))
        updateListSurface()
        // Drag reorder is a direct manipulation: follow the pointer immediately,
        // do not put a layout animation between the hand and the row.
        rowsStack.layoutSubtreeIfNeeded()
        animateRows(from: previous)
    }

    func setPanelVisible(_ visible: Bool) {
        panelVisible = visible
        if !visible {
            headerHint.reset()
            clearRows()
            renderedProviders.removeAll()
            lastRowRenderSignature = ""
            lastSnapshot = nil
        }
        updateRefreshMark()
    }

    @objc private func updateRefreshMark() {
        guard panelVisible && lastRefreshing else {
            refreshDelay?.cancel()
            refreshDelay = nil
            showingRefreshMark = false
            spinner.stopAnimation(nil)
            refreshButton.symbolName = "arrow.clockwise"
            return
        }
        if showingRefreshMark {
            if NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
                spinner.stopAnimation(nil)
                refreshButton.symbolName = "hourglass"
            } else {
                refreshButton.image = nil
                spinner.startAnimation(nil)
            }
        } else if refreshDelay == nil {
            let delay = DispatchWorkItem { [weak self] in
                guard let self, self.panelVisible, self.lastRefreshing else { return }
                self.refreshDelay = nil
                self.showingRefreshMark = true
                self.updateRefreshMark()
            }
            refreshDelay = delay
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: delay)
        }
    }

    @objc private func refreshTapped() { if !lastRefreshing { onRefresh?() } }
    @objc private func selectServices() { onSelectServices?() }
    @objc private func settingsTapped() { onOpenSettings?() }
    @objc private func historyTapped() { onHistory?() }
    @objc private func quitTapped() { NSApplication.shared.terminate(nil) }
}

// MARK: - 单行

/// 实心绿色圆圈 + 白色对勾：用于 WorkBuddy / Trae 今日已签到。
final class CheckinBadgeView: NSView {
    override var intrinsicContentSize: NSSize { NSSize(width: 15, height: 15) }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
        setAccessibilityLabel("今日已签到")
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func draw(_ dirtyRect: NSRect) {
        let diameter = min(bounds.width, bounds.height)
        let circle = NSBezierPath(ovalIn: NSRect(x: 0, y: (bounds.height - diameter) / 2,
                                                 width: diameter, height: diameter))
        QuotaStyle.healthyColor.setFill()
        circle.fill()

        let check = NSBezierPath()
        check.lineWidth = 1.7
        check.lineCapStyle = .round
        check.lineJoinStyle = .round
        check.move(to: NSPoint(x: diameter * 0.28, y: diameter * 0.53))
        check.line(to: NSPoint(x: diameter * 0.44, y: diameter * 0.36))
        check.line(to: NSPoint(x: diameter * 0.73, y: diameter * 0.67))
        NSColor.white.setStroke()
        check.stroke()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }
}

final class StatusDotView: NSView {
    var color: NSColor = QuotaStyle.healthyColor {
        didSet { needsDisplay = true }
    }

    override func draw(_ dirtyRect: NSRect) {
        color.setFill()
        NSBezierPath(ovalIn: bounds.insetBy(dx: 0.5, dy: 0.5)).fill()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }
}

final class ProviderRowView: NSView, NSGestureRecognizerDelegate {
    let toggleButton = NSButton()
    private let stack = NSStackView()
    private let detail = NSStackView()
    private var collapsedWarning: NSTextField?
    private var isExpanded = false
    private let onToggle: () -> Void
    let providerID: String
    fileprivate let summaryHeader = NSView()
    private let provider: ProviderStatus
    private let todaySpent: Double?
    private let checkinDone: Bool
    private let checkinStreak: Int
    private let costText: String?
    private let onConfigure: () -> Void
    private let onCheckin: () -> Void
    private let onStatus: (() -> Void)?
    private let animateValue: Bool
    private weak var primaryValueLabel: NSTextField?
    private var pendingValueSettle = false
    private var hovered = false
    private var dragging = false
    private let separator = NSView()
    private var trackingAreaRef: NSTrackingArea?

    var showsSeparator = true {
        didSet { separator.isHidden = !showsSeparator }
    }

    private let inspecting: Bool

    init(
        provider: ProviderStatus,
        expanded: Bool = false,
        inspecting: Bool = false,
        onToggle: @escaping () -> Void = {},
        todaySpent: Double?,
        checkinDone: Bool,
        checkinStreak: Int,
        costText: String? = nil,
        onConfigure: @escaping () -> Void,
        onCheckin: @escaping () -> Void,
        onStatus: (() -> Void)? = nil,
        animateValue: Bool = false
    ) {
        self.inspecting = inspecting
        self.onToggle = onToggle
        self.providerID = provider.id
        self.provider = provider
        self.todaySpent = todaySpent
        self.checkinDone = checkinDone
        self.checkinStreak = checkinStreak
        self.costText = costText
        self.onConfigure = onConfigure
        self.onCheckin = onCheckin
        self.onStatus = onStatus
        self.animateValue = animateValue
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        wantsLayer = true
        layer?.backgroundColor = NSColor.clear.cgColor

        let style = ProviderStyles.style(for: provider.id)
        detail.orientation = .vertical
        detail.alignment = .width
        detail.spacing = 6
        detail.wantsLayer = true
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        let glassPadding: CGFloat = 7
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: topAnchor, constant: Theme.design == .glass ? glassPadding : 4),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: Theme.design == .glass ? 8 : 0),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: Theme.design == .glass ? -8 : 0),
        ])

        let ledger = Theme.design == .claude
        let badge = ProviderMarkView(provider: provider.id, size: ledger ? 34 : 24)

        let nameSize = Theme.providerNameSize
        let name = label(style.shortName, size: nameSize, weight: .semibold)
        name.font = Theme.providerFont(size: nameSize, weight: .semibold)
        name.themeFont = { Theme.providerFont(size: nameSize, weight: .semibold) }
        name.textStroke = Theme.design == .original ? -2.5 : 0
        let statusDot = StatusDotView()
        statusDot.translatesAutoresizingMaskIntoConstraints = false
        statusDot.widthAnchor.constraint(equalToConstant: 6).isActive = true
        statusDot.heightAnchor.constraint(equalToConstant: 6).isActive = true
        statusDot.color = provider.cached == true ? Theme.tertiary : provider.connection.color
        statusDot.toolTip = provider.cacheDescription ?? (provider.connection == .online
            ? "已连接"
            : (provider.error ?? provider.detail ?? provider.connection.title))
        statusDot.setAccessibilityElement(true)
        statusDot.setAccessibilityRole(.image)
        statusDot.setAccessibilityLabel(statusDot.toolTip)
        let headline = provider.primaryMetric
        let pace = QuotaPace.evaluate(metric: headline, sampledAt: provider.sampledAt)
        let nameRow = NSStackView(views: [name, statusDot])
        nameRow.orientation = .horizontal
        nameRow.spacing = 5
        nameRow.alignment = .centerY
        name.lineBreakMode = .byTruncatingTail
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        name.toolTip = [style.shortName, provider.displayPlan].compactMap { $0 }.joined(separator: " · ")
        let incident = provider.serviceStatus.map { $0 != "ok" } ?? false
        if provider.isUsable && !incident && !isExhausted(provider) && (provider.id == "trae" || provider.id == "workbuddy") {
            if checkinDone {
                let badge = CheckinBadgeView()
                badge.toolTip = "今日已签到"
                badge.setAccessibilityLabel("今日已签到")
                nameRow.addArrangedSubview(badge)
            } else if CheckinService.result(for: provider.id, in: ConfigStore()) == "签到失败" {
                let failed = label("签到失败", size: 10, weight: .medium, color: Theme.danger)
                failed.toolTip = "签到请求已执行，但服务端没有返回成功；可在设置 → 自动化查看原因"
                failed.setAccessibilityLabel("签到失败")
                nameRow.addArrangedSubview(failed)
            } else if CheckinService.result(for: provider.id, in: ConfigStore()) == "无签到" {
                let inactive = label("无签到", size: 10, color: Theme.tertiary)
                inactive.toolTip = "工作/企业账号没有每日签到；个人账号才有"
                inactive.setAccessibilityLabel("无每日签到")
                nameRow.addArrangedSubview(inactive)
            }
        }
        if let serviceStatus = provider.serviceStatus, serviceStatus != "ok" {
            statusDot.isHidden = true
            let title = serviceStatus == "outage" ? "故障" : "降级"
            if QuotaPopoverViewController.serviceStatusURL(provider.id) != nil {
                let statusButton = NSButton(
                    title: title + " ↗",
                    target: self,
                    action: #selector(statusTapped)
                )
                statusButton.isBordered = false
                statusButton.font = .systemFont(ofSize: 10, weight: .medium)
                statusButton.contentTintColor = serviceStatus == "outage" ? Theme.danger : Theme.warning
                statusButton.toolTip = provider.serviceStatusDescription
                statusButton.setAccessibilityLabel("查看 \(style.shortName) 官方服务状态")
                nameRow.addArrangedSubview(statusButton)
            } else {
                let status = label(title, size: 10, weight: .medium,
                                   color: serviceStatus == "outage" ? Theme.danger : Theme.warning)
                status.toolTip = provider.serviceStatusDescription
                nameRow.addArrangedSubview(status)
            }
        }
        if provider.isUsable && isExhausted(provider) && provider.cached != true && !incident {
            nameRow.addArrangedSubview(label("已用尽", size: 10, weight: .medium, color: Theme.danger))
        }
        if provider.status == "error" && !incident {
            nameRow.addArrangedSubview(label("出错", size: 10, weight: .medium, color: Theme.danger))
        }
        if provider.status == "unconfigured" && !incident {
            nameRow.addArrangedSubview(label("待配置", size: 10, weight: .medium, color: Theme.warning))
        }

        var subText = provider.quotaSubtitle
        if !provider.isUsable {
            subText = ""
        } else if provider.cached == true {
            subText = provider.cacheDescription?.replacingOccurrences(of: "缓存 · ", with: "上次读取 ") ?? "上次读取"
        } else {
            if subText == provider.connection.title { subText = "" }
            if let plan = provider.displayPlan {
                subText = subText.replacingOccurrences(of: "订阅 · ", with: "")
                subText = subText.isEmpty ? plan : plan + " · " + subText
            }
            if checkinDone && isExhausted(provider) && ["trae", "workbuddy"].contains(provider.id) {
                subText = "今日已签到"
            } else if incident && isExhausted(provider) {
                subText = "额度已用尽"
            } else if let risk = provider.riskMetric, risk.kind == "percent", risk != headline, provider.riskTier <= 2 {
                subText = provider.riskDescription
            } else if let pace, !isExhausted(provider), pace.status == .fast || pace.status == .ahead {
                subText = subText.isEmpty ? pace.status.title : pace.status.title + " · " + subText
            }
        }
        let ink = provider.cached == true ? Theme.text : headline?.remainingPercent.map { $0 > QuotaStyle.warningPercent ? Theme.text : QuotaSeverity.from(remaining: $0).color } ?? valueColor(provider)
        let valueSize = (headline.map(provider.valueText) ?? "").count > 9 ? min(18, Theme.valueSize) : Theme.valueSize
        let value = label(headline.map(provider.valueText) ?? provider.displayPrimaryValue, size: valueSize, weight: .semibold, color: ink, monospaced: false)
        value.alignment = .right
        value.setContentCompressionResistancePriority(.required, for: .horizontal)
        value.refreshTracking()
        value.identifier = NSUserInterfaceItemIdentifier("primary-quota")
        value.font = Theme.valueFont(size: valueSize, weight: .semibold)
        value.themeFont = { Theme.valueFont(size: valueSize, weight: .semibold) }
        primaryValueLabel = value
        pendingValueSettle = animateValue

        let valueRow = NSStackView()
        valueRow.orientation = .horizontal
        valueRow.alignment = .centerY
        valueRow.spacing = 4
        valueRow.addArrangedSubview(value)
        if let window = headline, window.kind == "percent" {
            let period = label(window.label + "剩余", size: Theme.metadataSize, weight: .semibold, color: Theme.design == .claude ? Theme.text : Theme.secondary)
            period.font = Theme.metadataFont(size: Theme.metadataSize)
            period.lineBreakMode = .byTruncatingTail
            period.toolTip = period.stringValue
            period.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            period.themeFont = { Theme.metadataFont(size: Theme.metadataSize) }
            valueRow.insertArrangedSubview(period, at: 0)
        }
        let valueSpacer = NSView()
        valueSpacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        valueRow.insertArrangedSubview(valueSpacer, at: 0)
        let body = NSStackView(views: [nameRow])
        body.orientation = .vertical
        body.alignment = .leading
        body.spacing = 2
        body.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        nameRow.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        if !subText.isEmpty {
            let subtitle = label(subText, size: Theme.subtitleSize, weight: .medium, color: Theme.secondary)
            subtitle.lineBreakMode = .byTruncatingTail
            subtitle.maximumNumberOfLines = 1
            subtitle.toolTip = subText
            subtitle.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            body.addArrangedSubview(subtitle)
        }

        var captions: [String] = []
        if headline?.kind != "percent", let unit = provider.unitSuffix { captions.append(unit) }
        if let headline, headline.kind == "percent", inspecting || (headline.usedPercent ?? 0) > 0, let reset = headline.detail, !reset.isEmpty {
            // "已用尽" is already on the left and 0% is already red; keep the
            // right caption to the one thing it adds: when the window resets.
            captions.append(reset.replacingOccurrences(of: "已达上限 · ", with: ""))
        }
        if let spent = valueCaption(provider, todaySpent: todaySpent) { captions.append(spent) }
        else if provider.id == "deepseek", let detail = compactDetail(provider.creditMetric?.detail ?? provider.metrics.first(where: { $0.kind == "text" })?.detail) {
            captions.append(detail)
        }

        toggleButton.isBordered = false
        toggleButton.title = ""
        toggleButton.image = NSImage(systemSymbolName: expanded ? "chevron.up" : "chevron.down", accessibilityDescription: nil)
        toggleButton.setAccessibilityLabel((expanded ? "收起 " : "展开 ") + style.shortName)
        toggleButton.setAccessibilityExpanded(expanded)
        toggleButton.identifier = NSUserInterfaceItemIdentifier("toggle-" + provider.id)
        toggleButton.target = self
        toggleButton.action = #selector(toggleDetails)
        toggleButton.widthAnchor.constraint(equalToConstant: 24).isActive = true
        toggleButton.heightAnchor.constraint(equalToConstant: 28).isActive = true
        let canExpand = inspecting || provider.hasExpandableDetails
        toggleButton.contentTintColor = Theme.accent
        let header = summaryHeader
        let metricColumn = NSStackView(views: [valueRow])
        metricColumn.orientation = .vertical
        metricColumn.alignment = .trailing
        metricColumn.spacing = 1
        var captionField: NSTextField?
        if !captions.isEmpty {
            let field = label(captions.joined(separator: " · "), size: Theme.metadataSize, weight: .semibold, color: Theme.secondary)
            field.font = Theme.metadataFont(size: Theme.metadataSize)
            field.themeFont = { Theme.metadataFont(size: Theme.metadataSize) }
            field.alignment = .right
            field.refreshTracking()
            field.toolTip = field.stringValue
            field.lineBreakMode = .byTruncatingTail
            field.maximumNumberOfLines = 1
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            metricColumn.addArrangedSubview(field)
            captionField = field
        }
        let rightInset: CGFloat = 28
        for child in [badge as NSView, body, metricColumn] {
            child.translatesAutoresizingMaskIntoConstraints = false
            header.addSubview(child)
        }
        NSLayoutConstraint.activate([
            badge.leadingAnchor.constraint(equalTo: header.leadingAnchor),
            badge.centerYAnchor.constraint(equalTo: header.centerYAnchor),
            body.leadingAnchor.constraint(equalTo: badge.trailingAnchor, constant: 6),
            body.trailingAnchor.constraint(lessThanOrEqualTo: metricColumn.leadingAnchor, constant: -8)
        ])
        NSLayoutConstraint.activate([
            metricColumn.trailingAnchor.constraint(equalTo: header.trailingAnchor, constant: -rightInset),
            // The service name and the value can each have their own second line.
            // Center each complete column on the logo, independent of expansion.
            body.centerYAnchor.constraint(equalTo: header.centerYAnchor),
            metricColumn.centerYAnchor.constraint(equalTo: header.centerYAnchor),
            metricColumn.widthAnchor.constraint(equalToConstant: 136),
            valueRow.widthAnchor.constraint(equalTo: metricColumn.widthAnchor),
            header.heightAnchor.constraint(greaterThanOrEqualTo: metricColumn.heightAnchor, constant: 8),
            header.heightAnchor.constraint(greaterThanOrEqualTo: body.heightAnchor, constant: 8),
            header.heightAnchor.constraint(greaterThanOrEqualTo: badge.heightAnchor, constant: 8)
        ])
        captionField?.widthAnchor.constraint(equalTo: metricColumn.widthAnchor).isActive = true
        if canExpand {
            header.addSubview(toggleButton)
            toggleButton.translatesAutoresizingMaskIntoConstraints = false
            toggleButton.trailingAnchor.constraint(equalTo: header.trailingAnchor).isActive = true
            toggleButton.centerYAnchor.constraint(equalTo: header.centerYAnchor).isActive = true
            let click = NSClickGestureRecognizer(target: self, action: #selector(toggleDetails))
            click.delegate = self
            header.addGestureRecognizer(click)
        }
        stack.addArrangedSubview(header)
        header.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true

        // 可选成本行（如 OpenCode）；数据来自 ProviderStatus 的嵌套 cost，缺省不占位。
        let hasCostLine = !(costText?.isEmpty ?? true)
        if canExpand, let costText, hasCostLine {
            let cost = label(costText, size: 10, color: Theme.tertiary)
            cost.lineBreakMode = .byTruncatingTail
            cost.setAccessibilityLabel("成本")
            detail.addArrangedSubview(cost)
        }


        if canExpand, let credit = provider.creditMetric, !inspecting || headline?.kind != "credit" {
            let title = credit.currency?.isEmpty == false ? "账户余额" : "积分余额"
            let value = provider.valueText(credit) + (credit.currency?.isEmpty == false ? "" : " 积分")
            detail.addArrangedSubview(detailMetricRow(title: title, value: value))
        }
        if inspecting {
            for metric in provider.metrics where metric.kind == "percent" && metric.remainingPercent == nil {
                detail.addArrangedSubview(detailMetricRow(title: metric.label, value: "未知"))
            }
        }
        var percentMetrics = provider.metrics.filter { $0.kind == "percent" && $0.remainingPercent != nil }
        if let headline, let index = percentMetrics.firstIndex(where: { $0.id == headline.id }), index != 0 {
            percentMetrics.insert(percentMetrics.remove(at: index), at: 0)
        }
        for metric in canExpand ? percentMetrics : [] where metric.id != headline?.id {
            guard let remaining = metric.remainingPercent else { continue }
            let title = label(metric.label, size: 12, weight: .semibold)
            let reset = label(metric.detail ?? "", size: 11, color: Theme.secondary)
            title.lineBreakMode = .byTruncatingTail
            title.toolTip = metric.label
            title.widthAnchor.constraint(lessThanOrEqualToConstant: 106).isActive = true
            reset.lineBreakMode = .byTruncatingTail
            reset.toolTip = metric.detail
            reset.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            reset.widthAnchor.constraint(lessThanOrEqualToConstant: 128).isActive = true
            let figure = label("剩 " + quotaPercentText(remaining) + "%", size: 13, weight: .semibold, monospaced: true)
            title.widthAnchor.constraint(greaterThanOrEqualToConstant: 42).isActive = true
            let meta = NSStackView(views: [title, reset, NSView(), figure])
            meta.alignment = .firstBaseline
            meta.spacing = 6
            let color = remaining <= QuotaStyle.warningPercent ? QuotaSeverity.from(remaining: remaining).color : QuotaStyle.healthyColor
            let bar = BarView(progress: remaining / 100, color: color)
            bar.setAccessibilityLabel(metric.label + "剩余额度")
            let period = NSStackView(views: [meta, bar])
            period.orientation = .vertical
            period.alignment = .width
            period.spacing = 4
            period.edgeInsets = NSEdgeInsets(top: 0, left: ledger ? 0 : 9, bottom: 3, right: rightInset)
            detail.addArrangedSubview(period)
            bar.heightAnchor.constraint(equalToConstant: 4).isActive = true
        }

        if canExpand {
            for metric in provider.metrics where metric.kind == "text" {
                detail.addArrangedSubview(detailMetricRow(
                    title: metric.label,
                    value: provider.valueText(metric),
                    leftInset: ledger ? 0 : 9
                ))
            }
        }

        if canExpand, !["deepseek", "trae", "workbuddy"].contains(provider.id),
           let supporting = compactDetail(
                    provider.metrics.first(where: { $0.kind == "credit" })?.detail
                    ?? provider.metrics.first(where: { $0.kind == "text" })?.detail
                  ) {
            let detailLabel = label(supporting, size: 10, color: Theme.tertiary)
            detailLabel.lineBreakMode = .byTruncatingTail
            detail.addArrangedSubview(detailLabel)
        }

        setExpanded(expanded, animated: false)

        if provider.status == "unconfigured" || provider.status == "error" {
            let actionRow = NSStackView()
            actionRow.orientation = .horizontal
            actionRow.alignment = .top
            actionRow.spacing = 8

            let message = provider.status == "error"
                ? errorHint(for: provider)
                : (provider.error ?? provider.detail ?? "请先完成接入")
            let messageLabel = wrappingLabel(
                message,
                size: 12,
                color: provider.status == "error" ? Theme.warning : Theme.secondary,
                width: 310
            )
            messageLabel.toolTip = message
            actionRow.addArrangedSubview(messageLabel)
            let actionSpacer = NSView()
            actionSpacer.setContentHuggingPriority(NSLayoutConstraint.Priority(1), for: .horizontal)
            actionRow.addArrangedSubview(actionSpacer)
            if provider.id == "doubao", provider.error?.contains("屏幕录制") == true {
                actionRow.addArrangedSubview(ClosureButton(title: "读取权限…", onTap: DoubaoQuota.openPermissions))
                actionRow.addArrangedSubview(ClosureButton(title: "重启 App", onTap: DoubaoQuota.relaunch))
            } else if ProviderRegistry.builtins.contains(where: { $0.id == provider.id }) {
                let action = ProviderRegistry.provider(withID: provider.id)?.supportsMultipleAccounts == true ? "账户管理" : "配置"
                actionRow.addArrangedSubview(ClosureButton(title: action, onTap: onConfigure))
            }
            stack.addArrangedSubview(actionRow)
            actionRow.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
            messageLabel.widthAnchor.constraint(lessThanOrEqualTo: stack.widthAnchor, constant: -54).isActive = true
        }

        stack.bottomAnchor.constraint(equalTo: bottomAnchor, constant: Theme.design == .glass ? -glassPadding : -8).isActive = true

        applyBackground()
        separator.wantsLayer = true
        separator.layer?.backgroundColor = Theme.separator.resolvedCGColor()
        separator.translatesAutoresizingMaskIntoConstraints = false
        addSubview(separator)
        NSLayoutConstraint.activate([
            separator.leadingAnchor.constraint(equalTo: leadingAnchor, constant: Theme.design == .glass ? 38 : 0),
            separator.trailingAnchor.constraint(equalTo: trailingAnchor, constant: Theme.design == .glass ? -10 : 0),
            separator.bottomAnchor.constraint(equalTo: bottomAnchor),
            separator.heightAnchor.constraint(equalToConstant: Theme.design == .glass ? 0.5 : 1),
        ])
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func showDetailRange(_ range: Range<Int>?) {
        for (index, item) in detail.arrangedSubviews.enumerated() {
            item.isHidden = range.map { !$0.contains(index) } ?? false
        }
    }

    func detailPages(availableHeight: CGFloat, rowHeight: CGFloat) -> [Range<Int>]? {
        let items = detail.arrangedSubviews
        guard isExpanded, items.count > 1 else { return nil }
        let room = availableHeight - (rowHeight - detail.fittingSize.height)
        var start = 0
        var used: CGFloat = 0
        var parts: [Range<Int>] = []
        for (i, item) in items.enumerated() {
            let height = ceil(item.fittingSize.height)
            if i > start && used + detail.spacing + height > room {
                parts.append(start..<i)
                start = i
                used = 0
            }
            used += (i == start ? 0 : detail.spacing) + height
        }
        parts.append(start..<items.count)
        return parts
    }

    /// Expanded metrics share one grid: label at the same left edge as the
    /// service name, number right-aligned to the same edge as the header value.
    private func detailMetricRow(title: String, value: String, leftInset: CGFloat = 9) -> NSView {
        let key = label(title, size: 12, weight: .semibold)
        let reading = label(value, size: 12, weight: .medium, color: Theme.secondary, monospaced: true)
        for field in [key, reading] {
            field.toolTip = field.stringValue
            field.lineBreakMode = .byTruncatingTail
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            field.widthAnchor.constraint(lessThanOrEqualToConstant: field === key ? 105 : 175).isActive = true
        }
        let row = NSStackView(views: [key, NSView(), reading])
        row.orientation = .horizontal
        row.alignment = .firstBaseline
        row.spacing = 6
        row.edgeInsets = NSEdgeInsets(top: 0, left: leftInset, bottom: 3, right: 28)
        return row
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard pendingValueSettle, window != nil, let value = primaryValueLabel else { return }
        pendingValueSettle = false
        DispatchQueue.main.async { [weak self, weak value] in
            guard let self, self.window != nil, let value, value.superview != nil else { return }
            QuotaMotion.settle(value, duration: QuotaMotion.feedback)
        }
    }

    func setExpanded(_ expanded: Bool, animated: Bool) {
        guard expanded != isExpanded, inspecting || provider.hasExpandableDetails else { return }
        isExpanded = expanded
        if Theme.design == .glass { applyBackground() }
        toggleButton.image = NSImage(systemSymbolName: expanded ? "chevron.up" : "chevron.down", accessibilityDescription: nil)
        toggleButton.setAccessibilityLabel((expanded ? "收起 " : "展开 ") + ProviderStyles.style(for: providerID).shortName)
        if animated {
            QuotaMotion.reveal(toggleButton, duration: QuotaMotion.feedback, offset: expanded ? -4 : 4, initial: 0.4)
            if !expanded { QuotaMotion.settle(summaryHeader) }
        }
        collapsedWarning?.isHidden = expanded
        toggleButton.setAccessibilityExpanded(expanded)
        if expanded {
            detail.alphaValue = 1
            stack.insertArrangedSubview(detail, at: 1)
            detail.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
            if animated { QuotaMotion.reveal(detail, duration: QuotaMotion.standard, offset: 3) }
        } else {
            // Collapse is an exit: remove immediately so the next layout is
            // deterministic; the chevron and the disappearing detail are
            // enough feedback, and this avoids a stale row blocking a re-tap.
            detail.layer?.removeAnimation(forKey: "aqb.reveal")
            detail.removeFromSuperview()
            detail.alphaValue = 1
        }
    }

    @objc private func toggleDetails() { onToggle() }

    func gestureRecognizer(_ gestureRecognizer: NSGestureRecognizer, shouldAttemptToRecognizeWith event: NSEvent) -> Bool {
        guard let header = gestureRecognizer.view else { return false }
        var hit = header.hitTest(header.superview?.convert(event.locationInWindow, from: nil) ?? .zero)
        while let view = hit, view !== header {
            if view is NSButton { return false }
            hit = view.superview
        }
        return true
    }

    @objc private func checkinTapped() {
        onCheckin()
    }

    @objc private func statusTapped() {
        onStatus?()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingAreaRef { removeTrackingArea(trackingAreaRef) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingAreaRef = area
    }

    override func mouseEntered(with event: NSEvent) {
        hovered = true
        applyBackground()
    }

    override func mouseExited(with event: NSEvent) {
        hovered = false
        applyBackground()
    }

    func setDragging(_ value: Bool) {
        dragging = value
        alphaValue = value ? 0.92 : 1
        applyBackground()
    }

    private func applyBackground() {
        let color: NSColor
        if dragging {
            color = Theme.text.withAlphaComponent(0.08)
        } else if hovered {
            color = Theme.hover
        } else {
            color = Theme.design == .glass && isExpanded ? Theme.accent.withAlphaComponent(0.055) : .clear
        }
        QuotaMotion.background(self, to: color)
    }

    /// 去掉 “赠金 ¥0.00 ·” 这类没有参考价值的零值片段，避免底部一行被零占据。
    private func compactDetail(_ text: String?) -> String? {
        guard let text, !text.isEmpty else { return nil }
        let parts = text
            .split(separator: "·")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { part in
                !part.isEmpty
                && !part.contains("¥0.00")
                && !part.contains("0.00 元")
            }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    private func isExhausted(_ provider: ProviderStatus) -> Bool {
        provider.riskScore == 0
    }

    private func errorSummary(for provider: ProviderStatus) -> String {
        ProviderErrorText.summary(provider.error)
    }

    private func errorHint(for provider: ProviderStatus) -> String {
        if provider.id == "doubao", let reason = provider.error {
            return reason.contains("屏幕录制") ? "请授权屏幕录制后重启" : reason
        }
        let summary = errorSummary(for: provider)
        return summary + " · " + ProviderErrorText.hint(for: summary)
    }

    private func valueCaption(_ provider: ProviderStatus, todaySpent: Double?) -> String? {
        guard provider.metrics.contains(where: { $0.kind == "credit" }),
              let spent = todaySpent, spent > 0.0001 else { return nil }
        if case .currency = provider.unit {
            return String(format: "今日 -%@%.2f", provider.currencySymbol, spent)
        }
        return "今日 -" + spent.formatted(.number.precision(.fractionLength(0...2)))
    }

    private func valueColor(_ provider: ProviderStatus) -> NSColor {
        if provider.status == "error" { return Theme.text }
        if let remaining = provider.primaryMetric?.remainingPercent {
            return QuotaSeverity.from(remaining: remaining).color
        }
        if let creditColor = QuotaStyle.creditColor(for: provider) {
            return creditColor
        }
        return Theme.text
    }
}

private extension NumberFormatter {
    static let grouped: NumberFormatter = {
        let formatter = NumberFormatter()
        formatter.numberStyle = .decimal
        formatter.maximumFractionDigits = 0
        return formatter
    }()
}

final class BarView: NSView {
    private let progress: CGFloat
    private let color: NSColor

    init(progress: CGFloat, color: NSColor) {
        self.progress = min(1, max(0, progress))
        self.color = color
        super.init(frame: .zero)
        setAccessibilityElement(true)
        setAccessibilityRole(.progressIndicator)
        setAccessibilityLabel("剩余额度")
        setAccessibilityValue(NSNumber(value: Double(self.progress * 100)))
        setAccessibilityValueDescription(quotaPercentText(Double(self.progress * 100)) + "%")
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func draw(_ dirtyRect: NSRect) {
        Theme.text.withAlphaComponent(0.08).setFill()
        NSBezierPath(roundedRect: bounds, xRadius: 2, yRadius: 2).fill()
        let width = bounds.width * progress
        guard width > 0 else { return }
        color.setFill()
        NSBezierPath(
            roundedRect: NSRect(x: 0, y: 0, width: width, height: bounds.height),
            xRadius: 2, yRadius: 2
        ).fill()
    }
}


final class HeaderIconButton: NSButton {
    var hintText = ""
    var onHover: ((HeaderIconButton?) -> Void)?
    var symbolName: String {
        didSet { applySymbol() }
    }

    init(symbol: String) {
        self.symbolName = symbol
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        widthAnchor.constraint(equalToConstant: 32).isActive = true
        heightAnchor.constraint(equalToConstant: 32).isActive = true
        isBordered = false
        bezelStyle = .inline
        imagePosition = .imageOnly
        wantsLayer = true
        layer?.cornerRadius = 8
        layer?.cornerCurve = .continuous
        applySymbol()
    }

    override var isEnabled: Bool {
        didSet { alphaValue = isEnabled ? 1 : 0.55 }
    }
    override var acceptsFirstResponder: Bool { isEnabled }
    override var focusRingMaskBounds: NSRect { bounds }
    override func drawFocusRingMask() {
        NSBezierPath(roundedRect: bounds, xRadius: 8, yRadius: 8).fill()
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func applySymbol() {
        let config = NSImage.SymbolConfiguration(pointSize: 15, weight: .medium)
        let description = accessibilityLabel() ?? toolTip
        image = NSImage(systemSymbolName: symbolName, accessibilityDescription: description)?
            .withSymbolConfiguration(config)
        contentTintColor = Theme.accent
    }

    /// 供调用方在设置 tooltip/label 后刷新图像的无障碍描述。
    func setIconAccessibilityLabel(_ value: String) {
        setAccessibilityLabel(value)
        applySymbol()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        ))
    }

    override func mouseEntered(with event: NSEvent) {
        onHover?(self)
        QuotaMotion.background(self, to: Theme.hover)
    }

    override func mouseExited(with event: NSEvent) {
        onHover?(nil)
        QuotaMotion.background(self, to: .clear)
    }
}
