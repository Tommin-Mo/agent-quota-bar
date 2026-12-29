import AppKit

/// 独立的用量历史窗口：按自然月展示额度消耗。
/// 同一主题用色阶表达可折算的消耗比例，斜纹表示只有绝对用量。
final class HistoryWindowController: NSWindowController, NSWindowDelegate {
    private let trend = TokenTrend()
    private var localDays: [String: LocalUsageSummary] = [:]
    private let heading = ThemedLabel(labelWithString: "用量历史")
    private let monthLabel = ThemedLabel(labelWithString: "")
    private static let windowSize = NSSize(width: 928, height: 602)
    private let activeTitle = label("", size: 11, weight: .medium, color: Theme.secondary)
    private let activeCount = ThemedLabel(labelWithString: "")
    private let streakCount = ThemedLabel(labelWithString: "")
    private let selectedDate = ThemedLabel(labelWithString: "")
    private let weekdayLabel = ThemedLabel(labelWithString: "")
    private let tokenTitle = label("当日用量", size: 13, weight: .semibold)
    private let tokenTotal = label("", size: 18, weight: .semibold, color: Theme.accent, monospaced: true)
    private let sourceRow = NSStackView()
    private let sourceNote = label("", size: 13, color: Theme.secondary)
    private var tokenPopover: NSPopover?
    private lazy var tokenDetails = ThemeButton(title: "明细", target: self, action: #selector(showTokenDetail(_:)))
    private let monthBack = ThemeButton()
    private let monthForward = ThemeButton()
    private var month: HistoryStore.Month?
    private var previewingArchive = false
    private var usageRequest: Progress?
    private var entriesForDay: [String: [UsageHistoryEntry]] = [:]
    private var cellsByDay: [String: HistoryDayCell] = [:]
    private var ratingPopover: NSPopover?
    private let calendarStack = MonthGrid()
    private let detailRows = LedgerStack()
    private(set) var selectedDay: String
    var onClose: (() -> Void)?
    private var loadedProviders: Set<String> = []
    private var dayButtons: [HistoryDayCell] = []
    private let legendRow = NSStackView()
    private func visibleIDs(in config: ConfigStore) -> [String] {
        let order = config.stringArray("providerOrder").filter { ProviderRegistry.ids.contains($0) }
        var seen = Set<String>()
        let ids = (order + ProviderRegistry.ids).filter { seen.insert($0).inserted }
        // 隐藏只影响菜单栏/面板；历史记录不能因为“当前不显示”就消失。
        // 否则用户关掉 Codex 后，之前的所有 Codex 用量和重置都会从日历里蒸发。
        return ids.filter { config.bool("providers.\($0).enabled", default: true) }
    }
    private let prev = ThemeButton()
    private let next = ThemeButton()
    private var calendar: Calendar

    private static let dateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd"
        return f
    }()

