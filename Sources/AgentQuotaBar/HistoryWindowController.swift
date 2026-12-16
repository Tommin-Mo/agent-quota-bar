import AppKit

/// 独立的用量历史窗口：按最近 35 个自然日展示使用强度。
/// 同一主题用色阶表达可折算的消耗比例，斜纹表示只有绝对用量。
final class HistoryWindowController: NSWindowController, NSWindowDelegate {
    private let trend = TokenTrend()
    private var localDays: [String: LocalUsageSummary] = [:]
    private let heading = ThemedLabel(labelWithString: "用量历史")
    private let monthLabel = ThemedLabel(labelWithString: "")
    private static let windowSize = NSSize(width: 928, height: 602)
    private let activeCount = ThemedLabel(labelWithString: "")
    private let streakCount = ThemedLabel(labelWithString: "")
    private let selectedDate = ThemedLabel(labelWithString: "")
    private let weekdayLabel = ThemedLabel(labelWithString: "")
    private let tokenTitle = label("当日用量", size: 13, weight: .semibold)
    private let tokenTotal = label("", size: 18, weight: .semibold, color: Theme.accent, monospaced: true)
    private let tokenInfo = label("", size: 11, color: Theme.secondary)
    private static let tokenNames = ["输入", "其中缓存", "输出", "其他"]
    private let tokenFields = HistoryWindowController.tokenNames.map { _ in
        label("—", size: 15, weight: .medium, monospaced: true)
    }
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
    private var localUsageProviders: Set<String> {
        var ids = Set(visibleIDs).intersection(["codex", "opencode"])
        if !ConfigStore().bool("providers.opencode.costEnabled", default: true) { ids.remove("opencode") }
        return ids
    }
    private var visibleIDs: [String] {
        let config = ConfigStore()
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
        let stats = row([stat("近 35 天使用", activeCount), statDivider, stat("当前连续", streakCount)], spacing: 18)
        let top = row([titleRow, NSView(), stats], spacing: 16)
        embed(top, in: masthead, inset: 4, centered: true)

        monthLabel.textColor = Theme.text
        for (button, icon, name, action) in [(prev, "chevron.left", "前一天", #selector(previousDay)),
                                              (next, "chevron.right", "后一天", #selector(nextDay))] {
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
        for button in [prev, today, next] {
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 26).isActive = true
        }
        today.widthAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
        let dayControls = row([prev, today, next], spacing: 8)
        let navigation = row([monthLabel, NSView(), legendInfo()], spacing: 4)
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
        let metrics = row(zip(Self.tokenNames, tokenFields).map {
            column([label($0.0, size: 12, color: Theme.secondary), $0.1], spacing: 5)
        }, spacing: 12)
        metrics.distribution = .fillEqually
        let summary = column([row([tokenTitle, tokenTotal, NSView(), tokenInfo], spacing: 10), metrics], spacing: 16)
        summary.distribution = .fill
        metrics.widthAnchor.constraint(equalTo: summary.widthAnchor).isActive = true
        summary.alignment = .width
        tokenInfo.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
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
            tokenCard.heightAnchor.constraint(equalToConstant: 118),
            tokenCard.topAnchor.constraint(equalTo: monthCard.bottomAnchor, constant: 16),
            tokenCard.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -18),
            trend.leadingAnchor.constraint(equalTo: monthCard.leadingAnchor, constant: 18),
            trend.trailingAnchor.constraint(equalTo: monthCard.trailingAnchor, constant: -18),
            trend.heightAnchor.constraint(equalToConstant: 94),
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
        view.layer?.cornerRadius = 14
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

    private func stat(_ title: String, _ value: NSTextField) -> NSView {
        value.font = .monospacedDigitSystemFont(ofSize: 17, weight: .semibold)
        value.textColor = Theme.text
        return column([label(title, size: 11, weight: .medium, color: Theme.secondary), row([value, label("天", size: 11, color: Theme.secondary)], spacing: 4)], spacing: 1)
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
        let note = wrappingLabel("空白表示没有可用样本。斜纹表示有消耗但无法折算。订阅取有消耗的最短周期，积分和金额按当天首次余额折算。整体为可折算服务的等权平均，含零消耗。", size: 12, color: Theme.secondary, width: width - 36)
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

    private func moveDay(_ step: Int) {
        guard let index = dayButtons.firstIndex(where: { $0.identifier?.rawValue == selectedDay }),
              dayButtons.indices.contains(index + step) else { return }
        showDay(dayButtons[index + step])
    }

    @objc private func goToToday() {
        let today = Self.dateFormatter.string(from: Date())
        if let cell = cellsByDay[today] { showDay(cell) } else { selectedDay = today; refresh() }
    }

    func refreshAppearance() {
        guard let content = window?.contentView else { return }
        ratingPopover?.close()
        Theme.refreshViews(content)
        refresh()
    }

    func refreshForExternalSnapshot() {
        guard isWindowLoaded else { return }
        refresh()
    }

    private func refresh() {
        let now = Date()
        let oldest = calendar.date(byAdding: .day, value: 1 - HistoryStore.retentionDays, to: calendar.startOfDay(for: now))!
        func shortDate(_ day: Date) -> String {
            "\(calendar.component(.month, from: day))月\(calendar.component(.day, from: day))日"
        }
        monthLabel.stringValue = shortDate(oldest) + " – " + shortDate(now)
        monthLabel.font = .monospacedDigitSystemFont(ofSize: 17, weight: .semibold)
        monthLabel.refreshTracking()
        monthLabel.toolTip = Self.dateFormatter.string(from: oldest) + " – " + Self.dateFormatter.string(from: now)
        let entries = HistoryStore.shared.entries(now: now)
        let entriesByProvider = Dictionary(grouping: entries, by: \.provider)
        let enabled = visibleIDs
        let ids = enabled + entriesByProvider.keys.filter { !enabled.contains($0) }.sorted()
        let activeDates = Set(entriesByProvider.values.flatMap { $0.filter(\.hasQuotaSpend).map(\.date) })
        let activeDays = activeDates.count
        let streak = Self.currentStreak(activeDates: activeDates, now: now, calendar: calendar)
        activeCount.stringValue = String(activeDays)
        streakCount.stringValue = String(streak)
        entriesForDay = Dictionary(grouping: entries, by: \.date)
        cellsByDay.removeAll(keepingCapacity: true)
        let focusedDay = window?.firstResponder as? HistoryDayCell


        let firstWeekday = calendar.component(.weekday, from: oldest)
        let leading = (firstWeekday - calendar.firstWeekday + 7) % 7

        var cells: [HistoryDayCell] = []
        for _ in 0..<leading {
            cells.append(HistoryDayCell(day: nil, level: .unrecorded, tooltip: nil))
        }
        for offset in 0..<HistoryStore.retentionDays {
            let date = calendar.date(byAdding: .day, value: offset, to: oldest)!
            let day = calendar.component(.day, from: date)
            let key = Self.dateFormatter.string(from: date)
            var details: [String] = []
            for id in ids {
                guard let entry = entriesByProvider[id]?.first(where: { $0.date == key }) else { continue }
                let values = Self.consumptionLines(entry)
                details.append(ProviderStyles.style(for: id).shortName + " · " + (values.isEmpty ? "用量未知" : values.joined(separator: " · ")))
            }
            let dayRecords = (entriesForDay[key] ?? []).sorted {
                (ids.firstIndex(of: $0.provider) ?? ids.count) < (ids.firstIndex(of: $1.provider) ?? ids.count)
            }
            entriesForDay[key] = dayRecords
            let level = UsageLevel.forDay(dayRecords)
            let available = date >= oldest && date <= now
            let summary = consumptionSummary(dayRecords)
            if let summary { details.insert(summary, at: 0) }
            let tip = key + "\n" + (details.isEmpty ? "当天没有用量记录" : details.joined(separator: "\n"))
            let cell = HistoryDayCell(day: day, level: level, tooltip: available ? tip : nil, isToday: calendar.isDateInToday(date))
            cell.identifier = NSUserInterfaceItemIdentifier(key)
            cellsByDay[key] = cell
            let accessibleDay = [key, !available ? "不可选" : summary ?? (level == .unrecorded ? "没有用量记录" : level.title), calendar.isDateInToday(date) ? "今天" : ""]
            cell.setAccessibilityLabel(accessibleDay.filter { !$0.isEmpty }.joined(separator: "，"))
            cell.setAccessibilityHelp(available ? "选择日期，查看当日明细" : nil)
            cell.isEnabled = available
            cell.alphaValue = available ? 1 : 0.35
            cell.target = self
            cell.action = #selector(showDay(_:))
            cells.append(cell)
        }
        while cells.count % 7 != 0 { cells.append(HistoryDayCell(day: nil, level: .unrecorded, tooltip: nil)) }

        dayButtons = cells.filter(\.isEnabled)
        loadLocalUsage(for: Array(cellsByDay.keys))
        for (index, cell) in dayButtons.enumerated() {
            cell.onMove = { [weak self] delta in
                guard let self, self.dayButtons.indices.contains(index + delta) else { return }
                let next = self.dayButtons[index + delta]
                self.window?.makeFirstResponder(next)
                self.showDay(next)
            }
        }
        if let initial = dayButtons.first(where: { $0.identifier?.rawValue == selectedDay }) ?? dayButtons.last {
            showDay(initial)
        } else { detailRows.arrangedSubviews.forEach { $0.removeFromSuperview() }; selectedDate.stringValue = ""; weekdayLabel.stringValue = "" }
        calendarStack.replaceDays(cells)
        if let key = focusedDay?.identifier, let button = dayButtons.first(where: { $0.identifier == key }) { window?.makeFirstResponder(button) }
    }


    private func loadLocalUsage(for days: [String]) {
        guard !days.isEmpty else { return }
        usageRequest?.cancel()
        let providers = localUsageProviders
        if providers != loadedProviders {
            localDays.removeAll(keepingCapacity: true)
            loadedProviders = providers
        } else {
            localDays = localDays.filter { cellsByDay[$0.key] != nil }
        }
        usageRequest = LocalUsageStore.shared.summaries(for: days, providers: providers) { [weak self] summaries in
            guard let self else { return }
            self.usageRequest = nil
            let initial = self.localDays.isEmpty
            self.localDays = summaries
            for (day, summary) in summaries { self.cellsByDay[day]?.applyUsage(summary) }
            self.updateUsage()
            if initial { QuotaMotion.settle(self.trend); QuotaMotion.settle(self.tokenTotal) }
        }
    }

    private func updateUsage() {
        let summary = localDays[selectedDay] ?? LocalUsageSummary()
        let format = LocalUsageStore.tokenText
        tokenTitle.stringValue = selectedDate.stringValue + " 用量"
        tokenTotal.stringValue = summary.tokens > 0 ? format(summary.tokens) : "—"
        var info = summary.models.sorted()
        if summary.hasCost { info.insert("OpenCode 估算 " + CostStore.formatMoney(summary.costUSD), at: 0) }
        tokenInfo.stringValue = localDays.isEmpty ? "正在读取…" : summary.isEmpty ? "当天没有本机用量记录" : info.joined(separator: "  ·  ")
        tokenInfo.toolTip = tokenInfo.stringValue
        let other = max(0, summary.tokens - summary.inputTokens - summary.outputTokens)
        for (field, count) in zip(tokenFields, [summary.inputTokens, summary.cachedTokens, summary.outputTokens, other]) {
            field.stringValue = summary.tokens > 0 ? format(count) : "—"
            field.toolTip = summary.tokens > 0 ? count.formatted() : nil
        }
        updateTrend()
    }

    private func updateTrend() {
        guard let date = Self.dateFormatter.date(from: selectedDay) else { return }
        trend.update((-6...0).compactMap { offset -> (String, Int?)? in
            guard let d = calendar.date(byAdding: .day, value: offset, to: date) else { return nil }
            let key = Self.dateFormatter.string(from: d)
            let count = localDays[key]?.tokens ?? 0
            return ("\(calendar.component(.month, from: d))/\(calendar.component(.day, from: d))", count > 0 ? count : nil)
        }, loading: localDays.isEmpty)
    }

    @objc private func showDay(_ sender: NSButton) {
        guard let key = sender.identifier?.rawValue, let date = Self.dateFormatter.date(from: key) else { return }
        let changed = !selectedDay.isEmpty && selectedDay != key
        let previousDay = cellsByDay[selectedDay]
        let forward = key > selectedDay
        selectedDay = key
        prev.isEnabled = sender !== dayButtons.first
        next.isEnabled = sender !== dayButtons.last
        selectedDate.stringValue = "\(calendar.component(.month, from: date))月\(calendar.component(.day, from: date))日"
        selectedDate.identifier = NSUserInterfaceItemIdentifier("selected-history-date")
        weekdayLabel.stringValue = ["星期日","星期一","星期二","星期三","星期四","星期五","星期六"][calendar.component(.weekday, from: date) - 1]
        detailRows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let records = entriesForDay[key] ?? []
        updateUsage()
        if records.isEmpty {
            let empty = column([symbol("calendar.badge.clock", color: Theme.secondary, size: 28),
                                label("当天没有用量记录", size: 13, color: Theme.secondary)], spacing: 9)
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
                let line = serviceRow(entry)
                detailRows.addArrangedSubview(line)
                if let clip = detailRows.enclosingScrollView?.contentView {
                    let height = line.heightAnchor.constraint(equalTo: clip.heightAnchor,
                        multiplier: 1 / CGFloat(max(6, records.count)), constant: -1)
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
            if let previousDay {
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

    private func ledgerLine(_ service: NSView, _ spent: NSTextField, _ left: NSTextField) -> NSStackView {
        let line = row([service, spent, left], spacing: 8)
        line.distribution = .fill
        service.setContentHuggingPriority(.defaultLow, for: .horizontal)
        for field in [spent, left] {
            field.alignment = .right
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            field.widthAnchor.constraint(equalTo: line.widthAnchor, multiplier: 0.31).isActive = true
        }
        return line
    }

    private func serviceRow(_ entry: UsageHistoryEntry) -> NSView {
        let style = ProviderStyles.style(for: entry.provider)
        let name = label(style.shortName, size: 14, weight: .medium)
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let mark = ProviderMarkView(provider: entry.provider, size: 21)
        let identity = row([mark, name, NSView()], spacing: 7)
        let values = Self.consumptionLines(entry)
        let primary = values.first ?? (entry.balance != nil ? "仅有余额" : "用量未知")
        var remainder = "—"
        if let value = entry.balance, let unit = entry.balanceUnit {
            remainder = Self.displayConsumption(value, unit: unit)
        } else if let value = entry.remainingPercent {
            remainder = ((entry.windows?.count ?? 0) > 1 ? "最低 " : "") + Self.percentText(value)
        }
        let used = label(primary, size: 13, weight: entry.hasQuotaSpend ? .semibold : .regular,
                         color: entry.hasQuotaSpend ? Theme.accent : Theme.secondary, monospaced: true)
        let balance = label(remainder, size: 13, color: Theme.text, monospaced: true)
        let line = ledgerLine(identity, used, balance)
        line.identifier = NSUserInterfaceItemIdentifier("ledger-row")
        line.heightAnchor.constraint(greaterThanOrEqualToConstant: 30).isActive = true
        line.heightAnchor.constraint(lessThanOrEqualToConstant: 44).isActive = true
        var detail = [style.shortName, "当日消耗 " + primary, "剩余 " + remainder] + values.dropFirst()
        let resets = entry.windowResets?.values.reduce(0, +) ?? 0
        if resets > 0 { detail.append("重置 \(resets) 次") }
        if let stamp = entry.updatedAt, let time = ISO8601DateFormatter.flexible.date(from: stamp) {
            detail.append("采样 " + time.formatted(date: .omitted, time: .shortened))
        }
        line.toolTip = detail.joined(separator: " · ")
        used.setAccessibilityLabel(style.shortName + " 当日消耗")
        balance.setAccessibilityLabel(style.shortName + " 剩余额度")
        return line
    }

    static func percentText(_ value: Double) -> String {
        if value > 0 && value < 0.1 { return "<0.1%" }
        return ((value * 10).rounded(.down) / 10).formatted(.number.precision(.fractionLength(0...1))) + "%"
    }

    static func displayConsumption(_ amount: Double, unit: String) -> String {
        if unit.hasPrefix("周期：") { return String(unit.dropFirst(3)) + " " + amount.formatted() + "%" }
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

    static func consumptionLines(_ entry: UsageHistoryEntry) -> [String] {
        let totals = entry.recordedDailyTotals
        let known = totals.filter { $0.key.hasPrefix("周期：") || ["积分", "额度"].contains($0.key) || Locale.commonISOCurrencyCodes.contains($0.key) }
        var lines: [String] = []
        let chosenPeriod = entry.smallestPeriodName
        if let chosenPeriod, let amount = known["周期：" + chosenPeriod] {
            if amount > 0 {
                lines.append(displayConsumption(amount, unit: "周期：" + chosenPeriod))
            } else if entry.observedZero {
                lines.append("0%")
            }
        } else {
            let positive = known.filter { !$0.key.hasPrefix("周期：") && $0.value > 0 }.sorted { $0.key < $1.key }
            lines = positive.map { displayConsumption($0.value, unit: $0.key) }
            if lines.isEmpty, entry.observedZero {
                if let unit = entry.balanceUnit, known[unit] != nil { return [displayConsumption(0, unit: unit)] }
                if let unit = known.keys.sorted().first { return [displayConsumption(0, unit: unit)] }
            }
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
    private let todayMark = ThemedSurfaceView()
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
        if isToday {
            todayMark.wantsLayer = true
            todayMark.layer?.cornerRadius = 2
            todayMark.translatesAutoresizingMaskIntoConstraints = false
            addSubview(todayMark)
            NSLayoutConstraint.activate([todayMark.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -5),
                todayMark.topAnchor.constraint(equalTo: topAnchor, constant: 5),
                todayMark.widthAnchor.constraint(equalToConstant: 4), todayMark.heightAnchor.constraint(equalToConstant: 4)])
        }
        applyStyle()
    }
    required init?(coder: NSCoder) { fatalError() }

    func applyUsage(_ summary: LocalUsageSummary) {
        // Calendar cells stay purely a date grid. Token/cost live in the selected-day
        // detail and the tooltip; putting numbers under every date made the month
        // unreadable at this cell size.
        guard !summary.isEmpty else { return }
        var tip = toolTip ?? ""
        if let range = tip.range(of: "\nToken ") { tip = String(tip[..<range.lowerBound]) }
        tip += "\nToken \(summary.tokens)"
        if summary.hasCost { tip += String(format: " · 成本 $%.2f", summary.costUSD) }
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
        todayMark.surfaceColor = level == .dark ? strongFillText : Theme.accent
    }
}


/// Trailing seven local days. A missing observation never represents zero usage.
private final class TokenTrend: NSView {
    private var samples: [(String, Int?)] = []
    private var total = ""
    private var renderedDesign: DesignTheme?

    func update(_ days: [(String, Int?)], loading: Bool) {
        let amounts = days.compactMap { $0.1 }
        let nextTotal = loading ? "正在读取…" : amounts.isEmpty ? "无本机记录" : LocalUsageStore.tokenText(amounts.reduce(0, +))
        guard nextTotal != total || renderedDesign != Theme.design || !samples.elementsEqual(days, by: ==) else { return }
        samples = days
        total = nextTotal
        renderedDesign = Theme.design
        let description = days.map { date, amount in date + " " + (amount.map { $0.formatted() } ?? "无记录") }.joined(separator: "，")
        toolTip = "截至所选日期，按本机记录统计。短横线表示无记录。\n" + description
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
        text("近 7 天本机 Token", x: 0, y: 0, align: 0, strong: true)
        text(total, x: bounds.width, y: 0, align: 1, strong: true)
        let peak = CGFloat(samples.compactMap { $0.1 }.max() ?? 1)
        let slot = bounds.width / 7
        for (index, sample) in samples.enumerated() {
            let x = slot * (CGFloat(index) + 0.5)
            let height = sample.1.map { max(3, CGFloat($0) / peak * 44) } ?? 1
            let width = sample.1 == nil ? 9 : slot * 0.55
            (sample.1 == nil ? Theme.tertiary : Theme.accent.withAlphaComponent(index == 6 ? 1 : 0.58)).setFill()
            NSBezierPath(roundedRect: NSRect(x: x - width/2, y: 71 - height, width: width, height: height), xRadius: 3, yRadius: 3).fill()
            text(sample.0, x: x, y: 77, align: 0.5)
        }
    }
}