    init(selectedDay: String = "") {
        self.selectedDay = selectedDay
        var cal = Calendar(identifier: .gregorian)
        cal.firstWeekday = 2 // 周一开头
        self.calendar = cal

        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: Self.windowSize),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.title = "用量历史"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = false
        window.isMovableByWindowBackground = true
        window.isReleasedWhenClosed = false
        window.center()
        super.init(window: window)
        window.delegate = self
        window.contentMinSize = NSSize(width: 796, height: 506)
        window.contentView = buildContent()
        window.setContentSize(Self.windowSize)
        refresh()
    }

    required init?(coder: NSCoder) { fatalError() }

    func windowWillClose(_ notification: Notification) {
        tokenPopover?.close()
        usageRequest?.cancel()
        usageRequest = nil
        ratingPopover?.close()
        onClose?()
    }

    private func buildContent() -> NSView {
        let root = ThemedSurfaceView(frame: NSRect(origin: .zero, size: Self.windowSize))
        root.wantsLayer = true
        root.isWindowCanvas = true
        root.surfaceColor = Palette.paper


        let masthead = panel(color: .clear, border: false)
        let monthCard = panel(color: Theme.surface)
        let dayCard = panel(color: Theme.surface)
        let tokenCard = panel(color: Theme.surface)
        tokenCard.identifier = NSUserInterfaceItemIdentifier("token-card")
        for item in [masthead, monthCard, dayCard, tokenCard] { root.addSubview(item) }

        let mark = symbol("calendar", color: Theme.accent, size: 18)
        heading.themeFont = { Theme.headingFont(size: 21, weight: .semibold) }
        heading.textColor = Theme.text
        let titleRow = row([mark, heading], spacing: 9)
        let statDivider = ThemedSurfaceView()
        statDivider.wantsLayer = true
        statDivider.surfaceColor = Theme.separator
        statDivider.widthAnchor.constraint(equalToConstant: 1).isActive = true
        statDivider.heightAnchor.constraint(equalToConstant: 28).isActive = true
        let stats = row([stat(activeTitle, activeCount), statDivider, stat(label("当前连续", size: 11, weight: .medium, color: Theme.secondary), streakCount)], spacing: 18)
        let top = row([titleRow, NSView(), stats], spacing: 16)
        embed(top, in: masthead, inset: 4, centered: true)

        monthLabel.textColor = Theme.text
        for (button, icon, name, action) in [(prev, "chevron.left", "前一天", #selector(previousDay)),
                                              (next, "chevron.right", "后一天", #selector(nextDay)),
                                              (monthBack, "chevron.left", "上个月", #selector(previousMonth)),
                                              (monthForward, "chevron.right", "下个月", #selector(nextMonth))] {
            button.image = NSImage(systemSymbolName: icon, accessibilityDescription: name)
            button.imagePosition = .imageOnly
            button.bezelStyle = .rounded
            button.setAccessibilityLabel(name)
            button.toolTip = name
            button.target = self
            button.action = action
            button.widthAnchor.constraint(equalToConstant: 28).isActive = true
        }
        let today = ThemeButton(title: "今天", target: self, action: #selector(goToToday))
        today.bezelStyle = .rounded
        today.font = .systemFont(ofSize: 12, weight: .medium)
        today.setAccessibilityLabel("回到今天")
        for button in [prev, today, next, monthBack, monthForward] {
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 26).isActive = true
        }
        today.widthAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
        let dayControls = row([prev, today, next], spacing: 8)
        let navigation = row([monthLabel, NSView(), monthBack, monthForward], spacing: 8)
        let weekdays = row(["一","二","三","四","五","六","日"].map {
            let day = label($0, size: 12, weight: .medium, color: Theme.secondary)
            day.alignment = .center
            return day
        }, spacing: 5)
        weekdays.identifier = NSUserInterfaceItemIdentifier("history-weekdays")
        weekdays.distribution = .fillEqually
        legendRow.orientation = .horizontal
        legendRow.alignment = .centerY
        buildLegend()
        for part in [navigation, weekdays, calendarStack, legendRow] {
            part.translatesAutoresizingMaskIntoConstraints = false
            monthCard.addSubview(part)
            part.leadingAnchor.constraint(equalTo: monthCard.leadingAnchor, constant: 18).isActive = true
            part.trailingAnchor.constraint(equalTo: monthCard.trailingAnchor, constant: -18).isActive = true
        }
        NSLayoutConstraint.activate([
            navigation.topAnchor.constraint(equalTo: monthCard.topAnchor, constant: 18),
            navigation.heightAnchor.constraint(equalToConstant: 28),
            weekdays.topAnchor.constraint(equalTo: navigation.bottomAnchor, constant: 12),
            calendarStack.topAnchor.constraint(equalTo: weekdays.bottomAnchor, constant: 9),
            legendRow.topAnchor.constraint(equalTo: calendarStack.bottomAnchor, constant: 11),
            legendRow.bottomAnchor.constraint(equalTo: monthCard.bottomAnchor, constant: -15)
        ])

        selectedDate.font = .monospacedDigitSystemFont(ofSize: 18, weight: .semibold)
        selectedDate.textColor = Theme.text
        weekdayLabel.font = .systemFont(ofSize: 12, weight: .medium)
        weekdayLabel.textColor = Theme.secondary
        selectedDate.refreshTracking()
        let headings = row([selectedDate, weekdayLabel, NSView(), dayControls], spacing: 9)
        let headingsText = ["服务", "当日消耗", "剩余额度"].map { label($0, size: 12, weight: .medium, color: Theme.secondary) }
        let columns = ledgerLine(headingsText[0], headingsText[1], headingsText[2])
        columns.identifier = NSUserInterfaceItemIdentifier("ledger-header")
        let scroll = NSScrollView()
        FormStyle.apply(to: scroll)
        detailRows.orientation = .vertical
        detailRows.alignment = .width
        detailRows.spacing = 0
        detailRows.translatesAutoresizingMaskIntoConstraints = false
        scroll.documentView = detailRows
        let line = separator()
        for child in [headings, columns, line, scroll] {
            child.translatesAutoresizingMaskIntoConstraints = false
            dayCard.addSubview(child)
            child.leadingAnchor.constraint(equalTo: dayCard.leadingAnchor, constant: 18).isActive = true
            child.trailingAnchor.constraint(equalTo: dayCard.trailingAnchor, constant: -18).isActive = true
        }
        NSLayoutConstraint.activate([
            headings.topAnchor.constraint(equalTo: dayCard.topAnchor, constant: 18),
            headings.heightAnchor.constraint(equalToConstant: 28),
            columns.topAnchor.constraint(equalTo: headings.bottomAnchor, constant: 12),
            columns.heightAnchor.constraint(equalToConstant: 17),
            line.topAnchor.constraint(equalTo: columns.bottomAnchor, constant: 6),
            scroll.topAnchor.constraint(equalTo: line.bottomAnchor, constant: 3),
            scroll.bottomAnchor.constraint(equalTo: dayCard.bottomAnchor, constant: -12),
            detailRows.leadingAnchor.constraint(equalTo: scroll.contentView.leadingAnchor),
            detailRows.topAnchor.constraint(equalTo: scroll.contentView.topAnchor),
            detailRows.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor)
        ])
        sourceRow.orientation = .horizontal
        sourceRow.alignment = .centerY
        sourceRow.spacing = 18
        sourceRow.identifier = NSUserInterfaceItemIdentifier("token-sources")
        sourceRow.setHuggingPriority(.required, for: .horizontal)
        let details = tokenDetails
        trend.onSelect = { [weak self] offset in self?.moveDay(offset) }
        details.widthAnchor.constraint(equalToConstant: 54).isActive = true
        details.bezelStyle = .rounded
        details.contentTintColor = Theme.accent
        details.setAccessibilityLabel("本机 Token 明细")
        details.toolTip = "查看来源、输入、缓存和输出"
        let summary = column([row([tokenTitle, tokenTotal, NSView(), details], spacing: 10),
                              row([sourceRow, sourceNote, NSView()], spacing: 0)], spacing: 12)
        summary.alignment = .width
        tokenTotal.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        // Keep the local trend and selected-day counters together, outside the service list.
        let split = ThemedSurfaceView()
        split.surfaceColor = Theme.separator
        split.wantsLayer = true
        for child in [trend, split, summary] {
            child.translatesAutoresizingMaskIntoConstraints = false
            tokenCard.addSubview(child)
        }
        NSLayoutConstraint.activate([
            tokenCard.leadingAnchor.constraint(equalTo: monthCard.leadingAnchor),
            tokenCard.trailingAnchor.constraint(equalTo: dayCard.trailingAnchor),
            tokenCard.heightAnchor.constraint(equalToConstant: 128),
            tokenCard.topAnchor.constraint(equalTo: monthCard.bottomAnchor, constant: 16),
            tokenCard.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -18),
            trend.leadingAnchor.constraint(equalTo: monthCard.leadingAnchor, constant: 18),
            trend.trailingAnchor.constraint(equalTo: monthCard.trailingAnchor, constant: -18),
            trend.heightAnchor.constraint(equalToConstant: 104),
            trend.centerYAnchor.constraint(equalTo: tokenCard.centerYAnchor),
            split.widthAnchor.constraint(equalToConstant: 1),
            split.leadingAnchor.constraint(equalTo: monthCard.trailingAnchor, constant: 8),
            split.topAnchor.constraint(equalTo: tokenCard.topAnchor, constant: 20),
            split.bottomAnchor.constraint(equalTo: tokenCard.bottomAnchor, constant: -20),
            summary.leadingAnchor.constraint(equalTo: dayCard.leadingAnchor, constant: 18),
            summary.trailingAnchor.constraint(equalTo: dayCard.trailingAnchor, constant: -18),
            summary.centerYAnchor.constraint(equalTo: tokenCard.centerYAnchor)
        ])
        let calendarFirst = [monthCard.leadingAnchor.constraint(equalTo: masthead.leadingAnchor),
            dayCard.leadingAnchor.constraint(equalTo: monthCard.trailingAnchor, constant: 16),
            dayCard.trailingAnchor.constraint(equalTo: masthead.trailingAnchor)]
        NSLayoutConstraint.activate(calendarFirst)
        root.designLayout = { [weak self] _ in
            self?.heading.refreshThemeFont()
        }
        NSLayoutConstraint.activate([
            masthead.topAnchor.constraint(equalTo: root.topAnchor, constant: 6),
            masthead.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 16),
            masthead.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -16),
            masthead.heightAnchor.constraint(equalToConstant: 54),
            monthCard.topAnchor.constraint(equalTo: masthead.bottomAnchor, constant: 6),
            monthCard.widthAnchor.constraint(equalTo: masthead.widthAnchor, multiplier: 0.44),
            dayCard.topAnchor.constraint(equalTo: monthCard.topAnchor),
            dayCard.bottomAnchor.constraint(equalTo: monthCard.bottomAnchor)
        ])
        return root
    }

    private func panel(color: NSColor, border: Bool = true) -> ThemedSurfaceView {
        let view = ThemedSurfaceView()
        view.translatesAutoresizingMaskIntoConstraints = false
        view.wantsLayer = true
        view.surfaceColor = color
        view.layer?.cornerRadius = Theme.cardRadius
        view.layer?.cornerCurve = .continuous
        if border { view.surfaceBorderColor = Palette.line; view.surfaceBorderWidth = 1 }
        return view
    }

    private func row(_ views: [NSView], spacing: CGFloat) -> NSStackView {
        let stack = NSStackView(views: views)
        stack.orientation = .horizontal
        stack.alignment = .centerY
        stack.spacing = spacing
        return stack
    }

    private func column(_ views: [NSView], spacing: CGFloat) -> NSStackView {
        let stack = NSStackView(views: views)
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = spacing
        return stack
    }

    private func embed(_ view: NSView, in parent: NSView, inset: CGFloat, centered: Bool = false) {
        view.translatesAutoresizingMaskIntoConstraints = false
        parent.addSubview(view)
        view.leadingAnchor.constraint(equalTo: parent.leadingAnchor, constant: inset).isActive = true
        view.trailingAnchor.constraint(equalTo: parent.trailingAnchor, constant: -inset).isActive = true
        if centered { view.centerYAnchor.constraint(equalTo: parent.centerYAnchor).isActive = true }
        else {
            view.topAnchor.constraint(equalTo: parent.topAnchor, constant: inset).isActive = true
            view.bottomAnchor.constraint(equalTo: parent.bottomAnchor, constant: -inset).isActive = true
        }
    }

    private func symbol(_ name: String, color: NSColor, size: CGFloat) -> NSImageView {
        let view = NSImageView()
        view.image = NSImage(systemSymbolName: name, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: size, weight: .medium))
        view.contentTintColor = color
        return view
    }

    private func stat(_ title: NSTextField, _ value: NSTextField) -> NSView {
        value.font = .monospacedDigitSystemFont(ofSize: 17, weight: .semibold)
        value.textColor = Theme.text
        return column([title, row([value, label("天", size: 11, color: Theme.secondary)], spacing: 4)], spacing: 1)
    }

    private func swatch(_ level: UsageLevel, size: CGFloat) -> NSView {
        let swatch = panel(color: level.fill, border: level == .none)
        swatch.layer?.cornerRadius = 3
        swatch.layer?.masksToBounds = true
        swatch.widthAnchor.constraint(equalToConstant: size).isActive = true
        swatch.heightAnchor.constraint(equalToConstant: size).isActive = true
        if level == .spent { SpendHatch.cover(swatch) }
        return swatch
    }

    private func buildLegend() {
        legendRow.orientation = .horizontal
        legendRow.alignment = .centerY
        legendRow.spacing = 7
        for level in UsageLevel.grades {
            legendRow.addArrangedSubview(row([swatch(level, size: 10), label(level.title, size: 11, color: Theme.secondary)], spacing: 4))
        }
        legendRow.addArrangedSubview(row([swatch(.spent, size: 10), label("仅用量", size: 11, color: Theme.secondary)], spacing: 4))
        legendRow.addArrangedSubview(legendInfo())
        legendRow.distribution = .equalSpacing
    }

    private func legendInfo() -> NSButton {
        let info = ThemeButton(image: NSImage(systemSymbolName: "info.circle", accessibilityDescription: nil)!, target: self, action: #selector(explainRating(_:)))
        info.isBordered = false
        info.contentTintColor = Theme.accent
        info.setAccessibilityLabel("分档说明")
        info.toolTip = "分档说明"
        info.widthAnchor.constraint(equalToConstant: 22).isActive = true
        info.heightAnchor.constraint(equalToConstant: 22).isActive = true
        return info
    }

    @objc private func explainRating(_ sender: NSButton) {
        if let ratingPopover, ratingPopover.isShown { ratingPopover.performClose(sender); return }
        let width: CGFloat = 262
        let content = column([], spacing: 8)
        content.alignment = .width
        content.wantsLayer = true
        sender.effectiveAppearance.performAsCurrentDrawingAppearance {
            content.layer?.backgroundColor = Theme.surface.cgColor
        }
        content.edgeInsets = NSEdgeInsets(top: 16, left: 18, bottom: 16, right: 18)
        let title = label("每日额度消耗", size: 16, weight: .semibold)
        title.alignment = .left
        content.addArrangedSubview(title)
        for level in UsageLevel.grades {
            let value = label(level.rangeText, size: 12, color: Theme.secondary)
            value.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
            content.addArrangedSubview(row([swatch(level, size: 12), label(level.title, size: 13), NSView(), value], spacing: 7))
        }
        content.addArrangedSubview(separator())
        content.addArrangedSubview(row([swatch(.spent, size: 12), label(UsageLevel.spent.title, size: 12), NSView()], spacing: 7))
        let note = wrappingLabel("空白表示缺少额度样本。色阶取各服务消耗比例的平均值，包含零消耗。订阅按有消耗的最短周期计算，积分和金额按当天首次余额计算。明细中的箭头对比前一天的已记录消耗，今天按当前采样进度计算。", size: 12, color: Theme.secondary, width: width - 36)
        note.alignment = .left
        content.addArrangedSubview(note)
        for item in content.arrangedSubviews {
            item.widthAnchor.constraint(equalTo: content.widthAnchor, constant: -36).isActive = true
        }
        content.widthAnchor.constraint(equalToConstant: width).isActive = true
        let controller = NSViewController()
        controller.view = content
        let size = NSSize(width: width, height: ceil(content.fittingSize.height))
        controller.preferredContentSize = size
        let popover = NSPopover()
        popover.contentViewController = controller
        popover.contentSize = size
        popover.appearance = sender.effectiveAppearance
        popover.behavior = .transient
        popover.animates = !QuotaMotion.reducesMotion
        ratingPopover = popover
        popover.show(relativeTo: sender.bounds, of: sender, preferredEdge: .maxY)
    }

    @objc private func previousDay() { moveDay(-1) }
    @objc private func nextDay() { moveDay(1) }

    @objc private func previousMonth() { select(month?.previous) }
    @objc private func nextMonth() { select(month?.next) }

    private func moveDay(_ step: Int) {
        guard let current = Self.dateFormatter.date(from: selectedDay) else { return }
        select(calendar.date(byAdding: .day, value: step, to: current))
    }

    private func select(_ date: Date?) {
        guard let date else { return }
        let key = Self.dateFormatter.string(from: date)
        guard month?.keys.contains(key) == true else { return }
        if let cell = cellsByDay[key], cell.isEnabled { showDay(cell); return }
        let forward = key > selectedDay
        tokenPopover?.close()
        selectedDay = key
        refresh(loadUsage: false)
        QuotaMotion.page(calendarStack, forward: forward)
        QuotaMotion.page(trend, forward: forward)
        QuotaMotion.reveal(detailRows, duration: QuotaMotion.feedback, initial: 0.55)
    }

    @objc private func goToToday() {
        if month?.keys.last == Self.dateFormatter.string(from: Date()) { select(Date()) }
        else { selectedDay = ""; refresh() }
    }

    func refreshAppearance() {
        guard let content = window?.contentView else { return }
        ratingPopover?.close()
        tokenPopover?.close()
        Theme.refreshViews(content)
        refresh(loadUsage: false)
    }

    func refreshForExternalSnapshot() {
        guard isWindowLoaded else { return }
        refresh()
    }

    /// Compare two observations only when the day, primary weekly meter and
    /// server deadline match. Keep this lower bound out of the persisted ledger.
    static func weeklyLowerBound(_ entry: UsageHistoryEntry, first: LocalUsageSummary.WeeklySample?) -> Double? {
        guard entry.provider == "codex", entry.windows?.count == 1, entry.windows?["本周"] != nil,
              entry.recordedDailyTotals.keys.allSatisfy({ $0 == "周期：本周" }), let first,
              let end = entry.windowEnds?["本周"], abs(end / 1000 - first.reset) <= 5,
              let stamp = FlexibleDateParser.date(from: entry.updatedAt)?.timeIntervalSince1970,
              first.time < stamp, stamp < first.reset, first.time >= stamp - 90_000,
              HistoryStore.dayKey(Date(timeIntervalSince1970: first.time)) == entry.date,
              let used = entry.usedPercent, (0...100).contains(used), (0...100).contains(first.used),
              used - first.used > (entry.recordedDailyTotals["周期：本周"] ?? 0) else { return nil }
        return used - first.used
    }

    private var lowerBoundDays = Set<String>()

    private func refresh(loadUsage: Bool = true) {
        let now = Date()
        let requested = Self.dateFormatter.date(from: selectedDay) ?? now
        let today = calendar.startOfDay(for: now)
        let age = calendar.dateComponents([.day], from: calendar.startOfDay(for: requested), to: today).day ?? -1
        if !(0..<HistoryStore.retentionDays).contains(age) { selectedDay = Self.dateFormatter.string(from: now) }
        let page = HistoryStore.month(containing: Self.dateFormatter.date(from: selectedDay) ?? now, now: now, calendar: calendar)
        month = page
        monthBack.isEnabled = page.previous != nil
        monthForward.isEnabled = page.next != nil
        let monthNumber = calendar.component(.month, from: page.start)
        monthLabel.stringValue = "\(calendar.component(.year, from: page.start))年\(monthNumber)月"
        monthLabel.font = .monospacedDigitSystemFont(ofSize: 17, weight: .semibold)
        monthLabel.refreshTracking()
        let config = ConfigStore()
        let enabled = visibleIDs(in: config)
        var localUsageProviders = Set(enabled).intersection(["codex", "opencode"])
        if !config.bool("providers.opencode.costEnabled", default: true) { localUsageProviders.remove("opencode") }
        if localDays.isEmpty || loadedProviders != localUsageProviders {
            loadedProviders = localUsageProviders
            localDays = LocalUsageStore.shared.archivedSummaries(for: page.keys, providers: localUsageProviders)
            previewingArchive = !localDays.isEmpty
        }
        var entries = HistoryStore.shared.entries(in: page)
        lowerBoundDays.removeAll(keepingCapacity: true)
        if localUsageProviders.contains("codex") {
            for i in entries.indices where entries[i].provider == "codex" {
                let key = entries[i].date
                if let floor = Self.weeklyLowerBound(entries[i], first: localDays[key]?.firstWeekly) {
                    entries[i].dailyTotals = ["周期：本周": floor]
                    lowerBoundDays.insert(key)
                }
            }
        }
        let entriesByProvider = Dictionary(grouping: entries, by: \.provider)
        let ids = enabled + entriesByProvider.keys.filter { !enabled.contains($0) }.sorted()
        let activeDates = Set(entriesByProvider.values.flatMap { $0.filter(\.hasQuotaSpend).map(\.date) })
        let monthPrefix = Self.dateFormatter.string(from: page.start).prefix(7)
        let activeDays = activeDates.filter { $0.hasPrefix(monthPrefix) }.count
        let streak = Self.currentStreak(activeDates: activeDates, now: now, calendar: calendar)
        activeTitle.stringValue = "\(monthNumber) 月有消耗"
        activeCount.stringValue = String(activeDays)
        streakCount.stringValue = String(streak)
        entriesForDay = Dictionary(grouping: entries, by: \.date)
        cellsByDay.removeAll(keepingCapacity: true)
        let focusedDay = window?.firstResponder as? HistoryDayCell


        var cells: [HistoryDayCell] = []
        for slot in page.days {
            guard let date = slot else {
                cells.append(HistoryDayCell(day: nil, level: .unrecorded, tooltip: nil))
                continue
            }
            let day = calendar.component(.day, from: date)
            let key = Self.dateFormatter.string(from: date)
            var details: [String] = []
            for id in ids {
                guard let entry = entriesByProvider[id]?.first(where: { $0.date == key }) else { continue }
                let values = Self.consumptionLines(entry, weeklyFloor: id == "codex" && lowerBoundDays.contains(key))
                let value = values.isEmpty ? "用量未知" : values.joined(separator: " · ")
                details.append(ProviderStyles.style(for: id).shortName + " · " + value)
            }
            let dayRecords = (entriesForDay[key] ?? []).sorted {
                (ids.firstIndex(of: $0.provider) ?? ids.count) < (ids.firstIndex(of: $1.provider) ?? ids.count)
            }
            entriesForDay[key] = dayRecords
            let level = UsageLevel.forDay(dayRecords)
            let available = date >= page.firstAvailable && date <= page.lastAvailable
            let summary = consumptionSummary(dayRecords).map { lowerBoundDays.contains(key) ? $0 + "（含下限）" : $0 }
            if let summary { details.insert(summary, at: 0) }
            let tip = key + "\n" + (details.isEmpty ? "当天没有用量记录" : details.joined(separator: "\n"))
            let cell = HistoryDayCell(day: day, level: level, tooltip: available ? tip : (date > now ? "未来日期" : "超出本机保留范围"), isToday: calendar.isDateInToday(date))
            cell.identifier = NSUserInterfaceItemIdentifier(key)
            cellsByDay[key] = cell
            if let summary = localDays[key] { cell.applyUsage(summary) }
            let accessibleDay = [key, !available ? "不可选" : summary ?? (level == .unrecorded ? "没有用量记录" : level.title), calendar.isDateInToday(date) ? "今天" : ""]
            cell.setAccessibilityLabel(accessibleDay.filter { !$0.isEmpty }.joined(separator: "，"))
            cell.setAccessibilityHelp(available ? "选择日期，查看当日明细" : nil)
            cell.isEnabled = available
            cell.alphaValue = available ? 1 : 0.35
            cell.target = self
            cell.action = #selector(showDay(_:))
            cells.append(cell)
        }
        dayButtons = cells.filter(\.isEnabled)
        if loadUsage, usageRequest == nil || requestedProviders != localUsageProviders || requestedLastDay != page.keys.last {
            loadLocalUsage(for: page.keys, providers: localUsageProviders)
        }
        for cell in dayButtons {
            cell.onMove = { [weak self, weak cell] delta in
                guard let self, let key = cell?.identifier?.rawValue,
                      let date = Self.dateFormatter.date(from: key) else { return }
                self.select(self.calendar.date(byAdding: .day, value: delta, to: date))
                if let target = self.cellsByDay[self.selectedDay] { self.window?.makeFirstResponder(target) }
            }
        }
        if let initial = dayButtons.first(where: { $0.identifier?.rawValue == selectedDay }) ?? dayButtons.last {
            showDay(initial)
        } else { detailRows.arrangedSubviews.forEach { $0.removeFromSuperview() }; selectedDate.stringValue = ""; weekdayLabel.stringValue = "" }
        calendarStack.replaceDays(cells)
        if let key = focusedDay?.identifier, let button = dayButtons.first(where: { $0.identifier == key }) { window?.makeFirstResponder(button) }
    }


    private var requestedProviders = Set<String>()
    private var requestedLastDay: String?

    private func loadLocalUsage(for days: [String], providers: Set<String>) {
        guard !days.isEmpty else { return }
        usageRequest?.cancel()
        requestedProviders = providers
        requestedLastDay = days.last
        usageRequest = LocalUsageStore.shared.summaries(for: days, providers: providers) { [weak self] summaries in
            guard let self else { return }
            self.usageRequest = nil
            self.previewingArchive = false
            let initial = self.localDays.isEmpty
            let changed = summaries.contains { day, data in
                guard data.firstWeekly != self.localDays[day]?.firstWeekly else { return false }
                return self.lowerBoundDays.contains(day) || self.entriesForDay[day]?.contains {
                    Self.weeklyLowerBound($0, first: data.firstWeekly) != nil
                } == true
            }
            self.localDays = summaries
            if changed {
                self.refresh(loadUsage: false) // showDay also updates the Token trend.
            } else {
                self.updateUsage(week: self.week)
            }
            for (day, summary) in summaries { self.cellsByDay[day]?.applyUsage(summary) }
            if self.tokenPopover?.isShown == true {
                if self.tokenDetails.isHidden { self.tokenPopover?.close() }
                else { self.presentTokenDetail(self.tokenDetails) }
            }
            if initial { QuotaMotion.settle(self.trend); QuotaMotion.settle(self.tokenTotal) }
        }
    }

    private func updateUsage(week: [(key: String, date: String)]) {
        let summary = localDays[selectedDay] ?? LocalUsageSummary()
        tokenTitle.stringValue = selectedDate.stringValue + " 本机 Token"
        let spend = entriesForDay[selectedDay]?.contains(where: \.hasQuotaSpend) == true
        let reading = usageRequest != nil && localDays.isEmpty
        tokenDetails.isHidden = summary.tokens == 0
        tokenDetails.isEnabled = !tokenDetails.isHidden
        tokenTotal.stringValue = summary.codexTokens > 0 && summary.openCodeTokens > 0
            ? LocalUsageStore.tokenText(summary.tokens) : ""
        tokenTotal.isHidden = tokenTotal.stringValue.isEmpty
        tokenTotal.toolTip = summary.tokens > 0 ? summary.tokens.formatted() + " Token" : nil
        sourceRow.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (id, count) in [("codex", summary.codexTokens), ("opencode", summary.openCodeTokens)] where count > 0 {
            let name = ProviderStyles.style(for: id).shortName
            let value = label(LocalUsageStore.tokenText(count), size: 16, weight: .semibold, color: Theme.accent, monospaced: true)
            value.toolTip = name + "  " + count.formatted() + " Token"
            value.setAccessibilityLabel(value.toolTip)
            let group = row([ProviderMarkView(provider: id, size: 19), label(name, size: 13, weight: .medium), value], spacing: 6)
            sourceRow.addArrangedSubview(group)
        }
        sourceRow.isHidden = sourceRow.arrangedSubviews.isEmpty
        sourceNote.isHidden = !sourceRow.isHidden
        sourceNote.stringValue = reading ? "正在核对本机记录…" :
            spend ? "有额度消耗，未找到本机 Token 记录" : "当天没有本机 Token 记录"
        if previewingArchive && summary.tokens == 0 { sourceNote.stringValue = "上次统计未找到当天记录，正在核对…" }
        tokenTitle.toolTip = previewingArchive ? "显示上次统计，正在核对本机记录" : nil
        trend.update(week.map { key, date in
            let count = localDays[key]?.tokens ?? 0
            return TokenDay(date: date, count: count > 0 ? count : nil,
                            spent: entriesForDay[key]?.contains(where: \.hasQuotaSpend) == true,
                            selectable: month?.keys.contains(key) == true)
        }, loading: reading, preview: previewingArchive)
    }

    private var week: [(key: String, date: String)] {
        guard let date = Self.dateFormatter.date(from: selectedDay) else { return [] }
        return (-6...0).compactMap { offset in
            guard let d = calendar.date(byAdding: .day, value: offset, to: date) else { return nil }
            return (Self.dateFormatter.string(from: d), "\(calendar.component(.month, from: d))/\(calendar.component(.day, from: d))")
        }
    }

    @objc private func showTokenDetail(_ sender: NSButton) {
        if let tokenPopover, tokenPopover.isShown { tokenPopover.close(); return }
        presentTokenDetail(sender)
    }

    private func presentTokenDetail(_ sender: NSButton) {
        guard let data = localDays[selectedDay] else { return }
        let title = label(tokenTitle.stringValue, size: 15, weight: .semibold)
        title.alignment = .left
        let content = column([title], spacing: 9)
        content.wantsLayer = true
        sender.effectiveAppearance.performAsCurrentDrawingAppearance {
            content.layer?.backgroundColor = Theme.surface.cgColor
        }
        content.edgeInsets = NSEdgeInsets(top: 16, left: 18, bottom: 16, right: 18)
        content.alignment = .width
        func note(_ text: String) {
            let line = wrappingLabel(text, size: 12, color: Theme.secondary, width: 286)
            line.alignment = .left
            content.addArrangedSubview(line)
        }
        if data.tokens > 0 {
            for (name, count) in [("Codex", data.codexTokens), ("OpenCode", data.openCodeTokens),
                                  ("输入", data.inputTokens), ("缓存读取", data.cachedTokens), ("输出", data.outputTokens)] {
                if (name == "Codex" || name == "OpenCode") && count == 0 { continue }
                if name == "输入" { content.addArrangedSubview(separator()) }
                content.addArrangedSubview(row([label(name, size: 13), NSView(),
                    label(count.formatted(), size: 13, weight: .medium, monospaced: true)], spacing: 6))
            }
            let delta = data.tokens - data.inputTokens - data.outputTokens
            if delta != 0 { note("日志总量与输入、输出之和相差 " + abs(delta).formatted() + " Token。") }
            if !data.models.isEmpty { note("日志中出现的模型 · " + data.models.sorted().joined(separator: "、")) }
        } else {
            note("当天未找到本机 Token 明细。额度变化无法换算成 Token。")
        }
        if lowerBoundDays.contains(selectedDay) {
            note("本周消耗下限取同一重置周期内，本机首条周用量与额度快照的差值。首条记录之前的消耗未知。")
        }
        if previewingArchive {
            note("这是上次统计的结果，正在核对本机记录。")
        } else if !data.retainedSources.isEmpty {
            let sources = data.retainedSources.sorted().map { ProviderStyles.style(for: $0).shortName }
            note(sources.joined(separator: "、") + " 的原始记录不完整，已计入此前留存的本机用量。")
        }
        if data.hasCost { note("OpenCode 估算费用 " + CostStore.formatMoney(data.costUSD)) }
        content.addArrangedSubview(separator())
        let sources = [data.codexTokens > 0 ? "Codex 会话日志" : nil,
                       data.openCodeTokens > 0 ? "OpenCode 数据库" : nil].compactMap { $0 }
        note("仅统计本机" + sources.joined(separator: "和") + "，缓存不重复计入。")
        content.widthAnchor.constraint(equalToConstant: 322).isActive = true
        let controller = NSViewController()
        controller.view = content
        controller.preferredContentSize = content.fittingSize
        if let existing = tokenPopover, existing.isShown {
            existing.contentViewController = controller
            existing.contentSize = controller.preferredContentSize
            return
        }
        let popover = NSPopover()
        popover.contentViewController = controller
        popover.contentSize = controller.preferredContentSize
        popover.behavior = .transient
        popover.animates = !QuotaMotion.reducesMotion
        popover.appearance = sender.effectiveAppearance
        tokenPopover = popover
        popover.show(relativeTo: sender.bounds, of: sender, preferredEdge: .maxY)
    }

    @objc private func showDay(_ sender: NSButton) {
        guard let key = sender.identifier?.rawValue, let date = Self.dateFormatter.date(from: key) else { return }
        let changed = !selectedDay.isEmpty && selectedDay != key
        let previousDay = cellsByDay[selectedDay]
        let forward = key > selectedDay
        if changed { tokenPopover?.close() }
        selectedDay = key
        prev.isEnabled = key != month?.keys.first
        next.isEnabled = key != month?.keys.last
        selectedDate.stringValue = "\(calendar.component(.month, from: date))月\(calendar.component(.day, from: date))日"
        selectedDate.identifier = NSUserInterfaceItemIdentifier("selected-history-date")
        weekdayLabel.stringValue = ["星期日","星期一","星期二","星期三","星期四","星期五","星期六"][calendar.component(.weekday, from: date) - 1]
        detailRows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let records = entriesForDay[key] ?? []
        let days = week
        updateUsage(week: days)
        if records.isEmpty {
            let empty = column([symbol("calendar.badge.clock", color: Theme.secondary, size: 28),
                                label("当天没有额度快照", size: 13, color: Theme.secondary)], spacing: 9)
            empty.alignment = .centerX
            let placeholder = NSView()
            detailRows.addArrangedSubview(placeholder)
            placeholder.addSubview(empty)
            empty.translatesAutoresizingMaskIntoConstraints = false
            NSLayoutConstraint.activate([
                placeholder.widthAnchor.constraint(equalTo: detailRows.widthAnchor),
                placeholder.heightAnchor.constraint(equalToConstant: 156),
                empty.centerXAnchor.constraint(equalTo: placeholder.centerXAnchor),
                empty.centerYAnchor.constraint(equalTo: placeholder.centerYAnchor)
            ])
        } else {
            for (index, entry) in records.enumerated() {
                if index > 0 { detailRows.addArrangedSubview(separator()) }
                let line = serviceRow(entry, days: days)
                detailRows.addArrangedSubview(line)
                if let clip = detailRows.enclosingScrollView?.contentView {
                    let height = line.heightAnchor.constraint(equalTo: clip.heightAnchor,
                        multiplier: 1 / CGFloat(max(5, records.count)), constant: -1)
                    height.priority = .defaultHigh
                    height.isActive = true
                }
            }
        }
        for item in detailRows.arrangedSubviews {
            item.widthAnchor.constraint(equalTo: detailRows.widthAnchor).isActive = true
        }
        if changed { detailRows.enclosingScrollView?.contentView.scroll(to: .zero) }
        for day in dayButtons { day.selectedDate = day === sender }
        if changed {
            QuotaMotion.reveal(detailRows, duration: QuotaMotion.feedback, initial: 0.55)
            QuotaMotion.page(trend, forward: forward)
            QuotaMotion.settle(tokenTotal)
            QuotaMotion.settle(selectedDate)
            if let previousDay, previousDay.superview === calendarStack, sender.superview === calendarStack {
                QuotaMotion.glide(from: previousDay, to: sender, in: calendarStack, calendar: true)
            }
        }
    }

    private func separator() -> NSView {
        let line = ThemedSurfaceView()
        line.wantsLayer = true
        line.surfaceColor = Palette.line.withAlphaComponent(0.7)
        line.heightAnchor.constraint(equalToConstant: 1).isActive = true
        return line
    }

    private func ledgerLine(_ service: NSView, _ spent: NSView, _ left: NSTextField) -> NSStackView {
        let line = row([service, spent, left], spacing: 12)
        service.setContentHuggingPriority(.init(1), for: .horizontal)
        // Keep the two readings together when the window is widened.
        let ideal = spent.widthAnchor.constraint(equalTo: line.widthAnchor, multiplier: 0.29)
        ideal.priority = .defaultHigh
        NSLayoutConstraint.activate([
            ideal, spent.widthAnchor.constraint(lessThanOrEqualToConstant: 140),
            left.widthAnchor.constraint(equalTo: spent.widthAnchor)
        ])
        left.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return line
    }

    private func ledgerReading(_ value: String, measured: Bool, accent: Bool) -> NSTextField {
        let field = label(value, size: measured ? 15 : 13,
                          weight: accent ? .semibold : (measured ? .medium : .regular),
                          color: accent ? Theme.accent : (measured ? Theme.text : Theme.secondary), monospaced: true)
        field.alignment = .left
        if measured, let space = value.firstIndex(of: " "), value[..<space].contains(where: \.isNumber) {
            let reading = NSMutableAttributedString(attributedString: field.attributedStringValue)
            reading.addAttributes([.font: Theme.bodyFont(size: 12, weight: .regular), .foregroundColor: Theme.secondary],
                                  range: NSRange(space..., in: value))
            field.attributedStringValue = reading
        }
        return field
    }

    private func serviceRow(_ entry: UsageHistoryEntry, days: [(key: String, date: String)]) -> NSView {
        let style = ProviderStyles.style(for: entry.provider)
        let name = label(style.shortName, size: 14, weight: .medium)
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let mark = ProviderMarkView(provider: entry.provider, size: 21)
        let identity = row([mark, name, NSView()], spacing: 5)
        let lowerBound = entry.provider == "codex" && lowerBoundDays.contains(entry.date)
        let values = Self.consumptionLines(entry, weeklyFloor: lowerBound)
        let primary = Self.dailyReading(entry, values: values)
        var remainder = "—"
        if let value = entry.balance, let unit = entry.balanceUnit {
            remainder = Self.displayConsumption(value, unit: unit)
        } else if let value = entry.remainingPercent {
            remainder = ((entry.windows?.count ?? 0) > 1 ? "最低 " : "") + Self.percentText(value)
        }
        let used = ledgerReading(primary, measured: entry.hasQuotaSpend, accent: entry.hasQuotaSpend)
        let balance = ledgerReading(remainder, measured: remainder != "—", accent: false)
        let amount = column([used], spacing: 2)
        used.widthAnchor.constraint(equalTo: amount.widthAnchor).isActive = true
        used.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        if !lowerBound, !values.isEmpty, let previousKey = days.dropLast().last?.key,
           !(entry.provider == "codex" && lowerBoundDays.contains(previousKey)),
           let previous = entriesForDay[previousKey]?.first(where: { $0.provider == entry.provider }),
           let change = Self.comparison(entry, previous: previous) {
            let icon = symbol(change.icon, color: Theme.secondary, size: 10)
            icon.setAccessibilityElement(false)
            let caption = label(change.caption, size: 11, color: Theme.secondary)
            caption.refreshTracking()
            let context = row([icon, caption], spacing: 4)
            context.setAccessibilityElement(true)
            context.setAccessibilityLabel(change.caption)
            amount.addArrangedSubview(context)
        }
        let line = ledgerLine(identity, amount, balance)
        line.identifier = NSUserInterfaceItemIdentifier("ledger-row")
        line.heightAnchor.constraint(greaterThanOrEqualToConstant: amount.arrangedSubviews.count > 1 ? 42 : 30).isActive = true
        line.heightAnchor.constraint(lessThanOrEqualToConstant: 54).isActive = true
        var detail = [style.shortName, "当日消耗 " + primary, "剩余 " + remainder] + values.dropFirst()
        if lowerBound { detail.append("同周期内已观测的最小增量，早于首条记录的消耗未知") }
        let resets = entry.windowResets?.values.reduce(0, +) ?? 0
        if resets > 0 { detail.append("重置 \(resets) 次") }
        if let stamp = entry.updatedAt, let time = ISO8601DateFormatter.flexible.date(from: stamp) {
            detail.append("采样 " + time.formatted(date: .omitted, time: .shortened))
        }
        let weekReadings = days.compactMap { key, date -> String? in
            guard let sample = entriesForDay[key]?.first(where: { $0.provider == entry.provider }) else { return nil }
            let floor = entry.provider == "codex" && lowerBoundDays.contains(key)
            let text = Self.consumptionLines(sample, weeklyFloor: floor).joined(separator: "、")
            return text.isEmpty ? nil : date + "  " + text
        }
        var tip = detail.joined(separator: " · ")
        if weekReadings.count > 1 { tip += "\n" + weekReadings.joined(separator: "\n") }
        if let ratio = entry.consumptionPercent, ratio > 0, entry.balanceUnit != nil {
            tip += "\n占当日首次余额的 " + Self.percentText(ratio)
        }
        line.toolTip = tip
        used.toolTip = line.toolTip
        balance.toolTip = line.toolTip
        used.setAccessibilityLabel(style.shortName + " 当日消耗")
        used.setAccessibilityHelp(tip)
        balance.setAccessibilityLabel(style.shortName + " 剩余额度")
        return line
    }

    static func percentText(_ value: Double) -> String {
        if value > 0 && value < 0.1 { return "<0.1%" }
        return ((value * 10).rounded(.down) / 10).formatted(.number.precision(.fractionLength(0...1))) + "%"
    }

    static func displayConsumption(_ amount: Double, unit: String) -> String {
        if unit.hasPrefix("周期：") {
            return String(unit.dropFirst(3)) + " " + (amount > 0 && amount < 0.01 ? "<0.01" : amount.formatted()) + "%"
        }
        if amount > 0 && amount < 0.01 { return "<" + displayConsumption(0.01, unit: unit) }
        if ["CNY", "USD", "EUR", "GBP"].contains(unit) {
            return amount.formatted(.currency(code: unit).locale(Locale(identifier: "zh_CN")))
        }
        return amount.formatted(.number.precision(.fractionLength(0...2))) + " " + unit
    }

    private func consumptionSummary(_ records: [UsageHistoryEntry]) -> String? {
        guard let average = UsageHistoryEntry.averageConsumption(records),
              average > 0 || !records.contains(where: \.hasQuotaSpend) else { return nil }
        let count = records.compactMap(\.consumptionPercent).count
        let label = "\(count) 家平均消耗约 "
        return label + Self.percentText(average)
    }

    private static func dailyReading(_ entry: UsageHistoryEntry, values: [String]) -> String {
        if entry.observedZero { return "未见消耗" }
        guard let first = values.first else { return entry.balance != nil ? "仅余额" : "未记录" }
        if let period = entry.smallestPeriodName, first.hasPrefix(period + " ") {
            let unit = ["本周": "周额度", "本月": "月额度", "本日": "日额度"][period] ?? period
            return String(first.dropFirst(period.count + 1)) + " " + unit
        }
        return first
    }

    // Compare observations, never a wallet against its opening balance or different quota windows.
    static func comparison(_ entry: UsageHistoryEntry, previous: UsageHistoryEntry) -> (icon: String, caption: String)? {
        guard entry.provider == previous.provider, let id = entry.identity, !id.isEmpty,
              id == previous.identity, entry.plan == previous.plan,
              entry.balanceUnit == previous.balanceUnit,
              let unit = entry.balanceUnit ?? entry.smallestPeriodName.map({ "周期：" + $0 }),
              let current = entry.recordedDailyTotals[unit], current.isFinite, current > 0,
              let prior = previous.recordedDailyTotals[unit], prior.isFinite, prior >= 0,
              entry.recordedDailyTotals.count == 1, previous.recordedDailyTotals.count == 1,
              [entry, previous].allSatisfy({ day in
                  (day.walletSamples?.keys.allSatisfy { $0 == id } ?? true) &&
                  (day.openingBalances?.keys.allSatisfy { $0 == id } ?? true)
              }) else { return nil }
        if prior == 0 {
            return previous.observedZero ? ("arrow.up.right", "前一天未见消耗") : nil
        }
        guard displayConsumption(current, unit: unit) != displayConsumption(prior, unit: unit) else { return nil }
        return current > prior ? ("arrow.up.right", "高于前一天") : ("arrow.down.right", "低于前一天")
    }

    static func consumptionLines(_ entry: UsageHistoryEntry, weeklyFloor: Bool = false) -> [String] {
        let totals = entry.recordedDailyTotals
        let known = totals.filter { $0.key.hasPrefix("周期：") || ["积分", "额度"].contains($0.key) || Locale.commonISOCurrencyCodes.contains($0.key) }
        let positive = known.filter { !$0.key.hasPrefix("周期：") && $0.value > 0 }.sorted { $0.key < $1.key }
        var lines = positive.map { displayConsumption($0.value, unit: $0.key) }
        let chosenPeriod = entry.smallestPeriodName
        if let chosenPeriod, let amount = known["周期：" + chosenPeriod] {
            if amount > 0 {
                if weeklyFloor && chosenPeriod == "本周" {
                    lines.append(amount < 0.01 ? "本周 >0%" : "本周 ≥" + amount.formatted(.number.rounded(rule: .down).precision(.fractionLength(0...2))) + "%")
                } else {
                    lines.append(displayConsumption(amount, unit: "周期：" + chosenPeriod))
                }
            } else if entry.observedZero {
                lines.append("0%")
            }
        } else if lines.isEmpty, entry.observedZero {
            if let unit = entry.balanceUnit, known[unit] != nil { return [displayConsumption(0, unit: unit)] }
            if let unit = known.keys.sorted().first { return [displayConsumption(0, unit: unit)] }
        }
        if let cost = entry.cost, cost > 0, let unit = entry.costCurrency {
            lines.append("花费 " + displayConsumption(cost, unit: unit))
        }
        return lines
    }

    static func currentStreak(activeDates: Set<String>, now: Date, calendar: Calendar = .current) -> Int {
        let active = activeDates
        var day = now
        var count = 0
        while true {
            let key = Self.dateFormatter.string(from: day)
            guard active.contains(key) else { break }
            count += 1
            guard let previous = calendar.date(byAdding: .day, value: -1, to: day) else { break }
            day = previous
        }
        return count
    }
}

private enum Palette {
    static let paper = Theme.background
    static let calendar = Theme.surfaceAlt
    static let line = Theme.separator
    static let forest = Theme.forest
    static let mint = Theme.mint
    static let selection = Theme.accent
}

private final class LedgerStack: NSStackView {
    override var isFlipped: Bool { true }
}

enum UsageLevel {
    case unrecorded, spent, none, light, medium, dark
    static let grades: [Self] = [.none, .light, .medium, .dark]

    static func forDay(_ records: [UsageHistoryEntry]) -> Self {
        if let ratio = UsageHistoryEntry.averageConsumption(records), ratio > 0 {
            return ratio >= 30 ? .dark : ratio >= 10 ? .medium : .light
        }
        if records.contains(where: \.hasQuotaSpend) { return .spent }
        return records.contains { $0.consumptionPercent == 0 || $0.observedZero } ? .none : .unrecorded
    }

    var title: String {
        switch self {
        case .unrecorded: return ""
        case .spent: return "已使用"
        case .none: return "零消耗"
        case .light: return "<10%"
        case .medium: return "10–<30%"
        case .dark: return "≥30%"
        }
    }

    var rangeText: String {
        switch self {
        case .none: return "0%"
        case .light: return "大于 0%，不足 10%"
        case .medium: return "10% 至不足 30%"
        case .dark: return "30% 及以上"
        case .spent, .unrecorded: return ""
        }
    }

    var fill: NSColor {
        switch self {
        case .unrecorded: return .clear
        case .none: return Theme.heatIdle
        case .spent, .light: return Theme.heatLight
        case .medium: return Theme.heatMedium
        case .dark: return Theme.heatHigh
        }
    }
}

private final class SpendHatch: NSView {
    static func cover(_ parent: NSView) {
        let hatch = SpendHatch(frame: parent.bounds)
        hatch.autoresizingMask = [.width, .height]
        hatch.setAccessibilityElement(false)
        parent.addSubview(hatch)
    }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func draw(_ dirtyRect: NSRect) {
        let stripes = NSBezierPath()
        for x in stride(from: -bounds.height, to: bounds.width, by: 7) {
            stripes.move(to: NSPoint(x: x, y: 0))
            stripes.line(to: NSPoint(x: x + bounds.height, y: bounds.height))
        }
        Theme.accent.withAlphaComponent(0.25).setStroke()
        stripes.stroke()
    }
}

private final class MonthGrid: NSView {
    private var days: [NSButton] = []
    override var isFlipped: Bool { true }
    func replaceDays(_ cells: [NSButton]) {
        days.forEach { $0.removeFromSuperview() }
        days = cells
        for cell in cells {
            cell.translatesAutoresizingMaskIntoConstraints = true
            addSubview(cell)
        }
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let width = max(0, (bounds.width - 30) / 7)
        let rows = CGFloat(max(1, (days.count + 6) / 7))
        let height = max(0, (bounds.height - (rows - 1) * 5) / rows)
        for (index, cell) in days.enumerated() {
            cell.frame = NSRect(x: CGFloat(index % 7) * (width + 5), y: CGFloat(index / 7) * (height + 5), width: width, height: height)
        }
    }
}

private final class HistoryDayCell: NSButton {
    var onMove: ((Int) -> Void)?
    var selectedDate = false {
        didSet {
            guard selectedDate != oldValue else { return }
            applyStyle()
            setAccessibilitySelected(selectedDate)
        }
    }
    private let number = ThemedLabel(labelWithString: "")
    private let isToday: Bool
    private let level: UsageLevel
    private var dayTracking: NSTrackingArea?
    private var hovered = false
    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let dayTracking { removeTrackingArea(dayTracking) }
        guard isEnabled else { dayTracking = nil; return }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self)
        dayTracking = area
        addTrackingArea(area)
    }
    override func mouseEntered(with event: NSEvent) { hovered = true; applyStyle() }
    override func mouseExited(with event: NSEvent) { hovered = false; applyStyle() }
    init(day: Int?, level: UsageLevel, tooltip: String?, isToday: Bool = false) {
        self.isToday = isToday
        self.level = level
        super.init(frame: .zero)
        isBordered = false
        title = ""
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false
        layer?.cornerRadius = 7
        layer?.cornerCurve = .continuous
        toolTip = tooltip
        setAccessibilityLabel(tooltip ?? day.map(String.init) ?? "")
        setAccessibilityElement(day != nil)
        if day != nil { setAccessibilityRole(.button) }
        isEnabled = day != nil
        if level == .spent { layer?.masksToBounds = true; SpendHatch.cover(self) }
        // A second visual encoding when macOS requests differentiation without color.
        if NSWorkspace.shared.accessibilityDisplayShouldDifferentiateWithoutColor,
           let grade = UsageLevel.grades.firstIndex(of: level), grade > 0 {
            let line = ThemedSurfaceView()
            line.wantsLayer = true
            line.surfaceColor = level == .dark ? Theme.dynamic(.white, Theme.hex(0x102921)) : Theme.text
            line.translatesAutoresizingMaskIntoConstraints = false
            addSubview(line)
            NSLayoutConstraint.activate([line.topAnchor.constraint(equalTo: topAnchor, constant: 5),
                line.centerXAnchor.constraint(equalTo: centerXAnchor), line.heightAnchor.constraint(equalToConstant: 2),
                line.widthAnchor.constraint(equalToConstant: CGFloat(grade * 6))])
        }
        if let day {
            number.stringValue = String(day)
            number.alignment = .center
            number.setAccessibilityElement(false)
            number.translatesAutoresizingMaskIntoConstraints = false
            addSubview(number)
            number.centerXAnchor.constraint(equalTo: centerXAnchor).isActive = true
            number.centerYAnchor.constraint(equalTo: centerYAnchor).isActive = true
        }
        applyStyle()
    }
    required init?(coder: NSCoder) { fatalError() }

    func applyUsage(_ summary: LocalUsageSummary) {
        // Calendar cells stay purely a date grid. Token/cost live in the selected-day
        // detail and the tooltip; putting numbers under every date made the month
        // unreadable at this cell size.
        guard !summary.isEmpty else { return }
        var tip = (toolTip ?? "").replacingOccurrences(of: "当天没有用量记录", with: "当天没有额度快照")
        if let range = tip.range(of: "\nToken ") { tip = String(tip[..<range.lowerBound]) }
        tip += "\nToken \(summary.tokens)"
        if summary.hasCost { tip += " · 成本 " + CostStore.formatMoney(summary.costUSD) }
        toolTip = tip
        setAccessibilityHelp(tip)
    }

    override func viewDidChangeEffectiveAppearance() { super.viewDidChangeEffectiveAppearance(); applyStyle() }
    override var acceptsFirstResponder: Bool { isEnabled && !number.stringValue.isEmpty }
    override var focusRingMaskBounds: NSRect { bounds }
    override func drawFocusRingMask() {
        let radius = layer?.cornerRadius ?? 7
        NSBezierPath(roundedRect: bounds, xRadius: radius, yRadius: radius).fill()
    }
    override func keyDown(with event: NSEvent) {
        if let delta = [123: -1, 124: 1, 125: 7, 126: -7][Int(event.keyCode)], let onMove { onMove(delta) }
        else { super.keyDown(with: event) }
    }
    private func applyStyle() {
        layer?.cornerRadius = 7
        layer?.backgroundColor = level.fill.resolvedCGColor()
        let outline: NSColor = selectedDate ? Theme.text : hovered ? Theme.accent : Palette.line
        layer?.borderColor = outline.resolvedCGColor()
        layer?.borderWidth = selectedDate ? 2.5 : hovered ? 1.5 : (level == .none ? 0.7 : 0)
        number.font = .monospacedDigitSystemFont(ofSize: 14, weight: selectedDate || (level != .unrecorded && level != .none) ? .semibold : .regular)
        let strongFillText = Theme.dynamic(.white, Theme.hex(0x102921))
        number.textColor = level == .dark ? strongFillText : Theme.text
        if isToday && !selectedDate {
            layer?.borderWidth = 1.5
            layer?.borderColor = Theme.accent.resolvedCGColor()
        }
    }
}


struct TokenDay: Equatable {
    let date: String
    let count: Int?
    let spent: Bool
    var selectable = true
    var quotaOnly: Bool { spent && count == nil }
    var reading: String { count?.formatted() ?? (spent ? "有额度消耗，缺少本机 Token" : "无记录") }
}

/// Trailing seven local days. A missing observation never represents zero usage.
private final class TokenTrend: NSView {
    var onSelect: ((Int) -> Void)?
    private var samples: [TokenDay] = []

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        guard bounds.contains(point), point.y >= 22, bounds.width > 0 else { return }
        let slot = Int(point.x / bounds.width * 7)
        guard samples.indices.contains(slot), samples[slot].selectable, slot < 6 else { return }
        onSelect?(slot - 6)
    }

    override func resetCursorRects() {
        super.resetCursorRects()
        let width = bounds.width / 7
        for i in samples.indices where i < 6 && samples[i].selectable {
            addCursorRect(NSRect(x: CGFloat(i) * width, y: 22, width: width, height: max(0, bounds.height - 22)),
                          cursor: .pointingHand)
        }
    }
    private var total = ""
    private var renderedDesign: DesignTheme?
    private var preview = false

    func update(_ days: [TokenDay], loading: Bool, preview: Bool) {
        let amounts = days.compactMap(\.count)
        let nextTotal = loading ? "读取中…" : amounts.isEmpty ? "无本机记录" : LocalUsageStore.tokenText(amounts.reduce(0, +))
        guard preview != self.preview || nextTotal != total || renderedDesign != Theme.design || samples != days else { return }
        samples = days
        window?.invalidateCursorRects(for: self)
        self.preview = preview
        total = nextTotal
        renderedDesign = Theme.design
        let description = loading ? "" : days.filter(\.selectable).map { $0.date + "  " + $0.reading }.joined(separator: "\n")
        toolTip = "点选日期查看当天明细。仅合计有本机记录的日期。\n" + description
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
        setAccessibilityLabel("近七天本机 Token，" + total + "，" + description)
        redrawChart()
    }

    override var isFlipped: Bool { true }
    private let chart = CALayer()

    override func layout() {
        super.layout()
        if chart.superlayer == nil {
            wantsLayer = true
            layer?.addSublayer(chart)
        }
        if chart.frame != bounds { redrawChart() }
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        redrawChart()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        redrawChart()
    }

    private func redrawChart() {
        renderBitmap(in: chart, draw: paintChart)
    }

    private func paintChart() {
        func text(_ string: String, x: CGFloat, y: CGFloat, align: CGFloat, strong: Bool = false) {
            let attrs: [NSAttributedString.Key: Any] = [.font: NSFont.monospacedDigitSystemFont(ofSize: strong ? 13 : 11, weight: strong ? .semibold : .regular),
                .foregroundColor: strong ? Theme.text : Theme.secondary]
            let width = (string as NSString).size(withAttributes: attrs).width
            (string as NSString).draw(at: NSPoint(x: (x - width * align).rounded(), y: y), withAttributes: attrs)
        }
        text(preview ? "近 7 天本机 Token（上次统计）" : "近 7 天本机 Token", x: 0, y: 0, align: 0, strong: true)
        text(total, x: bounds.width, y: 0, align: 1, strong: true)
        let peak = CGFloat(samples.compactMap(\.count).max() ?? 1)
        let slot = bounds.width / 7
        for (index, sample) in samples.enumerated() {
            let x = slot * (CGFloat(index) + 0.5)
            guard sample.selectable else { continue }
            if let count = sample.count {
                let height = max(2, CGFloat(count) / peak * 38)
                let width = slot * 0.54
                Theme.accent.withAlphaComponent(index == 6 ? 1 : 0.54).setFill()
                NSBezierPath(roundedRect: NSRect(x: x - width/2, y: 79 - height, width: width, height: height),
                             xRadius: 3, yRadius: 3).fill()
                let amount = count >= 1_000_000_000 ? String(format: "%.1fB", Double(count) / 1e9) : LocalUsageStore.tokenText(count)
                text(amount, x: x, y: 62 - height, align: 0.5)
            }
            text(sample.date, x: x, y: 86, align: 0.5)
        }
    }
}
