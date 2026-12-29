import UserNotifications
import AppKit

private enum SettingsLayout {
    static let sectionSpacing: CGFloat = 12
    static let cardPadding: CGFloat = 20
    static let rowMinHeight: CGFloat = 38
    static let rowPadding: CGFloat = 4
    static let captionSpacing: CGFloat = 5
    static let controlHeight: CGFloat = 32
    static let actionWidth: CGFloat = 120
    static let serviceWidth: CGFloat = 210
    static let serviceGap: CGFloat = 16

    static let radius: CGFloat = 10
}

private var appVersionText: String {
    guard let short = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String else { return "开发构建" }
    let build = (Bundle.main.infoDictionary?["CFBundleVersion"] as? String) ?? "?"
    return "v\(short) · build \(build)"
}

/// Keep native tracking, keyboard navigation and VoiceOver. The tint is
/// presentation only, with no hosted view hierarchy or second input target.
final class AccentSwitch: NSSwitch {
    var isOn: Bool {
        get { state == .on }
        set { state = newValue ? .on : .off }
    }

    private let tint = CALayer()
    private let thumb = CALayer()

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        tint.isHidden = true
        tint.zPosition = 1
        thumb.backgroundColor = NSColor.white.cgColor
        tint.addSublayer(thumb)
        layer?.addSublayer(tint)
    }

    required init?(coder: NSCoder) { fatalError() }

    override var state: NSControl.StateValue {
        didSet { updateTint() }
    }

    override func layout() {
        super.layout()
        updateTint()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateTint()
    }

    override var isEnabled: Bool { didSet { updateTint() } }

    override func sendAction(_ action: Selector?, to target: Any?) -> Bool {
        updateTint()
        thumb.removeAnimation(forKey: "switch")
        if isEnabled, window?.isVisible == true, !isHiddenOrHasHiddenAncestor, !QuotaMotion.reducesMotion {
            let slide = CABasicAnimation(keyPath: "position.x")
            slide.fromValue = thumb.presentation()?.position.x ?? tint.bounds.width - thumb.position.x
            slide.toValue = thumb.position.x
            slide.timingFunction = QuotaMotion.enterEase
            let stretch = CAKeyframeAnimation(keyPath: "transform.scale.x")
            stretch.values = [1, 1.16, 0.94, 1]
            let motion = CAAnimationGroup()
            motion.animations = [slide, stretch]
            motion.duration = QuotaMotion.standard
            thumb.add(motion, forKey: "switch")
        }
        return super.sendAction(action, to: target)
    }

    private func updateTint() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        tint.isHidden = !isEnabled
        guard !tint.isHidden else { return }
        let size = intrinsicContentSize
        tint.frame = CGRect(x: bounds.midX - size.width / 2, y: bounds.midY - size.height / 2,
                            width: size.width, height: size.height)
        tint.cornerRadius = size.height / 2
        let accent = Theme.accent.resolvedForAppearance(effectiveAppearance)
        let idle = Theme.surface.resolvedForAppearance(effectiveAppearance).blended(withFraction: 0.22, of: accent)
        tint.backgroundColor = (isOn ? accent : idle ?? Theme.separator).cgColor
        tint.borderColor = accent.withAlphaComponent(0.28).cgColor
        tint.borderWidth = 1
        let width = min(24, size.width * 0.49)
        let right = isOn != (userInterfaceLayoutDirection == .rightToLeft)
        thumb.backgroundColor = (isOn && Theme.isDark(effectiveAppearance) ? Theme.background : NSColor.white).resolvedCGColor()
        thumb.frame = CGRect(x: right ? size.width - width - 3 : 3, y: 3, width: width, height: size.height - 6)
        thumb.cornerRadius = thumb.bounds.height / 2
    }
}

final class SettingsTabButton: NSButton {
    var selected = false {
        didSet { applyStyle() }
    }
    private var hovering = false

    init(title: String, symbol: String, action: Selector, target: AnyObject) {
        super.init(frame: .zero)
        self.title = title
        self.target = target
        self.action = action
        self.isBordered = false
        self.alignment = .center
        self.imagePosition = .noImage
        self.image = NSImage(systemSymbolName: symbol, accessibilityDescription: title)
        self.imageScaling = .scaleProportionallyDown
        self.font = .systemFont(ofSize: 14, weight: .medium)
        self.wantsLayer = true
        self.layer?.cornerRadius = FormStyle.radius + 2
        self.layer?.cornerCurve = .continuous
        setAccessibilityLabel(title)
        applyStyle()
    }

    override func draw(_ dirtyRect: NSRect) {
        if isHighlighted {
            Theme.text.withAlphaComponent(0.10).setFill()
            NSBezierPath(roundedRect: bounds, xRadius: 7, yRadius: 7).fill()
        }
        let caption = attributedTitle
        let size = caption.size()
        let inset: CGFloat = Theme.design == .claude ? 0 : 23
        let start = ((bounds.width - size.width - inset) / 2).rounded()
        if Theme.design != .claude, let image {
            let icon = NSRect(x: start, y: bounds.midY - 8, width: 16, height: 16)
            ProviderLogo.tint(image, color: contentTintColor ?? Theme.text).draw(in: icon)
        }
        caption.draw(at: NSPoint(x: start + inset, y: ((bounds.height - size.height) / 2).rounded()))
        if Theme.design == .claude && selected {
            Theme.ornament.setFill()
            NSBezierPath(roundedRect: NSRect(x: start, y: bounds.height - 3, width: size.width, height: 2),
                         xRadius: 1, yRadius: 1).fill()
        }
    }

    override var acceptsFirstResponder: Bool { isEnabled }
    override var focusRingMaskBounds: NSRect { bounds }
    override func drawFocusRingMask() {
        NSBezierPath(roundedRect: bounds, xRadius: 7, yRadius: 7).fill()
    }

    required init?(coder: NSCoder) { fatalError() }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        ))
    }

    override func mouseEntered(with event: NSEvent) {
        hovering = true
        applyStyle()
    }

    override func mouseExited(with event: NSEvent) {
        hovering = false
        applyStyle()
    }

    func refreshAppearance() {
        applyStyle()
        needsDisplay = true
    }

    private func applyStyle() {
        let ink: NSColor = (selected && Theme.design != .original ? Theme.accent : selected ? (Theme.isDark() ? Theme.text : NSColor.white) : Theme.secondary).resolvedForAppearance()
        attributedTitle = NSAttributedString(string: title, attributes: [
            .font: Theme.headingFont(size: 14, weight: selected ? .semibold : .medium),
            .foregroundColor: ink
        ])
        contentTintColor = ink
        let fill: NSColor
        switch (selected, Theme.design) {
        case (true, .original): fill = Theme.forest
        case (true, .glass), (true, .ink): fill = Theme.accentSoft
        default: fill = hovering ? Theme.hover : .clear
        }
        QuotaMotion.background(self, to: fill)
        setAccessibilityRole(.radioButton)
        setAccessibilityValue(NSNumber(value: selected))
    }
}

/// Theme changes redraw the current window. Keep keyboard interaction on the
/// same native picker after a pointer selection.
class AppearanceSegments: ThemeSegments {
    weak var followingPicker: AppearanceSegments?
    weak var precedingPicker: AppearanceSegments?

    private func handleNavigation(_ event: NSEvent) -> Bool {
        guard isEnabled, event.modifierFlags.intersection([.command, .control, .option]).isEmpty else { return false }
        if event.keyCode == 48, let other = event.modifierFlags.contains(.shift) ? precedingPicker : followingPicker {
            return window?.makeFirstResponder(other) == true
        }
        if event.keyCode == 123 || event.keyCode == 124 {
            let forward = (event.keyCode == 124) == (userInterfaceLayoutDirection == .leftToRight)
            let next = selectedSegment + (forward ? 1 : -1)
            if (0..<segmentCount).contains(next) {
                selectedSegment = next
                _ = sendAction(action, to: target)
            }
            return true
        }
        return false
    }

    override func keyDown(with event: NSEvent) {
        showKeyboardFocus()
        if !handleNavigation(event) { super.keyDown(with: event) }
    }

    override var acceptsFirstResponder: Bool { isEnabled }

    override func mouseDown(with event: NSEvent) {
        super.mouseDown(with: event)
        if isEnabled { window?.makeFirstResponder(self) }
    }
}

final class SettingsWindowController: NSWindowController, NSWindowDelegate {
    var onClose: (() -> Void)?
    private let service: QuotaService
    private let checkin: CheckinService
    private let onSaved: () -> Void
    private let onOpenSetup: (String) -> Void
    private let onAppearanceChanged: () -> Void
    private let onCheckin: () -> Void

    private lazy var refreshPopup = SettingsPopUpButton(frame: .zero, pullsDown: false)
    private lazy var proxyMode = SettingsPopUpButton(frame: .zero, pullsDown: false)
    private lazy var proxyField = QuotaTextField()
    private lazy var proxyError = NSTextField(labelWithString: "")
    private lazy var thresholdError = NSTextField(labelWithString: "")
    private static let pickerWidth: CGFloat = 270
    private lazy var modePicker = ThemeSegments()
    private let modeValues = ["auto", "fixed", "merged"]
    private weak var fixedChoiceRow: NSView?
    private lazy var fixedProviderPopup = SettingsPopUpButton(frame: .zero, pullsDown: false)
    private lazy var loginSwitch = AccentSwitch()
    private lazy var loginStatusLabel = NSTextField(labelWithString: "")
    private lazy var scaleSlider = ThemeSlider()
    private lazy var scaleLabel = NSTextField(labelWithString: "125%")
    private lazy var hintLabel = NSTextField(labelWithString: "")
    private lazy var endpointStatusLabel = NSTextField(labelWithString: "")
    private lazy var installStatusLabel = NSTextField(labelWithString: "")
    private lazy var probeButton = ThemeButton(title: "测速", target: nil, action: nil)
    private lazy var installCheckButton = ThemeButton(title: "检查", target: nil, action: nil)
    private var suppressDirty = true
    private lazy var themePicker = ThemeChoicePicker()
    private lazy var appearancePicker = AppearanceSegments()
    private let appearanceModes = ["system", "light", "dark"]
    private lazy var checkinSwitch = AccentSwitch()
    private lazy var doubaoAuto = AccentSwitch()
    private lazy var doubaoState = NSTextField(labelWithString: "")
    private lazy var checkinHourPopup = SettingsPopUpButton(frame: .zero, pullsDown: false)
    private lazy var checkinStatusLabel = NSTextField(labelWithString: "")
    private lazy var checkinButton = ThemeButton(title: "立即签到", target: nil, action: nil)
    private lazy var warningSlider = QuotaTextField()
    private lazy var dangerSlider = QuotaTextField()
    private lazy var notifySwitch = AccentSwitch()
    private lazy var notifyStatusLabel = ThemedLabel(labelWithString: "")
    private lazy var permissionMark = StatusMarkView()
    private lazy var testNotifyButton = ThemeButton(title: "测试", target: nil, action: nil)
    private lazy var notificationSettingsButton = ThemeButton(title: "权限设置", target: nil, action: nil)
    private var creditThresholdFields: [String: QuotaTextField] = [:]
    private lazy var warningScale = ThemeSlider()
    private lazy var dangerScale = ThemeSlider()
    private lazy var resetColors = ThemeButton()
    private let colorKeys = ["healthyColor", "warningColor", "dangerColor"]
    private var colorWells: [NSColorWell] = []

    private lazy var contentStack = FlippedStackView()
    private var pageViews: [Int: NSView] = [:]
    private static let contentSize = NSSize(width: 840, height: 670)
    private var navButtons: [SettingsTabButton] = []
    private(set) var selectedPage = 0
    private var lastBuiltTheme: DesignTheme?
    private var providerStatusViews: [String: (dot: ThemedSurfaceView, text: NSTextField)] = [:]
    private var visibilitySwitches: [String: AccentSwitch] = [:]
    private var accountPopups: [String: NSPopUpButton] = [:]
    private var accountManager: AccountManagerWindowController?

    // MARK: - 可选 UI 数据钩子（AccountStore / 合并图标后端未落地时保持隐藏）
    /// providerID -> 账户列表；为空/只有一个账户时该行不显示选择器。
    /// 使用 Models.ProviderAccount，避免假设后端把账户拍平成字符串。
    var accountsProvider: ((String) -> [ProviderAccount])? {
        didSet { reloadAccounts() }
    }
    /// providerID -> 当前账户 id（ProviderAccount.id）。
    var activeAccountProvider: ((String) -> String?)? {
        didSet { reloadAccounts() }
    }
    /// 用户在选择器里切换账户：(providerID, accountID)；由后端/AppDelegate 负责持久化。
    var onSelectAccount: ((String, String) -> Void)?
    /// 未注入钩子时直接使用 AccountStore；有钩子时以钩子为准。
    private lazy var accountStore = AccountStore(config: service.config)
    /// AppDelegate + MenuBarIcon 支持 `menuBarMode == "merged"` 后再置为 true。
    var mergedMenuBarModeAvailable = false {
        didSet { if pageViews[0] != nil { populateMenuBarModePopup() } }
    }

    private var providerOrder: [String] {
        ProviderRegistry.displayOrder(service.config.stringArray("providerOrder"))
    }
    private lazy var serviceList = FlippedStackView()
    private lazy var serviceScroll = NSScrollView()
    private var serviceScrollHeight: NSLayoutConstraint?
    private weak var displayHeading: NSTextField?
    private var displayHeadingPosition: NSLayoutConstraint?
    private var listedServices: [String] = []
    private var serviceViews: [String: NSView] = [:]
    private var agentDirectory: URL { service.config.url.deletingLastPathComponent().appendingPathComponent("agents", isDirectory: true) }
    private let refreshOptions: [(String, Int)] = [("1 分钟", 60), ("5 分钟", 300), ("15 分钟", 900), ("30 分钟", 1800)]

    init(
        service: QuotaService,
        checkin: CheckinService,
        onSaved: @escaping () -> Void,
        onOpenSetup: @escaping (String) -> Void,
        onAppearanceChanged: @escaping () -> Void,
        onCheckin: @escaping () -> Void,
        initialPage: Int = 0
    ) {
        self.service = service
        self.checkin = checkin
        self.onSaved = onSaved
        self.onOpenSetup = onOpenSetup
        self.onAppearanceChanged = onAppearanceChanged
        self.onCheckin = onCheckin

        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: Self.contentSize),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.contentMinSize = Self.contentSize
        window.title = "Agent 额度设置"
        window.titlebarAppearsTransparent = false
        window.isMovableByWindowBackground = true
        window.isReleasedWhenClosed = false
        window.center()
        super.init(window: window)
        window.delegate = self
        window.contentView = buildContent()
        if Self.destinations.indices.contains(initialPage) { selectedPage = initialPage }
        lastBuiltTheme = Theme.design
        window.autorecalculatesKeyViewLoop = true
        selectPage(selectedPage)
        suppressDirty = false
    }

    required init?(coder: NSCoder) { fatalError() }

    func windowWillClose(_ notification: Notification) {
        onClose?()
    }

    // MARK: - 外壳

    private func buildContent() -> NSView {
        // The scroll view is reused across themes and owns its document even
        // when the page is detached. Drop its rows along with the lookup tables.
        if pageViews[2] != nil {
            displayHeadingPosition?.isActive = false
            displayHeadingPosition = nil
            serviceList.arrangedSubviews.forEach { $0.removeFromSuperview() }
        }
        pageViews.removeAll()
        colorWells.removeAll()
        providerStatusViews.removeAll()
        visibilitySwitches.removeAll()
        accountPopups.removeAll()
        creditThresholdFields.removeAll()
        serviceViews.removeAll()
        listedServices.removeAll()
        contentStack.arrangedSubviews.forEach {
            contentStack.removeArrangedSubview($0)
            $0.removeFromSuperview()
        }
        contentStack.removeFromSuperview()

        let container = ThemedSurfaceView(frame: NSRect(origin: .zero, size: Self.contentSize))
        container.wantsLayer = true
        container.isWindowCanvas = true
        container.surfaceColor = Theme.background

        let toolbar = ThemedSurfaceView()
        toolbar.wantsLayer = true
        toolbar.isNavigationSurface = true
        toolbar.layer?.cornerRadius = Theme.design == .glass ? 10 : 0
        toolbar.surfaceColor = Theme.design == .glass ? Theme.sidebar : .clear
        toolbar.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(toolbar)
        buildNavigation(in: toolbar)

        let saveBar = ThemedSurfaceView()
        saveBar.wantsLayer = true
        saveBar.surfaceColor = .clear
        saveBar.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(saveBar)

        let document = NSView()
        document.identifier = NSUserInterfaceItemIdentifier("settings-content")
        document.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(document)

        NSLayoutConstraint.activate([
            toolbar.topAnchor.constraint(equalTo: container.topAnchor, constant: 10),
            toolbar.leadingAnchor.constraint(equalTo: container.leadingAnchor, constant: 28),
            toolbar.trailingAnchor.constraint(equalTo: container.trailingAnchor, constant: -28),
            toolbar.heightAnchor.constraint(equalToConstant: 48),
            saveBar.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            saveBar.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            saveBar.bottomAnchor.constraint(equalTo: container.bottomAnchor),
            saveBar.heightAnchor.constraint(equalToConstant: 30),

            document.topAnchor.constraint(equalTo: toolbar.bottomAnchor),
            document.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            document.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            document.bottomAnchor.constraint(equalTo: saveBar.topAnchor),
        ])

        buildSaveBar(in: saveBar)

        document.addSubview(contentStack)

        contentStack.orientation = .vertical
        contentStack.alignment = .leading
        contentStack.spacing = SettingsLayout.sectionSpacing
        contentStack.detachesHiddenViews = true
        contentStack.translatesAutoresizingMaskIntoConstraints = false

        NSLayoutConstraint.activate([
            contentStack.topAnchor.constraint(equalTo: document.topAnchor, constant: 18),
            contentStack.leadingAnchor.constraint(equalTo: document.leadingAnchor, constant: 28),
            contentStack.trailingAnchor.constraint(equalTo: document.trailingAnchor, constant: -28),
        ])

        return container
    }

    private struct SettingsDestination {
        let title: String
        let symbol: String
    }

    private static let destinations = [
        SettingsDestination(title: "外观与菜单栏", symbol: "paintpalette"),
        SettingsDestination(title: "通知与分级", symbol: "bell"),
        SettingsDestination(title: "服务与账户", symbol: "person.2"),
        SettingsDestination(title: "自动化", symbol: "clock.arrow.circlepath"),
        SettingsDestination(title: "运行与关于", symbol: "gearshape")
    ]

    private func buildNavigation(in bar: NSView) {
        navButtons.removeAll()
        let nav = NSStackView()
        nav.orientation = .horizontal
        nav.alignment = .centerY
        nav.distribution = .fillEqually
        nav.spacing = 3
        nav.translatesAutoresizingMaskIntoConstraints = false
        bar.addSubview(nav)
        NSLayoutConstraint.activate([
            nav.leadingAnchor.constraint(equalTo: bar.leadingAnchor, constant: 5),
            nav.trailingAnchor.constraint(equalTo: bar.trailingAnchor, constant: -5),
            nav.centerYAnchor.constraint(equalTo: bar.centerYAnchor),
        ])
        for (index, item) in Self.destinations.enumerated() {
            let button = SettingsTabButton(title: item.title, symbol: item.symbol,
                                       action: #selector(navTapped(_:)), target: self)
            button.tag = index
            button.keyEquivalent = String(index + 1)
            button.keyEquivalentModifierMask = .command
            button.toolTip = item.title + "（⌘" + String(index + 1) + "）"
            button.heightAnchor.constraint(equalToConstant: 38).isActive = true
            nav.addArrangedSubview(button)
            navButtons.append(button)
        }
    }

    private func buildSaveBar(in bar: NSView) {
        hintLabel.font = .systemFont(ofSize: 12)
        hintLabel.textColor = Theme.secondary
        hintLabel.setAccessibilityLabel("保存状态")
        hintLabel.stringValue = ""

        let spacer = NSView()
        spacer.setContentHuggingPriority(NSLayoutConstraint.Priority(1), for: .horizontal)

        let row = NSStackView(views: [hintLabel, spacer])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 12
        row.translatesAutoresizingMaskIntoConstraints = false
        bar.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: bar.leadingAnchor, constant: 20),
            row.trailingAnchor.constraint(equalTo: bar.trailingAnchor, constant: -20),
            row.centerYAnchor.constraint(equalTo: bar.centerYAnchor),
        ])
    }

    // MARK: - 页面

    private func settingSection(_ title: String, symbol: String, description: String? = nil, rows: [NSView]) -> NSView {
        let caption = label(title, size: 15, weight: .semibold)
        let heading = NSStackView(views: [caption, NSView()])
        heading.spacing = 8
        let card = groupCard(rows)
        var sectionViews: [NSView] = [heading]
        if let description, !description.isEmpty {
            let caption = wrappingLabel(description, size: 11.5, color: Theme.secondary, width: 640)
            caption.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            sectionViews.append(caption)
        }
        sectionViews.append(card)
        let section = NSStackView(views: sectionViews)
        section.orientation = .vertical
        section.alignment = .leading
        section.spacing = 8
        card.widthAnchor.constraint(equalTo: section.widthAnchor).isActive = true
        let wrap = ThemedSurfaceView()
        section.translatesAutoresizingMaskIntoConstraints = false
        wrap.addSubview(section)
        NSLayoutConstraint.activate([section.leadingAnchor.constraint(equalTo: wrap.leadingAnchor),
            section.trailingAnchor.constraint(equalTo: wrap.trailingAnchor), section.topAnchor.constraint(equalTo: wrap.topAnchor),
            section.bottomAnchor.constraint(equalTo: wrap.bottomAnchor)])
        wrap.designLayout = { [weak section] _ in
            section?.spacing = 8
            caption.applyRole(Theme.text)
            caption.themeFont = { Theme.headingFont(size: 15, weight: .semibold) }
        }
        return wrap
    }

    // These controls outlive the page that hosts them when the theme changes.
    private func setWidth(_ width: CGFloat, for control: NSView) {
        if control is SettingsPopUpButton, !control.constraints.contains(where: { $0.identifier == "settings-height" }) {
            let height = control.heightAnchor.constraint(equalToConstant: SettingsLayout.controlHeight)
            height.identifier = "settings-height"
            height.isActive = true
        }
        if let constraint = control.constraints.first(where: {
            $0.firstItem === control && $0.firstAttribute == .width && $0.secondItem == nil &&
                $0.relation == .equal && $0.identifier == "settings-width"
        }) {
            constraint.constant = width
            return
        }
        let constraint = control.widthAnchor.constraint(equalToConstant: width)
        constraint.identifier = "settings-width"
        constraint.isActive = true
    }

    private func appearancePanel() -> NSView {
        func configure(_ picker: NSSegmentedControl, labels: [String], name: String, action: Selector) {
            picker.segmentCount = labels.count
            picker.trackingMode = .selectOne
            picker.segmentDistribution = .fillEqually
            picker.segmentStyle = .rounded
            picker.controlSize = .large
            if picker !== themePicker { setWidth(Self.pickerWidth, for: picker) }
            picker.setAccessibilityLabel(name)
            picker.target = self
            picker.action = action
            for (index, label) in labels.enumerated() { picker.setLabel(label, forSegment: index) }
        }
        configure(themePicker, labels: DesignTheme.allCases.map(\.title), name: "界面主题", action: #selector(themeChanged))
        configure(appearancePicker, labels: ["跟随系统", "浅色", "深色"], name: "明暗外观", action: #selector(appearanceChanged))
        themePicker.followingPicker = appearancePicker
        appearancePicker.precedingPicker = themePicker
        themePicker.nextKeyView = appearancePicker
        updateAppearanceChoices()
        return composePage([themePicker, groupCard([controlRow("明暗外观", appearancePicker, caption: nil)])])
    }

    @objc private func themeChanged() {
        let themes = DesignTheme.allCases
        guard themes.indices.contains(themePicker.selectedSegment),
              themes[themePicker.selectedSegment] != Theme.design || Theme.design.rawValue != service.config.string("designTheme") else { return }
        if persist(["designTheme": themes[themePicker.selectedSegment].rawValue]) { onAppearanceChanged() }
        updateAppearanceChoices()
    }

    private func makeGeneralPage() -> NSView {
        refreshPopup.removeAllItems()
        for (title, seconds) in refreshOptions {
            refreshPopup.addItem(withTitle: title)
            refreshPopup.lastItem?.representedObject = seconds
        }
        refreshPopup.font = .systemFont(ofSize: 13, weight: .medium)
        refreshPopup.bezelStyle = .texturedRounded
        refreshPopup.controlSize = .large
        refreshPopup.setAccessibilityLabel("刷新频率")
        refreshPopup.target = self
        refreshPopup.action = #selector(refreshOptionChanged)
        refreshPopup.translatesAutoresizingMaskIntoConstraints = false
        setWidth(SettingsLayout.actionWidth, for: refreshPopup)
        refreshPopup.setContentHuggingPriority(.required, for: .horizontal)
        refreshPopup.setContentCompressionResistancePriority(.required, for: .horizontal)

        proxyMode.removeAllItems()
        proxyMode.addItems(withTitles: ["跟随系统", "关闭代理", "自定义地址"])
        proxyMode.bezelStyle = .texturedRounded
        proxyMode.controlSize = .large
        proxyMode.font = .systemFont(ofSize: 13, weight: .medium)
        proxyMode.setAccessibilityLabel("代理模式")
        proxyMode.target = self
        proxyMode.action = #selector(proxyModeChanged)
        setWidth(SettingsLayout.actionWidth, for: proxyMode)
        proxyField.font = .systemFont(ofSize: 12)
        proxyField.bezelStyle = .roundedBezel
        proxyField.controlSize = .large
        proxyField.placeholderString = "http://127.0.0.1:7897"
        proxyField.setAccessibilityLabel("系统代理")
        proxyField.usesSingleLineMode = true
        proxyField.cell?.isScrollable = true
        proxyField.delegate = self
        proxyField.translatesAutoresizingMaskIntoConstraints = false
        setWidth(160, for: proxyField)

        proxyError.textColor = Theme.danger
        proxyError.isHidden = true
        let proxyControls = NSStackView(views: [proxyField, proxyMode])
        proxyControls.orientation = .horizontal
        proxyControls.alignment = .centerY
        proxyControls.spacing = 8
        let proxyGroup = NSStackView(views: [proxyControls, proxyError])
        proxyGroup.orientation = .vertical
        proxyGroup.alignment = .trailing
        proxyGroup.detachesHiddenViews = true
        proxyGroup.spacing = 4

        return settingSection("刷新与网络", symbol: "network", rows: [
            controlRow("刷新频率", refreshPopup, caption: nil),
            separator(), controlRow("网络代理", proxyGroup, caption: nil)
        ])
    }

    private func makeLoginSection() -> NSView {
        loginSwitch.target = self
        loginSwitch.action = #selector(loginSwitchChanged)
        loginSwitch.setAccessibilityLabel("开机自启动")
        loginStatusLabel.font = .systemFont(ofSize: 10)
        loginStatusLabel.textColor = Theme.tertiary
        loginStatusLabel.setAccessibilityLabel("开机自启动状态")

        let loginColumn = NSStackView(views: [loginSwitch, loginStatusLabel])
        loginColumn.orientation = .vertical
        loginColumn.alignment = .trailing
        loginColumn.spacing = 3


        return settingSection("启动", symbol: "power", rows: [
            controlRow("登录时启动", loginColumn, caption: nil)
        ])
    }

    private func makeCheckinSection() -> NSView {
        checkinSwitch.isOn = checkin.isAutoEnabled
        checkinSwitch.target = self
        checkinSwitch.action = #selector(checkinAutoChanged)
        checkinSwitch.setAccessibilityLabel("自动签到")
        checkinSwitch.translatesAutoresizingMaskIntoConstraints = false

        checkinHourPopup.removeAllItems()
        for hour in 0...23 {
            checkinHourPopup.addItem(withTitle: String(format: "%02d:00", hour))
            checkinHourPopup.lastItem?.representedObject = hour
        }
        checkinHourPopup.selectItem(at: min(23, max(0, service.config.int("checkin.hour", default: 9))))
        checkinHourPopup.font = .systemFont(ofSize: 12)
        checkinHourPopup.bezelStyle = .texturedRounded
        checkinHourPopup.controlSize = .large
        checkinHourPopup.target = self
        checkinHourPopup.action = #selector(checkinHourChanged)
        checkinHourPopup.setAccessibilityLabel("签到时间")
        checkinHourPopup.translatesAutoresizingMaskIntoConstraints = false
        setWidth(SettingsLayout.actionWidth, for: checkinHourPopup)

        checkinStatusLabel.font = .systemFont(ofSize: 10)
        checkinStatusLabel.textColor = Theme.tertiary
        checkinStatusLabel.setAccessibilityLabel("签到状态")
        styleActionButton(checkinButton)
        checkinButton.target = self
        checkinButton.action = #selector(checkinNow)
        let checkinStatusRow = NSStackView(views: [checkinStatusLabel, checkinButton])
        checkinStatusRow.orientation = .horizontal
        checkinStatusRow.spacing = 10
        checkinStatusRow.alignment = .centerY

        return settingSection("自动签到", symbol: "calendar.badge.clock", rows: [
            controlRow("Trae 与 WorkBuddy", checkinSwitch, caption: nil),
            separator(),
            controlRow("签到时间", checkinHourPopup, caption: nil),
            separator(),
            controlRow("签到状态", checkinStatusRow, caption: nil),
        ])
    }

    private func makeDoubaoSection() -> NSView {
        let open = styleActionButton(ThemeButton(title: "打开豆包", target: self, action: #selector(openDoubao)))
        let popup = SettingsPopUpButton(frame: .zero, pullsDown: false)
        doubaoAuto.setAccessibilityLabel("豆包工作后台自动签到")
        doubaoAuto.target = self
        doubaoAuto.action = #selector(changeDoubaoAuto)
        doubaoState.font = .systemFont(ofSize: 12)
        doubaoState.setAccessibilityLabel("豆包工作签到状态")
        let controls = NSStackView(views: [doubaoState, doubaoAuto])
        controls.orientation = .horizontal
        controls.alignment = .centerY
        controls.spacing = 10
        popup.addItem(withTitle: "不提醒")
        for hour in 0...23 { popup.addItem(withTitle: String(format: "每天 %02d:00", hour)) }
        popup.setAccessibilityLabel("豆包工作签到提醒（北京时间）")
        popup.target = self
        popup.action = #selector(changeDoubaoReminder(_:))
        setWidth(SettingsLayout.actionWidth, for: popup)
        loadDoubaoReminder(popup)
        popup.controlSize = .large
        popup.font = .systemFont(ofSize: 13, weight: .medium)
        popup.contentTintColor = Theme.accent
        let manual = NSStackView(views: [open, popup])
        manual.orientation = .horizontal
        manual.alignment = .centerY
        manual.spacing = 10
        return settingSection("豆包工作", symbol: "calendar", rows: [
            controlRow("后台自动签到", controls, caption: "使用非公开活动接口，可能影响当日奖励。未确认时当天不重试。"),
            separator(),
            controlRow("签到提醒（北京时间）", manual, caption: nil)
        ])
    }

    @objc private func changeDoubaoAuto() {
        var changes: [String: Any] = ["checkin.doubao.enabled": doubaoAuto.isOn]
        if doubaoAuto.isOn {
            changes["checkin.doubao.revision"] = service.config.string("providers.doubao.quotaRevision")
            changes["checkin.doubao.start"] = CheckinService.beijingDay(Date().addingTimeInterval(86400))
        }
        _ = persist(changes)
        updateCheckinStatus()
    }

    @objc private func openDoubao() {
        if !DoubaoQuota.openClient() {
            hintLabel.stringValue = "无法打开豆包，请检查客户端是否已安装"
            hintLabel.textColor = Theme.danger
        }
    }

    private func loadDoubaoReminder(_ popup: NSPopUpButton) {
        guard LaunchAgentInstaller.ownsBackgroundTasks else { popup.isEnabled = false; return }
        popup.isEnabled = false
        NotificationService.shared.readDoubaoReminder { [weak popup] hour in
            popup?.selectItem(at: hour.map { $0 + 1 } ?? 0)
            popup?.isEnabled = true
        }
    }

    @objc private func changeDoubaoReminder(_ popup: NSPopUpButton) {
        guard LaunchAgentInstaller.ownsBackgroundTasks, popup.indexOfSelectedItem >= 0 else { return }
        let index = popup.indexOfSelectedItem
        popup.isEnabled = false
        NotificationService.shared.setDoubaoReminder(hour: index == 0 ? nil : index - 1) { [weak self, weak popup] success in
            guard let self, let popup else { return }
            if success {
                popup.isEnabled = true
                self.hintLabel.stringValue = index == 0 ? "已关闭豆包签到提醒" : "已设置每日提醒"
                self.hintLabel.textColor = Theme.secondary
            } else {
                self.loadDoubaoReminder(popup)
                self.hintLabel.stringValue = "提醒未设置，请在系统设置中允许通知"
                self.hintLabel.textColor = Theme.danger
            }
        }
    }

    private func populateMenuBarModePopup() {
        let current = service.config.string("menuBarMode", default: "auto")
        modePicker.segmentCount = mergedMenuBarModeAvailable || current == "merged" ? 3 : 2
        for index in 0..<modePicker.segmentCount {
            modePicker.setLabel(["最近使用", "固定服务", "额度优先"][index], forSegment: index)
            modePicker.setToolTip(["跟随最近使用的服务", "始终显示选定服务", "显示剩余额度最紧张的服务"][index], forSegment: index)
            modePicker.setWidth(0, forSegment: index)
        }
        modePicker.selectedSegment = modeValues.firstIndex(of: current) ?? 0
        if let fixedChoiceRow {
            if current == "fixed" {
                if fixedChoiceRow.isHidden { fixedChoiceRow.isHidden = false; QuotaMotion.show(fixedChoiceRow, offset: 2) }
            } else { fixedChoiceRow.isHidden = true }
        }
    }

    private func populateFixedProviders() {
        let selected = service.config.string("menuBarProvider")
        fixedProviderPopup.removeAllItems()
        for id in providerOrder where !service.config.stringArray("hiddenProviders").contains(id) && service.config.bool("providers.\(id).enabled", default: true) {
            fixedProviderPopup.addItem(withTitle: ProviderStyles.style(for: id).shortName)
            fixedProviderPopup.lastItem?.representedObject = id
        }
        if let item = fixedProviderPopup.itemArray.first(where: { ($0.representedObject as? String) == selected }) {
            fixedProviderPopup.select(item)
        } else if fixedProviderPopup.numberOfItems > 0 {
            fixedProviderPopup.selectItem(at: 0)
        }
        fixedProviderPopup.isEnabled = fixedProviderPopup.numberOfItems > 0
    }

    private func makeMenuBarPage() -> [NSView] {
        populateMenuBarModePopup()
        modePicker.segmentDistribution = .fillEqually
        setWidth(Self.pickerWidth, for: modePicker)
        modePicker.trackingMode = .selectOne
        modePicker.segmentStyle = .rounded
        modePicker.selectedSegmentBezelColor = Theme.segmentTint
        modePicker.controlSize = .large
        modePicker.font = .systemFont(ofSize: 14, weight: .medium)
        modePicker.target = self
        modePicker.action = #selector(menuBarModeChanged)
        modePicker.setAccessibilityLabel("菜单栏显示方式")

        populateFixedProviders()
        fixedProviderPopup.font = .systemFont(ofSize: 14)
        fixedProviderPopup.bezelStyle = .texturedRounded
        fixedProviderPopup.controlSize = .large
        fixedProviderPopup.target = self
        fixedProviderPopup.action = #selector(fixedProviderSelected)
        fixedProviderPopup.setAccessibilityLabel("固定显示的服务")
        fixedProviderPopup.translatesAutoresizingMaskIntoConstraints = false
        setWidth(Self.pickerWidth, for: fixedProviderPopup)

        scaleSlider.step = 0.01
        scaleSlider.minValue = 0.5
        scaleSlider.maxValue = 1.5
        scaleSlider.doubleValue = service.menuBarIconScaleFactor
        scaleSlider.target = self
        scaleSlider.action = #selector(scaleChanged)
        scaleSlider.isContinuous = false
        scaleSlider.preview = { [weak self] value in
            self?.scaleLabel.stringValue = String(format: "%.2f×", value)
        }
        scaleSlider.setAccessibilityLabel("菜单栏图标大小")
        scaleSlider.translatesAutoresizingMaskIntoConstraints = false
        setWidth(188, for: scaleSlider)

        scaleLabel.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        scaleLabel.textColor = Theme.secondary
        scaleLabel.stringValue = String(format: "%.2f×", scaleSlider.doubleValue)

        let resetScale = styleActionButton(ThemeButton(title: "恢复默认", target: self, action: #selector(resetScale)))
        resetScale.bezelStyle = .rounded
        resetScale.isBordered = true
        resetScale.contentTintColor = Theme.accent

        let scaleRow = NSStackView(views: [scaleSlider, scaleLabel, resetScale])
        scaleRow.orientation = .horizontal
        scaleRow.alignment = .centerY
        scaleRow.spacing = 10

        let fixed = controlRow("固定服务", fixedProviderPopup, caption: nil)
        fixedChoiceRow = fixed
        fixed.isHidden = modePicker.selectedSegment != 1
        let mode = settingSection("菜单栏图标", symbol: "menubar.rectangle", rows: [
            controlRow("显示方式", modePicker, caption: nil), fixed, separator(),
            controlRow("图标大小", scaleRow, caption: nil)
        ])
        return [mode]
    }

    func refreshServiceOrder() {
        if pageViews[2] != nil { rebuildServiceList() }
        if pageViews[0] != nil { populateFixedProviders() }
    }

    private func moveService(_ id: String, to target: Int) -> Bool {
        var order = providerOrder
        guard order.indices.contains(target), let source = order.firstIndex(of: id), source != target else { return false }
        order.insert(order.remove(at: source), at: target)
        let previous = serviceViews.mapValues { $0.frame.minY }
        guard persist(["providerOrder": order]) else { return false }
        refreshServiceOrder()
        serviceList.layoutSubtreeIfNeeded()
        for (key, row) in serviceViews {
            guard let y = previous[key] else { continue }
            QuotaMotion.shift(row, by: min(28, max(-28, y - row.frame.minY)))
        }
        if let row = serviceViews[id], let handle = row.subviews.first(where: { $0 is ServiceOrderHandle }) {
            window?.makeFirstResponder(handle)
            row.scrollToVisible(row.bounds)
        }
        NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
        return true
    }

    private func makeServicesPage() -> NSView {
        serviceList.orientation = .vertical
        serviceList.alignment = .leading
        serviceList.spacing = 0
        rebuildServiceList()
        let tableHeader = NSView()
        tableHeader.heightAnchor.constraint(equalToConstant: 33).isActive = true
        let nameHeading = label("额度页顺序", size: 12, weight: .medium, color: Theme.secondary)
        let statusHeading = label("连接状态", size: 12, weight: .medium, color: Theme.secondary)
        let visibilityHeading = label("显示", size: 12, weight: .medium, color: Theme.secondary)
        let accountHeading = label("账户与接入", size: 12, weight: .medium, color: Theme.secondary)
        for heading in [nameHeading, statusHeading, visibilityHeading, accountHeading] {
            tableHeader.addSubview(heading)
            heading.translatesAutoresizingMaskIntoConstraints = false
            heading.centerYAnchor.constraint(equalTo: tableHeader.centerYAnchor).isActive = true
        }
        nameHeading.leadingAnchor.constraint(equalTo: tableHeader.leadingAnchor).isActive = true
        statusHeading.leadingAnchor.constraint(equalTo: tableHeader.leadingAnchor,
                                               constant: SettingsLayout.serviceWidth + SettingsLayout.serviceGap).isActive = true
        accountHeading.centerXAnchor.constraint(equalTo: tableHeader.trailingAnchor, constant: -SettingsLayout.actionWidth / 2).isActive = true
        let directory = ClosureButton(title: "接入目录…") { [weak self] in
            guard let self else { return }
            do {
                try FileManager.default.createDirectory(at: agentDirectory, withIntermediateDirectories: true,
                                                        attributes: [.posixPermissions: 0o700])
                NSWorkspace.shared.open(agentDirectory)
            } catch { NSApp.presentError(error) }
        }
        directory.toolTip = "打开其他 Agent 的额度文件目录"
        _ = styleActionButton(directory)
        serviceList.translatesAutoresizingMaskIntoConstraints = false
        serviceList.setAccessibilityElement(true)
        serviceList.setAccessibilityRole(.list)
        serviceList.setAccessibilityLabel("服务与账户列表")
        let reset = styleActionButton(ThemeButton(title: "恢复默认顺序", target: self, action: #selector(resetOrder)))
        let footer = NSStackView(views: [directory, NSView(), reset])
        footer.orientation = .horizontal
        footer.edgeInsets = NSEdgeInsets(top: 4, left: 0, bottom: 4, right: 0)

        if serviceScrollHeight == nil {
            FormStyle.apply(to: serviceScroll)
            serviceScroll.identifier = NSUserInterfaceItemIdentifier("service-scroll")
            serviceScroll.documentView = serviceList
            let clip = serviceScroll.contentView
            let height = serviceScroll.heightAnchor.constraint(equalToConstant: 400)
            serviceScrollHeight = height
            NSLayoutConstraint.activate([height, serviceList.topAnchor.constraint(equalTo: clip.topAnchor),
                serviceList.leadingAnchor.constraint(equalTo: clip.leadingAnchor),
                serviceList.widthAnchor.constraint(equalTo: clip.widthAnchor)])
        }
        updateServiceScrollHeight()
        let table = groupCard([tableHeader, separator(), serviceScroll, footer])
        displayHeading = visibilityHeading
        alignServiceHeading()
        return table
    }

    private func rebuildServiceList() {
        let order = providerOrder
        let names = order.map { ProviderStyles.style(for: $0).shortName }
        let identity = zip(order, names).map { $0 + ":" + $1 }
        guard identity != listedServices else { return }
        let previous = Set(listedServices)
        listedServices = identity
        for (id, view) in serviceViews where !order.contains(id) {
            view.removeFromSuperview()
            serviceViews.removeValue(forKey: id)
            providerStatusViews.removeValue(forKey: id)
            visibilitySwitches.removeValue(forKey: id)
            accountPopups.removeValue(forKey: id)
        }
        for (id, key) in zip(order, identity) {
            if serviceViews[id] == nil || !previous.contains(key) {
                serviceViews[id] = providerRow(id)
            }
        }
        displayServicePage()
        updateServiceScrollHeight()
    }

    private func updateServiceScrollHeight() {
        serviceScrollHeight?.constant = min(426, ceil(serviceList.fittingSize.height))
    }

    private func alignServiceHeading() {
        displayHeadingPosition?.isActive = false
        guard let first = providerOrder.first, let toggle = visibilitySwitches[first],
              let displayHeading, toggle.window != nil || serviceList.superview != nil else { return }
        displayHeadingPosition = displayHeading.centerXAnchor.constraint(equalTo: toggle.centerXAnchor)
        displayHeadingPosition?.isActive = true
    }

    @objc private func displayServicePage() {
        displayHeadingPosition?.isActive = false
        serviceList.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (index, id) in providerOrder.enumerated() {
            guard let row = serviceViews[id] else { continue }
            if !serviceList.arrangedSubviews.isEmpty {
                let rule = separator()
                serviceList.addArrangedSubview(rule)
                rule.widthAnchor.constraint(equalTo: serviceList.widthAnchor).isActive = true
            }
            if let handle = row.subviews.first(where: { $0 is ServiceOrderHandle }) {
                handle.setAccessibilityValue(NSNumber(value: index + 1))
            }
            serviceList.addArrangedSubview(row)
            row.widthAnchor.constraint(equalTo: serviceList.widthAnchor).isActive = true
        }
        alignServiceHeading()
    }

    private func thresholdRows() -> [NSView] {
        for (name, field) in [("警戒阈值", warningSlider), ("危险阈值", dangerSlider)] {
            field.font = .monospacedDigitSystemFont(ofSize: 13, weight: .medium)
            field.alignment = .center
            field.setAccessibilityLabel(name + "（%）")
            field.cell?.sendsActionOnEndEditing = true
            field.target = self
            field.action = #selector(percentChanged(_:))
            setWidth(88, for: field)
        }
        func thresholdControl(_ field: QuotaTextField, _ slider: ThemeSlider, _ name: String) -> NSView {
            field.pairedSlider = slider
            slider.preview = { [weak field] value in
                field?.stringValue = Self.thresholdText(value)
            }
            slider.minValue = field === warningSlider ? 2 : 1
            slider.maxValue = field === warningSlider ? 99 : 98
            slider.isContinuous = false
            slider.setAccessibilityLabel(name + "滑块")
            slider.target = self
            slider.action = #selector(thresholdDragged(_:))
            setWidth(142, for: slider)
            let row = NSStackView(views: [slider, field])
            row.spacing = 12
            return row
        }
        let warningControl = thresholdControl(warningSlider, warningScale, "警戒阈值")
        let dangerControl = thresholdControl(dangerSlider, dangerScale, "危险阈值")
        reloadPercentFields()

        warningSlider.toolTip = "2–99%，拖动左侧圆点调整，或点击数字输入"
        dangerSlider.toolTip = "至少比警戒值低 1 个百分点，拖动左侧圆点调整，或点击数字输入"
        return [controlRow("警戒阈值（%）", warningControl, caption: nil), separator(),
                controlRow("危险阈值（%）", dangerControl, caption: nil)]
    }

    private func makePaletteSection() -> NSView {
        let colorRow = NSStackView()
        colorRow.orientation = .horizontal
        colorRow.alignment = .centerY
        colorRow.spacing = 8
        populatePalette(colorRow)
        return groupCard([controlRow("额度颜色", colorRow, caption: nil)])
    }

    private func makeAlertsPage() -> NSView {
        notifySwitch.isOn = service.config.bool("notifications.enabled", default: false)
        notifySwitch.target = self
        notifySwitch.action = #selector(notificationToggled)
        notifySwitch.setAccessibilityLabel("低额度通知")
        notifySwitch.translatesAutoresizingMaskIntoConstraints = false

        notifyStatusLabel.stringValue = service.config.bool("notifications.enabled", default: false) ? "已开启" : "已关闭"
        notifyStatusLabel.font = .systemFont(ofSize: 12)
        notifyStatusLabel.applyRole(Theme.tertiary)
        notifyStatusLabel.lineBreakMode = .byTruncatingTail
        notifyStatusLabel.setAccessibilityLabel("通知权限状态")

        styleActionButton(testNotifyButton)
        testNotifyButton.target = self
        testNotifyButton.action = #selector(testNotification)

        styleActionButton(notificationSettingsButton)
        notificationSettingsButton.target = self
        notificationSettingsButton.action = #selector(openNotificationSettings)

        let notifyControl = NSStackView(views: [notifySwitch, testNotifyButton])
        notifyControl.orientation = .horizontal
        notifyControl.alignment = .centerY
        notifyControl.spacing = 10

        let permissionRow = NSStackView(views: [permissionMark, notifyStatusLabel, notificationSettingsButton])
        permissionRow.orientation = .horizontal
        permissionRow.alignment = .centerY
        permissionRow.spacing = 10

        func thresholdField(_ id: String, fallback: Double) -> QuotaTextField {
            let field = QuotaTextField()
            field.font = .monospacedDigitSystemFont(ofSize: 13, weight: .medium)
            field.alignment = .center
            field.stringValue = NSNumber(value: service.config.double("style.thresholds.\(id)", default: fallback)).stringValue
            field.setAccessibilityLabel(ProviderStyles.style(for: id).shortName + (id == "deepseek" ? " CNY" : " 积分") + "阈值")
            field.cell?.sendsActionOnEndEditing = true
            field.target = self
            field.action = #selector(thresholdFieldChanged)
            setWidth(88, for: field)
            creditThresholdFields[id] = field
            return field
        }

        thresholdError.textColor = Theme.danger
        thresholdError.isHidden = true
        let delivery = settingSection("通知方式", symbol: "bell", rows: [
            controlRow("低额度通知", notifyControl, caption: nil),
            separator(),
            controlRow("通知权限", permissionRow, caption: nil)
        ])
        let notifyRows: [NSView] = [
            controlRow("Trae 积分", thresholdField("trae", fallback: 200), caption: nil),
            separator(),
            controlRow("WorkBuddy 积分", thresholdField("workbuddy", fallback: 500), caption: nil),
            separator(),
            controlRow("DeepSeek 余额（CNY）", thresholdField("deepseek", fallback: 5), caption: "其他币种和 OpenCode Zen 在余额耗尽时提醒。"),
            thresholdError,
        ]

        refreshNotificationStatus()
        return composePage([delivery,
            settingSection("订阅剩余额度", symbol: "percent", description: "降至警戒值时提醒，危险值需更低。", rows: thresholdRows()),
            settingSection("积分与余额提醒", symbol: "slider.horizontal.3", rows: notifyRows)])
    }

    @discardableResult
    private func persist(_ changes: [String: Any]) -> Bool {
        guard !suppressDirty else { return false }
        do {
            try service.config.withRollback {
                for (key, value) in changes { service.config.set(key, value) }
                try service.config.save()
            }
            hintLabel.stringValue = "已自动保存"
            hintLabel.textColor = Theme.secondary
            QuotaMotion.settle(hintLabel)
            return true
        } catch {
            suppressDirty = true
            loadValues()
            suppressDirty = false
            reloadPercentFields()
            for (id, field) in creditThresholdFields {
                field.stringValue = NSNumber(value: service.config.double("style.thresholds." + id, default: ["deepseek":5, "trae":200, "workbuddy":500][id] ?? 0)).stringValue
            }
            refreshColorWells()
            scaleSlider.doubleValue = service.menuBarIconScaleFactor
            scaleLabel.stringValue = String(format: "%.2f×", service.menuBarIconScaleFactor)
            notifySwitch.isOn = service.config.bool("notifications.enabled", default: false)
            hintLabel.stringValue = "保存失败，已保留原设置"
            hintLabel.textColor = Theme.danger
            return false
        }
    }

    private func saveStyle(_ changes: [String: Any]) {
        guard persist(changes) else { return }
        QuotaStyle.apply(service.config)
        NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
    }

    private func populatePalette(_ colorRow: NSStackView) {
        colorWells = []
        for (index, color) in [QuotaStyle.healthyColor, QuotaStyle.warningColor, QuotaStyle.dangerColor].enumerated() {
            let well = NSColorWell()
            well.colorWellStyle = .minimal
            well.color = color.resolvedForAppearance()
            well.tag = index
            well.target = self
            well.action = #selector(colorChanged(_:))
            well.setAccessibilityLabel(["充足颜色", "警戒颜色", "危险颜色"][index])
            well.translatesAutoresizingMaskIntoConstraints = false
            well.widthAnchor.constraint(equalToConstant: 30).isActive = true
            well.heightAnchor.constraint(equalToConstant: 22).isActive = true
            well.wantsLayer = true
            well.layer?.cornerRadius = 5
            well.layer?.borderWidth = 0.5
            well.layer?.borderColor = Theme.separator.cgColor
            well.toolTip = "点按更换" + ["充足", "警戒", "危险"][index] + "颜色"
            well.setAccessibilityHelp("点按更换颜色")
            colorWells.append(well)
        }

        for (index, title) in ["充足", "警戒", "危险"].enumerated() {
            colorRow.addArrangedSubview(label(title, size: 12, color: Theme.secondary))
            colorRow.addArrangedSubview(colorWells[index])
            if index < 2 { colorRow.setCustomSpacing(16, after: colorWells[index]) }
        }
        resetColors.title = "恢复主题颜色"
        resetColors.target = self
        resetColors.action = #selector(restoreThemeColors)
        resetColors.setAccessibilityLabel("恢复主题额度颜色")
        _ = styleActionButton(resetColors)
        refreshColorWells()
        colorRow.addArrangedSubview(resetColors)
        colorRow.setCustomSpacing(20, after: colorWells[2])
    }

    @objc private func colorChanged(_ sender: NSColorWell) {
        let key = colorKeys[sender.tag]
        saveStyle(["style." + key: QuotaStyle.hex(sender.color), "style.customColors." + key: true])
        refreshColorWells()
    }

    @objc private func restoreThemeColors() {
        var changes: [String: Any] = [:]
        for key in colorKeys {
            changes["style." + key] = ""
            changes["style.customColors." + key] = false
        }
        saveStyle(changes)
        refreshColorWells()
    }

    private func refreshColorWells() {
        for (well, color) in zip(colorWells, [QuotaStyle.healthyColor, QuotaStyle.warningColor, QuotaStyle.dangerColor]) {
            well.color = color.resolvedForAppearance()
        }
        resetColors.isEnabled = QuotaStyle.hasCustomColors
    }

    private static func thresholdText(_ value: Double) -> String {
        let rounded = QuotaStyle.percent(value)
        return String(format: rounded == rounded.rounded() ? "%.0f" : "%.1f", rounded)
    }

    @objc private func thresholdDragged(_ slider: NSSlider) {
        let field = slider === warningScale ? warningSlider : dangerSlider
        field.stringValue = Self.thresholdText(slider.doubleValue)
        percentChanged(field)
    }

    @objc private func thresholdFieldChanged(_ sender: NSTextField) {
        guard let id = creditThresholdFields.first(where: { $0.value === sender })?.key else { return }
        let path = "style.thresholds.\(id)"
        let text = sender.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let value = Double(text), value.isFinite, (0...100_000).contains(value) else {
            sender.stringValue = NSNumber(value: service.config.double(path, default: ["deepseek": 5, "workbuddy": 500, "trae": 200][id] ?? 0)).stringValue
            thresholdError.stringValue = "\(ProviderStyles.style(for: id).shortName) 请输入 0–100000，已保留原值"
            thresholdError.isHidden = false
            sender.setAccessibilityHelp(thresholdError.stringValue)
            QuotaMotion.accent(sender, invalid: true)
            return
        }
        thresholdError.isHidden = true
        sender.setAccessibilityHelp(nil)
        if service.config.double(path, default: ["deepseek": 5, "workbuddy": 500, "trae": 200][id] ?? 0) == value { return }
        saveStyle([path: value])
    }

    private func reloadPercentFields() {
        warningSlider.stringValue = Self.thresholdText(QuotaStyle.warningPercent)
        dangerSlider.stringValue = Self.thresholdText(QuotaStyle.dangerPercent)
        warningScale.doubleValue = QuotaStyle.warningPercent
        dangerScale.maxValue = QuotaStyle.warningPercent - 1
        dangerScale.isEnabled = dangerScale.maxValue > dangerScale.minValue
        dangerScale.doubleValue = QuotaStyle.dangerPercent
    }

    @objc private func percentChanged(_ field: NSTextField) {
        let warning = field === warningSlider
        let lower: Double = warning ? 2 : 1
        let upper: Double = warning ? 99 : QuotaStyle.warningPercent - 1
        guard let input = Double(field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)), (lower...upper).contains(input) else {
            reloadPercentFields()
            let message = "请输入 " + lower.formatted() + "–" + upper.formatted() + "%，已保留原值"
            field.setAccessibilityHelp(message)
            QuotaMotion.accent(field, invalid: true)
            hintLabel.stringValue = message
            hintLabel.textColor = Theme.danger
            return
        }
        let value = QuotaStyle.percent(input)
        field.setAccessibilityHelp(nil)
        if value == (warning ? QuotaStyle.warningPercent : QuotaStyle.dangerPercent) {
            reloadPercentFields()
            return
        }
        if warning { saveStyle(["style.warningPercent": value, "style.dangerPercent": min(QuotaStyle.dangerPercent, QuotaStyle.percent(value - 1))]) }
        else { saveStyle(["style.dangerPercent": value]) }
        reloadPercentFields()
    }

    @objc private func notificationToggled() {
        if notifySwitch.isOn {
            NotificationService.shared.requestAuthorization { [weak self] granted in
                guard let self else { return }
                if granted {
                    self.refreshNotificationStatus()
                    self.notifyStatusLabel.applyRole(Theme.success)
                    self.saveStyle(["notifications.enabled": self.notifySwitch.isOn])
                } else {
                    self.notifySwitch.isOn = false
                    self.notifyStatusLabel.stringValue = "系统通知已关闭"
                    self.notifyStatusLabel.applyRole(Theme.warning)
                    self.saveStyle(["notifications.enabled": self.notifySwitch.isOn])
                }
            }
        } else {
            notifyStatusLabel.stringValue = "已关闭"
            notifyStatusLabel.applyRole(Theme.tertiary)
            saveStyle(["notifications.enabled": notifySwitch.isOn])
        }
    }

    @objc private func testNotification() {
        func submit() {
            testNotifyButton.isEnabled = false
            notifyStatusLabel.stringValue = "正在提交测试通知…"
            NotificationService.shared.sendTest { [weak self] accepted in
                guard let self else { return }
                self.testNotifyButton.isEnabled = true
                self.notifyStatusLabel.stringValue = accepted ? "系统已接收" : "提交失败，请检查系统通知设置"
                if accepted { NotificationService.shared.presentationStatus { [weak self] _, text in self?.notifyStatusLabel.stringValue = "已提交 · " + text } }
                self.notifyStatusLabel.applyRole(accepted ? Theme.success : Theme.warning)
            }
        }
        NotificationService.shared.authorizationStatus { [weak self] status in
            guard let self else { return }
            switch status {
            case .authorized, .provisional, .ephemeral:
                submit()
            case .denied:
                self.notifyStatusLabel.stringValue = "系统通知已关闭"
                self.notifyStatusLabel.applyRole(Theme.warning)
            case .notDetermined:
                NotificationService.shared.requestAuthorization { granted in
                    if granted {
                        submit()
                    } else {
                        self.notifyStatusLabel.stringValue = "未授权"
                        self.notifyStatusLabel.applyRole(Theme.warning)
                    }
                }
            @unknown default:
                break
            }
        }
    }

    private func refreshNotificationStatus() {
        NotificationService.shared.presentationStatus { [weak self] status, presentation in
            self?.presentNotificationPermission(status, presentation: presentation)
        }
    }

    func presentNotificationPermission(_ status: UNAuthorizationStatus, presentation: String) {
        switch status {
        case .authorized, .provisional, .ephemeral:
            permissionMark.state = .authorized
            notifyStatusLabel.stringValue = presentation
            notifyStatusLabel.applyRole(Theme.success)
        case .denied:
            permissionMark.state = .denied
            notifyStatusLabel.stringValue = "系统通知被关闭"
            notifyStatusLabel.applyRole(Theme.warning)
        default:
            permissionMark.state = .idle
            notifyStatusLabel.stringValue = "尚未授权"
            notifyStatusLabel.applyRole(Theme.tertiary)
        }
    }

    @objc private func openNotificationSettings() {
        let candidates = [
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension",
            "x-apple.systempreferences:com.apple.preference.notifications",
        ]
        for string in candidates {
            if let url = URL(string: string), NSWorkspace.shared.open(url) { return }
        }
    }

    private func makeAboutPage() -> NSView {
        let config = service.config.url.path
        let path = label(config, size: 11, color: Theme.secondary)
        path.lineBreakMode = .byTruncatingMiddle
        path.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let backupPath = FileBackup.directory(for: ConfigStore.defaultURL)
        let backup = label(backupPath.path, size: 11, color: Theme.secondary)
        backup.lineBreakMode = .byTruncatingMiddle
        backup.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let revealBackup = styleActionButton(ThemeButton(title: "在访达中显示", target: self, action: #selector(revealBackups)))
        let backupControl = NSStackView(views: [backup, revealBackup])
        backupControl.orientation = .horizontal
        backupControl.alignment = .centerY
        backupControl.spacing = 8

        endpointStatusLabel.font = .systemFont(ofSize: 10)
        endpointStatusLabel.textColor = Theme.tertiary
        endpointStatusLabel.lineBreakMode = .byTruncatingTail
        endpointStatusLabel.maximumNumberOfLines = 2
        endpointStatusLabel.stringValue = "未测试"
        endpointStatusLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        probeButton.target = self
        probeButton.action = #selector(runEndpointProbe)
        _ = styleActionButton(probeButton)
        let endpointControl = NSStackView(views: [endpointStatusLabel, probeButton])
        endpointControl.orientation = .horizontal
        endpointControl.alignment = .centerY
        endpointControl.spacing = 8
        endpointControl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        installStatusLabel.font = .systemFont(ofSize: 10)
        installStatusLabel.textColor = Theme.tertiary
        installStatusLabel.lineBreakMode = .byTruncatingTail
        installStatusLabel.maximumNumberOfLines = 2
        installStatusLabel.stringValue = "未检查"
        installStatusLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        installCheckButton.target = self
        installCheckButton.action = #selector(runInstallCheck)
        _ = styleActionButton(installCheckButton)
        let installControl = NSStackView(views: [installStatusLabel, installCheckButton])
        installControl.orientation = .horizontal
        installControl.alignment = .centerY
        installControl.spacing = 8
        installControl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let credits = label("simple-icons (CC0)", size: 10, color: Theme.tertiary)
        credits.lineBreakMode = .byWordWrapping
        credits.maximumNumberOfLines = 2

        let group = groupCard([
            controlRow("Agent 额度", label(appVersionText, size: 12, color: Theme.secondary), caption: nil),
            separator(),
            controlRow("配置文件", path, caption: nil),
            separator(),
            controlRow("自动备份", backupControl, caption: "保留最近 20 份"),
            separator(),
            controlRow("端点连通性", endpointControl, caption: nil),
            separator(),
            controlRow("安装诊断", installControl, caption: nil),
            separator(),
            controlRow("说明", credits, caption: nil),
        ])
        return composePage([group])
    }

    @objc private func revealBackups() {
        let directory = FileBackup.directory(for: ConfigStore.defaultURL)
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        NSWorkspace.shared.open(directory)
    }

    @objc private func runEndpointProbe() {
        probeButton.isEnabled = false
        endpointStatusLabel.stringValue = "测试中…"
        endpointStatusLabel.textColor = Theme.secondary
        DiagnosticsService.probe { [weak self] results in
            guard let self else { return }
            self.probeButton.isEnabled = true
            let reachable = results.filter { $0.reachable }
            let slow = reachable.compactMap { $0.milliseconds }.max() ?? 0
            let failed = results.filter { !$0.reachable }.map { $0.name }
            if failed.isEmpty {
                self.endpointStatusLabel.stringValue = "\(reachable.count)/\(results.count) 可达 · 最慢 \(slow)ms"
                self.endpointStatusLabel.textColor = Theme.secondary
            } else {
                self.endpointStatusLabel.stringValue = "\(reachable.count)/\(results.count) 可达 · 失败：\(failed.joined(separator: "、"))"
                self.endpointStatusLabel.textColor = Theme.warning
            }
            self.endpointStatusLabel.toolTip = results.map { "\($0.name) \($0.milliseconds.map { "\($0)ms" } ?? "不可达")" }.joined(separator: "\n")
        }
    }

    @objc private func runInstallCheck() {
        installCheckButton.isEnabled = false
        installStatusLabel.stringValue = "检查中…"
        installStatusLabel.textColor = Theme.secondary
        DiagnosticsService.inspectInstall { [weak self] report in
            guard let self else { return }
            self.installCheckButton.isEnabled = true
            self.installStatusLabel.stringValue = report.summary
            self.installStatusLabel.textColor = report.duplicateApps.isEmpty ? Theme.secondary : Theme.warning
            self.installStatusLabel.toolTip = "App：\(report.appPath)\n备份：\(report.backupPath)\nCollector：\(report.collectorPath)"
        }
    }

    // MARK: - 组件

    private func composePage(_ views: [NSView]) -> NSView {
        let stack = NSStackView(views: views)
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = SettingsLayout.sectionSpacing
        stack.translatesAutoresizingMaskIntoConstraints = false
        for view in views {
            view.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        }
        return stack
    }

    private func groupLabel(_ text: String) -> NSTextField {
        label(text, size: 12, weight: .semibold, color: Theme.accent)
    }

    private func groupCard(_ rows: [NSView]) -> NSView {
        let card = ThemedSurfaceView()
        card.wantsLayer = true
        card.designLayout = { [weak card] design in
            card?.surfaceColor = Theme.surface
            card?.surfaceBorderColor = Theme.separator
            card?.surfaceBorderWidth = design == .glass ? 0 : 0.7
            card?.layer?.cornerRadius = Theme.cardRadius
        }
        card.layer?.cornerCurve = .continuous
        card.translatesAutoresizingMaskIntoConstraints = false

        let stack = NSStackView(views: rows)
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 0
        stack.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: card.topAnchor, constant: SettingsLayout.rowPadding),
            stack.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -SettingsLayout.rowPadding),
            stack.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: SettingsLayout.cardPadding),
            stack.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -SettingsLayout.cardPadding),
        ])
        for row in rows {
            row.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        }
        return card
    }

    @discardableResult
    private func styleActionButton(_ button: NSButton) -> NSButton {
        button.bezelStyle = .rounded
        button.isBordered = true
        button.controlSize = .regular
        button.font = .systemFont(ofSize: 13, weight: .medium)
        button.contentTintColor = Theme.accent
        // Rebuilt settings pages reuse a few buttons; replace fixed dimensions
        // instead of stacking duplicate constraints on the same view.
        for constraint in button.constraints where
            constraint.firstItem === button &&
            (constraint.firstAttribute == .width || constraint.firstAttribute == .height) &&
            constraint.relation == .equal {
            constraint.isActive = false
        }
        button.widthAnchor.constraint(equalToConstant: SettingsLayout.actionWidth).isActive = true
        button.heightAnchor.constraint(equalToConstant: SettingsLayout.controlHeight).isActive = true
        return button
    }

    private func controlRow(_ title: String, _ control: NSView, caption captionText: String?) -> NSView {
        if let popup = control as? NSPopUpButton {
            popup.controlSize = .large
            popup.font = .systemFont(ofSize: 13, weight: .medium)
            popup.bezelStyle = .texturedRounded
            popup.contentTintColor = Theme.accent
        }
        let caption = captionText
        let titleLabel = label(title, size: 14, weight: .medium)
        titleLabel.setContentHuggingPriority(.required, for: .horizontal)

        let spacer = NSView()
        spacer.setContentHuggingPriority(NSLayoutConstraint.Priority(1), for: .horizontal)

        let top = NSStackView(views: [titleLabel, spacer, control])
        top.orientation = .horizontal
        top.alignment = .centerY
        top.spacing = 12
        top.translatesAutoresizingMaskIntoConstraints = false
        // NSStackView 会按 alignment rect 分配，部分自定义控件会留下奇怪的右侧缩进；
        // 这里把控件真实 frame 的 trailing 锁到行尾，保证所有控件右边缘一致。
        control.trailingAnchor.constraint(equalTo: top.trailingAnchor).isActive = true

        guard let caption else {
            top.heightAnchor.constraint(greaterThanOrEqualToConstant: SettingsLayout.rowMinHeight).isActive = true
            let wrapper = NSView()
            wrapper.translatesAutoresizingMaskIntoConstraints = false
            wrapper.addSubview(top)
            NSLayoutConstraint.activate([
                top.topAnchor.constraint(equalTo: wrapper.topAnchor, constant: SettingsLayout.rowPadding),
                top.bottomAnchor.constraint(equalTo: wrapper.bottomAnchor, constant: -SettingsLayout.rowPadding),
                top.leadingAnchor.constraint(equalTo: wrapper.leadingAnchor),
                top.trailingAnchor.constraint(equalTo: wrapper.trailingAnchor),
            ])
            return wrapper
        }

        let captionLabel = wrappingLabel(caption, size: 12, color: Theme.secondary, width: 500)
        let column = NSStackView(views: [top, captionLabel])
        column.orientation = .vertical
        column.alignment = .leading
        column.spacing = SettingsLayout.captionSpacing
        column.translatesAutoresizingMaskIntoConstraints = false
        top.widthAnchor.constraint(equalTo: column.widthAnchor).isActive = true
        column.edgeInsets = NSEdgeInsets(top: SettingsLayout.cardPadding / 2, left: 0, bottom: SettingsLayout.cardPadding / 2, right: 0)
        captionLabel.widthAnchor.constraint(equalTo: column.widthAnchor).isActive = true
        return column
    }

    private func separator() -> NSView {
        let line = ThemedSurfaceView()
        line.wantsLayer = true
        line.surfaceColor = NSColor.separatorColor.withAlphaComponent(0.16)
        line.translatesAutoresizingMaskIntoConstraints = false
        line.heightAnchor.constraint(equalToConstant: 1).isActive = true
        return line
    }

    private func providerRow(_ id: String) -> NSView {
        let style = ProviderStyles.style(for: id)
        let avatar = ProviderMarkView(provider: id, size: 24)
        let nameSize: CGFloat = 14
        let name = label(style.shortName, size: nameSize, weight: .semibold)
        name.themeFont = { Theme.providerFont(size: nameSize, weight: .semibold) }

        let dot = ThemedSurfaceView()
        dot.wantsLayer = true
        dot.surfaceColor = Theme.tertiary
        dot.translatesAutoresizingMaskIntoConstraints = false
        dot.widthAnchor.constraint(equalToConstant: 6).isActive = true
        dot.heightAnchor.constraint(equalToConstant: 6).isActive = true
        dot.layer?.cornerRadius = 3

        let status = label("未检测", size: 12, color: Theme.secondary)
        let statusRow = NSStackView(views: [dot, status])
        statusRow.orientation = .horizontal
        statusRow.spacing = 5
        statusRow.alignment = .centerY

        name.lineBreakMode = .byTruncatingTail
        name.toolTip = style.shortName
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        status.lineBreakMode = .byTruncatingTail
        status.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        statusRow.identifier = .init("service-status")

        let spacer = NSView()
        spacer.setContentHuggingPriority(NSLayoutConstraint.Priority(1), for: .horizontal)

        let visibility = AccentSwitch()
        visibility.isOn = !service.config.stringArray("hiddenProviders").contains(id) && service.config.bool("providers.\(id).enabled", default: true)
        visibility.target = self
        visibility.action = #selector(visibilityChanged(_:))
        visibility.identifier = NSUserInterfaceItemIdentifier(id)
        visibility.toolTip = "在面板和菜单栏显示"
        visibility.setAccessibilityLabel("\(style.shortName) 在面板和菜单栏显示")
        visibilitySwitches[id] = visibility

        // 账户选择器：默认隐藏，reloadAccounts() 在后端返回多账户时显示。
        let account = SettingsPopUpButton()
        account.font = .systemFont(ofSize: 11)
        account.bezelStyle = .texturedRounded
        account.controlSize = .small
        account.target = self
        account.action = #selector(accountChanged(_:))
        account.identifier = NSUserInterfaceItemIdentifier(id)
        account.setAccessibilityLabel("\(style.shortName) 账户")
        account.translatesAutoresizingMaskIntoConstraints = false
        setWidth(SettingsLayout.actionWidth, for: account)
        account.isHidden = true
        accountPopups[id] = account

        let grip = NSImageView(image: NSImage(systemSymbolName: "line.3.horizontal", accessibilityDescription: nil)!)
        var actions: [NSView] = [account]
        if ProviderRegistry.provider(withID: id)?.supportsMultipleAccounts == true {
            let manage = ClosureButton(title: "账户管理…") { [weak self] in
                self?.manageAccounts(for: id)
            }
            manage.isBordered = true
            manage.setAccessibilityLabel("管理 \(style.shortName) 账户")
            manage.toolTip = "登录、添加或切换账户"
            actions += [visibility, styleActionButton(manage)]
        } else if id == "doubao" {
            let access = ClosureButton(title: "读取权限…", onTap: DoubaoQuota.openPermissions)
            access.toolTip = "在屏幕录制权限中允许 Agent 额度读取豆包侧栏"
            let configure = ClosureButton(title: "配置…") { [weak self] in self?.onOpenSetup(id) }
            configure.isBordered = true
            configure.setAccessibilityLabel("配置 \(style.shortName)")
            actions += [styleActionButton(access), visibility, styleActionButton(configure)]
        } else {
            let source = ClosureButton(title: "查看文件") { [weak self] in
                guard let directory = self?.agentDirectory else { return }
                NSWorkspace.shared.activateFileViewerSelecting([directory.appendingPathComponent(id + ".json")])
            }
            actions += [visibility, styleActionButton(source)]
        }
        grip.contentTintColor = Theme.secondary
        let handle = ServiceOrderHandle(views: [grip, avatar, name, NSView()])
        grip.widthAnchor.constraint(equalToConstant: 16).isActive = true
        handle.widthAnchor.constraint(equalToConstant: SettingsLayout.serviceWidth).isActive = true
        handle.spacing = 12
        handle.alignment = .centerY
        handle.focusRingType = .exterior
        handle.toolTip = "拖动调整额度页顺序，也可用上下方向键移动"
        handle.setAccessibilityElement(true)
        handle.setAccessibilityRole(.incrementor)
        handle.setAccessibilityLabel(style.shortName + " 额度页顺序")
        handle.setAccessibilityHelp(handle.toolTip)
        handle.onMove = { [weak self] index in self?.moveService(id, to: index) == true }
        let row = NSStackView(views: [handle, statusRow, spacer] + actions)
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = SettingsLayout.serviceGap
        row.edgeInsets = NSEdgeInsets(top: 12, left: 0, bottom: 12, right: 0)
        providerStatusViews[id] = (dot, status)
        return row
    }

    // MARK: - 多账户

    /// 后端账户数据变化后调用；只有多于一个账户时才显示选择器，避免无意义控件。
    func reloadAccounts() {
        guard isWindowLoaded, !accountPopups.isEmpty else { return }
        for (id, popup) in accountPopups {
            let accounts = accountsProvider?(id) ?? accountStore.accounts(for: id)
            popup.removeAllItems()
            for account in accounts {
                let title = account.label.isEmpty ? (account.account ?? account.id) : account.label
                popup.addItem(withTitle: title)
                popup.lastItem?.representedObject = account.id
            }
            let active = activeAccountProvider?(id) ?? accountStore.activeAccountID(for: id)
            if let active,
               let index = accounts.firstIndex(where: { $0.id == active }) {
                popup.selectItem(at: index)
            }
            let showsPicker = accounts.count > 1
            popup.isHidden = !showsPicker
            popup.toolTip = showsPicker
                ? "切换 \(ProviderStyles.style(for: id).shortName) 账户"
                : nil
        }
    }

    @objc private func accountChanged(_ sender: NSPopUpButton) {
        guard let id = sender.identifier?.rawValue,
              let accountID = sender.selectedItem?.representedObject as? String else { return }
        let accountLabel = sender.selectedItem?.title ?? accountID
        if let onSelectAccount {
            onSelectAccount(id, accountID)
        } else {
            do {
                // activate 会把选中账号的凭据镜像回扁平字段，兼容现有 collector。
                _ = try accountStore.activate(accountID, for: id)
                service.refresh(only: id)
            } catch {
                reloadAccounts()
                hintLabel.stringValue = "切换失败：\(error.localizedDescription)"
                hintLabel.textColor = Theme.danger
                return
            }
        }
        hintLabel.stringValue = "已切换 \(ProviderStyles.style(for: id).shortName) 账户：\(accountLabel)"
        hintLabel.textColor = Theme.secondary
    }

    /// 仅供截图/回归：打开某家的账户管理 sheet。
    func openAccountManagerForDebug(_ provider: String, showForm: Bool = false) {
        manageAccounts(for: provider)
        if showForm { accountManager?.beginFormForDebug() }
    }

    func manageAccounts(for id: String) {
        guard let window, accountManager == nil else { return }
        let manager = AccountManagerWindowController(provider: id, service: service) { [weak self] in
            guard let self else { return }
            self.reloadAccounts()
            self.service.refresh(only: id)
        }
        guard let sheet = manager.window else { return }
        accountManager = manager
        window.beginSheet(sheet) { [weak self] response in
            self?.accountManager = nil
            self?.reloadAccounts()
            if response == .OK { self?.onOpenSetup(id) }
        }
    }

    // MARK: - 导航

    @objc private func navTapped(_ sender: SettingsTabButton) {
        selectPage(sender.tag)
    }

    /// 仅供截图/回归：按名称切换设置页。
    func showServicesPage() { selectPage(2) }

    func focusNavigation() {
        window?.makeFirstResponder(navButtons[selectedPage])
    }

    func selectPageForDebug(_ name: String) {
        let map = ["general": 4, "menubar": 0, "services": 2, "alerts": 1, "periods": 0, "colors": 0, "appearance": 0, "access": 3, "checkin": 3, "run": 4, "about": 4]
        if let index = map[name] { selectPage(index) }
    }

    private func makePage(_ index: Int) -> NSView {
        let sections: [NSView]
        switch index {
        case 0: sections = [appearancePanel()] + makeMenuBarPage() + [makePaletteSection()]
        case 1: sections = [makeAlertsPage()]
        case 2: sections = [makeServicesPage()]
        case 3: sections = [makeCheckinSection(), makeDoubaoSection(), makeLoginSection()]
        default: sections = [makeGeneralPage(), makeAboutPage()]
        }
        let page = composePage(sections)
        page.identifier = NSUserInterfaceItemIdentifier("settings-page")
        pageViews[index] = page
        contentStack.addArrangedSubview(page)
        page.widthAnchor.constraint(equalTo: contentStack.widthAnchor).isActive = true
        switch index {
        case 2: updateProviderStatuses(service.snapshot); reloadAccounts()
        case 3: refreshLoginState(); updateCheckinStatus()
        case 4: loadConnectionValues()
        default: break
        }
        return page
    }

    private func selectPage(_ index: Int) {
        guard Self.destinations.indices.contains(index) else { return }
        window?.makeFirstResponder(nil)
        let previous = pageViews[selectedPage]
        let source = navButtons[selectedPage]
        let forward = index > selectedPage
        if index != selectedPage { previous?.isHidden = true }
        selectedPage = index
        if index == 2, previous !== pageViews[index], pageViews[index] != nil {
            updateProviderStatuses(service.snapshot)
        }
        if index == 3 {
            checkin.refreshFromDisk()
            updateCheckinStatus()
        }
        let page = pageViews[index] ?? makePage(index)
        page.isHidden = false
        for (i, button) in navButtons.enumerated() {
            button.selected = i == index
        }
        if previous == nil {
            // AppKit may otherwise select the first editable threshold during activation.
            window?.initialFirstResponder = navButtons[index]
            focusNavigation()
        }
        contentStack.layoutSubtreeIfNeeded()
        if index == 0, previous != nil { populateFixedProviders() }
        if let previous, page !== previous {
            contentStack.enclosingScrollView?.contentView.scroll(to: .zero)
            if let nav = source.superview {
                QuotaMotion.glide(from: source, to: navButtons[index], in: nav, calendar: false)
            }
            QuotaMotion.page(page, forward: forward)
        }


        if ProcessInfo.processInfo.environment["AQB_LOG"] == "1" {
            log("settings stack=\(contentStack.frame) doc=\(contentStack.superview?.frame ?? .zero)")
            for (i, p) in pageViews where !p.isHidden {
                log("page\(i) frame=\(p.frame) sub=\((p as? NSStackView)?.arrangedSubviews.map { $0.frame } ?? [])")
            }
        }
    }

    // MARK: - 数据

    private func loadConnectionValues() {
        let config = service.config
        if let index = refreshOptions.firstIndex(where: { $0.1 == config.refreshSeconds }) {
            refreshPopup.selectItem(at: index)
        } else {
            let seconds = config.refreshSeconds
            if !refreshPopup.itemArray.contains(where: { ($0.representedObject as? Int) == seconds }) {
                refreshPopup.addItem(withTitle: "\(seconds) 秒")
                refreshPopup.lastItem?.representedObject = seconds
            }
            refreshPopup.select(refreshPopup.itemArray.first { ($0.representedObject as? Int) == seconds })
        }
        let proxy = config.string("proxy", default: "auto")
        let index = ["", "auto"].contains(proxy) ? 0 : (["off", "none"].contains(proxy) ? 1 : 2)
        proxyMode.selectItem(at: index)
        let showProxy = index == 2
        if showProxy {
            if proxyField.isHidden { proxyField.isHidden = false; QuotaMotion.show(proxyField, offset: 2) }
        } else { proxyField.isHidden = true }
        proxyField.stringValue = index == 2 ? proxy : ""
        refreshLoginState()
    }

    private func loadValues() {
        if pageViews[4] != nil { loadConnectionValues() }
        updateCheckinStatus()
        guard pageViews[0] != nil else { return }
        let config = service.config
        populateMenuBarModePopup()
        let preferred = config.string("menuBarProvider", default: "codex")
        if let index = fixedProviderPopup.itemArray.firstIndex(where: { ($0.representedObject as? String) == preferred }) {
            fixedProviderPopup.selectItem(at: index)
        }
    }

    func refreshLoginState() {
        guard pageViews[3] != nil else { return }
        loginSwitch.isOn = LaunchAtLogin.isEnabled
        loginStatusLabel.stringValue = LaunchAtLogin.statusText
        loginStatusLabel.textColor = LaunchAtLogin.requiresApproval ? Theme.warning : Theme.tertiary
    }

    func updateProviderStatuses(_ snapshot: QuotaSnapshot?) {
        guard pageViews[2] != nil else { return }
        rebuildServiceList()
        for id in providerOrder {
            guard let views = providerStatusViews[id] else { continue }
            defer { views.text.toolTip = views.text.stringValue }
            guard let provider = snapshot?.providers.first(where: { $0.id == id }) else {
                views.text.stringValue = "未检测"
                views.text.textColor = Theme.secondary
                views.dot.surfaceColor = Theme.tertiary
                continue
            }
            if provider.cached == true {
                views.text.stringValue = provider.displaySubtitle
                // 灰色只表示“上次读取”，橙色留给需要处理的状态。
                views.text.textColor = Theme.secondary
                views.dot.surfaceColor = Theme.tertiary
                continue
            }
            switch provider.status {
            case "ok":
                views.text.stringValue = provider.displayPlan.map { "已连接 · \($0)" } ?? "已连接"
                views.text.textColor = Theme.secondary
                views.dot.surfaceColor = QuotaStyle.healthyColor
            case "warn":
                views.text.stringValue = provider.detail ?? "额度紧张"
                views.text.textColor = Theme.warning
                views.dot.surfaceColor = Theme.warning
            case "error":
                views.text.stringValue = ProviderErrorText.summary(provider.error ?? provider.detail)
                views.text.textColor = Theme.danger
                views.dot.surfaceColor = Theme.danger
            case "unconfigured":
                views.text.stringValue = "需要配置"
                views.text.textColor = Theme.warning
                views.dot.surfaceColor = Theme.warning
            default:
                views.text.stringValue = "已停用"
                views.text.textColor = Theme.tertiary
                views.dot.surfaceColor = Theme.tertiary
            }
        }
    }

    // MARK: - 动作

    @objc private func appearanceChanged() {
        let index = appearancePicker.selectedSegment
        guard appearanceModes.indices.contains(index) else { return }
        if persist(["appearance": appearanceModes[index]]) { onAppearanceChanged() }
        updateAppearanceChoices()
    }

    private func updateAppearanceChoices() {
        let current = DesignTheme(setting: service.config.string("designTheme"))
        themePicker.selectedSegment = DesignTheme.allCases.firstIndex(of: current) ?? 0
        themePicker.updatePreview()
        appearancePicker.selectedSegment = appearanceModes.firstIndex(of: service.config.string("appearance")) ?? 0
        let fill = Theme.segmentTint
        for picker in [themePicker, appearancePicker, modePicker] { picker.selectedSegmentBezelColor = fill }
    }

    @objc private func checkinAutoChanged() {
        if persist(["checkin.auto": checkinSwitch.isOn]) {
            NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
        }
        updateCheckinStatus()
    }

    @objc private func checkinHourChanged() {
        guard persist(["checkin.hour": checkinHourPopup.indexOfSelectedItem]) else { return }
        NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
        updateCheckinStatus()
    }

    @objc private func checkinNow() {
        checkinButton.isEnabled = false
        onCheckin()
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak self] in
            self?.checkinButton.isEnabled = true
        }
    }

    func updateCheckinStatus() {
        guard pageViews[3] != nil else { return }
        let nextCheckinText = checkin.statusText
        if checkinStatusLabel.stringValue != nextCheckinText {
            checkinStatusLabel.stringValue = nextCheckinText
            QuotaMotion.settle(checkinStatusLabel)
        }
        checkinStatusLabel.toolTip = service.config.string("checkin.lastDetail")
        let hasFailure = service.config.string("checkin.lastSummary").contains("失败")
        checkinStatusLabel.textColor = hasFailure ? Theme.warning : Theme.secondary
        checkinSwitch.isOn = checkin.isAutoEnabled
        let config = service.config
        doubaoAuto.isOn = checkin.doubaoEnabled
        let available = config.bool("providers.doubao.enabled", default: true)
            && !config.string("providers.doubao.cookie").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        doubaoAuto.isEnabled = LaunchAgentInstaller.ownsBackgroundTasks && (available || doubaoAuto.isOn)
        doubaoState.stringValue = available ? checkin.doubaoStatus() : "请先配置豆包登录态"
        doubaoState.textColor = Theme.secondary
        checkinHourPopup.isEnabled = checkinSwitch.isOn || doubaoAuto.isOn
        checkinButton.title = checkin.isRunning ? "签到中…" : "立即签到"
        checkinButton.isEnabled = !checkin.isRunning
        checkinButton.isHidden = checkin.hasCheckedInToday
    }

    /// Theme changes rebuild the settings surface. Light/dark changes only
    /// refresh resolved colors; a new theme replaces type, radii, surfaces and
    /// tinted controls together so no stale color or font survives.
    private func rebuildForTheme() {
        guard let window else { return }
        let page = selectedPage
        window.contentView = buildContent()
        lastBuiltTheme = Theme.design
        suppressDirty = true
        selectPage(page)
        suppressDirty = false
    }

    func reloadForAppearance() {
        guard let window else { return }
        if lastBuiltTheme != Theme.design, window.isVisible {
            autoreleasepool { rebuildForTheme() }
            return
        }
        guard let content = window.contentView else { return }
        window.appearance = NSApp.appearance
        Theme.refreshViews(content)
        if let sheet = window.attachedSheet?.contentView { Theme.refreshViews(sheet) }

        // 这些控件保存的是静态 CGColor / 具体色，需要在外观切换后重新解析。
        navButtons.forEach { $0.refreshAppearance() }
        if pageViews[0] != nil {
            updateAppearanceChoices()
            scaleSlider.needsDisplay = true
            refreshColorWells()
        }
        if pageViews[1] != nil {
            warningSlider.needsDisplay = true
            dangerSlider.needsDisplay = true
        }

        // 状态色（成功/警告/危险）在深色外观下也是动态色，重算一次圆点与文字。
        updateProviderStatuses(service.snapshot)
        content.needsDisplay = true
    }

    @objc private func menuBarModeChanged() {
        guard !suppressDirty else { return }
        guard modeValues.indices.contains(modePicker.selectedSegment) else { return }
        let mode = modeValues[modePicker.selectedSegment]
        var changes: [String: Any] = ["menuBarMode": mode]
        if mode == "fixed", let id = fixedProviderPopup.selectedItem?.representedObject as? String {
            changes["menuBarProvider"] = id
        }
        if persist(changes) {
            if let fixedChoiceRow {
                if mode == "fixed" {
                    if fixedChoiceRow.isHidden { fixedChoiceRow.isHidden = false; QuotaMotion.show(fixedChoiceRow, offset: 2) }
                } else { fixedChoiceRow.isHidden = true }
            }
            NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
        }
    }

    @objc private func fixedProviderSelected() {
        modePicker.selectedSegment = 1
        if persist(["menuBarMode": "fixed", "menuBarProvider": fixedProviderPopup.selectedItem?.representedObject as? String ?? "codex"]) {
            NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
        }
    }

    @objc private func refreshOptionChanged() {
        guard !suppressDirty, let seconds = refreshPopup.selectedItem?.representedObject as? Int else { return }
        if persist(["refreshSeconds": seconds]) { onSaved() }
    }

    @objc private func proxyModeChanged() {
        let custom = proxyMode.indexOfSelectedItem == 2
        if custom {
            if proxyField.isHidden { proxyField.isHidden = false; QuotaMotion.show(proxyField, offset: 2) }
        } else { proxyField.isHidden = true }
        proxyError.isHidden = true
        if custom {
            window?.makeFirstResponder(proxyField)
            if proxyField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                proxyError.isHidden = true
                hintLabel.stringValue = "自定义代理地址未填写，尚未保存"
                hintLabel.textColor = Theme.secondary
            } else {
                saveProxy()
            }
        } else {
            let mode = proxyMode.indexOfSelectedItem == 1 ? "off" : "auto"
            if persist(["proxy": mode]) { onSaved() }
        }
    }

    private func saveProxy() {
        guard !suppressDirty, proxyMode.indexOfSelectedItem == 2 else { return }
        let value = proxyField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.contains(where: { $0.isWhitespace }),
              let url = URLComponents(string: value),
              ["http","https","socks4","socks4a","socks5","socks5h"].contains(url.scheme?.lowercased() ?? ""),
              url.host?.isEmpty == false, url.port.map({ (1...65535).contains($0) }) ?? true else {
            hintLabel.stringValue = "代理地址无效，已保留上次设置"
            hintLabel.textColor = Theme.danger
            proxyError.stringValue = "代理地址无效"
            proxyError.isHidden = false
            proxyField.setAccessibilityHelp(hintLabel.stringValue)
            QuotaMotion.accent(proxyField, invalid: true)
            return
        }
        proxyError.isHidden = true
        proxyField.setAccessibilityHelp(nil)
        if persist(["proxy": value]) { onSaved() }
    }

    @objc private func loginSwitchChanged() {
        if let error = LaunchAtLogin.set(loginSwitch.isOn) {
            let alert = NSAlert()
            alert.messageText = "无法修改开机启动"
            alert.informativeText = error
            alert.alertStyle = .warning
            alert.runModal()
        }
        refreshLoginState()
    }

    @objc private func scaleChanged() {
        let factor = scaleSlider.doubleValue
        scaleLabel.stringValue = String(format: "%.2f×", factor)
        let baseline = service.config.double("menuBarIconScaleBaseline", default: 1.43)
        guard persist(["menuBarIconScaleFactor": factor, "menuBarIconScale": factor * baseline]) else { return }
        NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
    }

    @objc private func resetScale() {
        scaleSlider.doubleValue = 1.0
        scaleChanged()
        QuotaMotion.settle(scaleLabel)
    }

    @objc private func visibilityChanged(_ view: NSView) {
        guard let sender = view as? AccentSwitch else { return }
        guard let id = sender.identifier?.rawValue else { return }
        var hidden = Set(service.config.stringArray("hiddenProviders"))
        if sender.isOn {
            hidden.remove(id)
        } else {
            hidden.insert(id)
        }
        var changes: [String: Any] = ["hiddenProviders": Array(hidden).sorted()]
        let enabling = sender.isOn && !service.config.bool("providers.\(id).enabled", default: true)
        if enabling { changes["providers.\(id).enabled"] = true }
        guard persist(changes) else { sender.isOn.toggle(); return }
        populateFixedProviders()
        if enabling { service.refresh(only: id) }
        NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
    }

    @objc private func resetOrder() {
        guard persist(["providerOrder": ProviderRegistry.displayOrder([])]) else { return }
        refreshServiceOrder()
        serviceList.scroll(.zero)
        QuotaMotion.settle(serviceList)
        hintLabel.stringValue = "已恢复默认顺序"
        hintLabel.textColor = Theme.secondary
        NotificationCenter.default.post(name: .quotaSettingsChanged, object: nil)
    }

    @objc private func openConfig() {
        NSWorkspace.shared.open(service.config.url)
    }
}

extension SettingsWindowController: NSTextFieldDelegate {
    func controlTextDidEndEditing(_ obj: Notification) {
        guard let field = obj.object as? NSTextField else { return }
        if field === proxyField {
            saveProxy()
        }
    }
}

// MARK: - 账户管理窗口

/// 以 sheet 形式管理某个 provider 的多个账户：添加（名称 + 凭据字段）、编辑、
/// 删除、设为当前。凭据字段完全来自 `AccountStore.credentialKeysByProvider`，
/// 不假设任何 provider 的扁平字段。
final class AccountManagerWindowController: NSWindowController {
    private var formFooter: NSView?
    private lazy var accountTitle = label("", size: 22, weight: .bold)
    private lazy var loginHint = label("", size: 12, color: Theme.secondary)
    private var showingForm = false
    private let provider: String
    private let store: AccountStore
    private let service: QuotaService
    private var formRevision = UUID()
    private let onChanged: () -> Void

    private let container = ThemedSurfaceView()
    private var accountPage = 0
    private let contentStack = FlippedStackView()
    private let listStack = NSStackView()
    private let formContainer = ThemedSurfaceView()
    private let formStack = NSStackView()
    private let labelField = QuotaTextField()
    private let identityField = QuotaTextField()
    private let accountMode = ThemeSegments(labels: ["Go 订阅", "Zen 余额"], trackingMode: .selectOne, target: nil, action: nil)
    private let editionSelector = SettingsPopUpButton()
    private var credentialRows: [String: NSView] = [:]
    private var credentialFields: [String: NSTextField] = [:]
    private let statusLabel = NSTextField(labelWithString: "")
    private let footerStatusLabel = NSTextField(labelWithString: "")
    private var accounts: [ProviderAccount] = []
    private var editingAccount: ProviderAccount?

    private var providerName: String { ProviderStyles.style(for: provider).shortName }

    init(provider: String, service: QuotaService, onChanged: @escaping () -> Void) {
        self.provider = provider
        self.service = service
        self.store = AccountStore(config: service.config)
        self.onChanged = onChanged

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 235),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        window.title = "管理 \(ProviderStyles.style(for: provider).shortName) 账户"
        window.isReleasedWhenClosed = false
        window.appearance = NSApp.appearance
        window.center()
        super.init(window: window)
        buildContent()
        reload(revealing: store.activeAccountID(for: provider))
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    /// 仅供截图/回归：直接展开添加表单。
    func beginFormForDebug() {
        beginForm(editing: nil)
    }

    // MARK: 构建

    private func buildContent() {
        guard let window else { return }
        container.frame = NSRect(x: 0, y: 0, width: 600, height: 235)
        container.wantsLayer = true
        container.surfaceColor = Theme.background
        window.contentView = container

        accountTitle.stringValue = providerName + " 账户"
        accountTitle.themeFont = { Theme.headingFont(size: 22, weight: .bold) }
        let header = NSStackView(views: [ProviderMarkView(provider: provider, size: 28), accountTitle, NSView()])
        header.alignment = .centerY
        header.spacing = 12
        header.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(header)

        // 账户列表直接放在容器里，不再用 scrollView 包一层：
        // NSStackView 在 flipped document 中容易把首行顶到底部，造成大片空白。
        contentStack.orientation = .vertical
        contentStack.alignment = .leading
        contentStack.spacing = 10
        contentStack.detachesHiddenViews = true
        contentStack.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(contentStack)

        listStack.orientation = .vertical
        listStack.alignment = .leading
        listStack.spacing = 8
        listStack.detachesHiddenViews = true
        listStack.translatesAutoresizingMaskIntoConstraints = false

        formContainer.isHidden = true
        contentStack.addArrangedSubview(listStack)
        contentStack.addArrangedSubview(formContainer)
        listStack.widthAnchor.constraint(equalTo: contentStack.widthAnchor).isActive = true
        formContainer.widthAnchor.constraint(equalTo: contentStack.widthAnchor).isActive = true

        NSLayoutConstraint.activate([
            header.topAnchor.constraint(equalTo: container.topAnchor, constant: 20),
            header.leadingAnchor.constraint(equalTo: container.leadingAnchor, constant: 20),
            header.trailingAnchor.constraint(equalTo: container.trailingAnchor, constant: -20),

            contentStack.topAnchor.constraint(equalTo: header.bottomAnchor, constant: 14),
            contentStack.leadingAnchor.constraint(equalTo: container.leadingAnchor, constant: 20),
            contentStack.trailingAnchor.constraint(equalTo: container.trailingAnchor, constant: -20),

        ])

        let add = ThemeButton(title: "添加账户", target: self, action: #selector(addTapped))
        add.bezelStyle = .rounded
        add.primaryAction = true
        add.font = .systemFont(ofSize: 12, weight: .medium)
        add.setAccessibilityLabel("添加 \(providerName) 账户")

        let done = ThemeButton(title: "完成", target: self, action: #selector(doneTapped))
        done.bezelStyle = .rounded

        footerStatusLabel.font = .systemFont(ofSize: 12)
        footerStatusLabel.textColor = Theme.secondary
        footerStatusLabel.lineBreakMode = .byTruncatingTail
        footerStatusLabel.setAccessibilityLabel("账户管理状态")
        footerStatusLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        footerStatusLabel.widthAnchor.constraint(lessThanOrEqualToConstant: 260).isActive = true

        let footerSpacer = NSView()
        footerSpacer.setContentHuggingPriority(NSLayoutConstraint.Priority(1), for: .horizontal)

        for button in [done, add] {
            button.heightAnchor.constraint(equalToConstant: 32).isActive = true
            button.widthAnchor.constraint(equalToConstant: button === done ? 72 : 108).isActive = true
        }
        done.keyEquivalent = "\u{1b}"
        let setup = ThemeButton(title: "登录与接入…", target: self, action: #selector(setupTapped))
        setup.setAccessibilityLabel(providerName + " 登录与接入")
        setup.widthAnchor.constraint(equalToConstant: 108).isActive = true
        setup.heightAnchor.constraint(equalToConstant: 32).isActive = true
        let footer = NSStackView(views: [setup, footerStatusLabel, footerSpacer, done, add])
        formFooter = footer
        footer.orientation = .horizontal
        footer.alignment = .centerY
        footer.spacing = 10
        footer.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(footer)

        NSLayoutConstraint.activate([
            footer.leadingAnchor.constraint(equalTo: container.leadingAnchor, constant: 20),
            footer.trailingAnchor.constraint(equalTo: container.trailingAnchor, constant: -20),
            footer.bottomAnchor.constraint(equalTo: container.bottomAnchor, constant: -16),
            footer.heightAnchor.constraint(equalToConstant: 32),
        ])
    }

    private func buildForm() {
        formContainer.wantsLayer = true
        formContainer.surfaceColor = Theme.surface
        formContainer.surfaceBorderColor = Theme.separator
        formContainer.surfaceBorderWidth = 0
        formContainer.layer?.cornerRadius = Theme.cardRadius
        formContainer.layer?.cornerCurve = .continuous
        formContainer.translatesAutoresizingMaskIntoConstraints = false
        formFooter?.isHidden = false
        formContainer.isHidden = true

        formStack.orientation = .vertical
        formStack.alignment = .leading
        formStack.spacing = 12
        formStack.translatesAutoresizingMaskIntoConstraints = false
        formContainer.addSubview(formStack)
        NSLayoutConstraint.activate([
            formStack.topAnchor.constraint(equalTo: formContainer.topAnchor, constant: 14),
            formStack.bottomAnchor.constraint(equalTo: formContainer.bottomAnchor, constant: -14),
            formStack.leadingAnchor.constraint(equalTo: formContainer.leadingAnchor, constant: 14),
            formStack.trailingAnchor.constraint(equalTo: formContainer.trailingAnchor, constant: -14),
        ])

        loginHint.stringValue = "验证通过后，凭据保存在本机。"
        formStack.addArrangedSubview(loginHint)

        FormStyle.apply(to: labelField)
        labelField.placeholderString = "例如：工作账号"
        labelField.setAccessibilityLabel("账户名称")
        labelField.translatesAutoresizingMaskIntoConstraints = false
        labelField.widthAnchor.constraint(equalToConstant: 364).isActive = true
        formStack.addArrangedSubview(formRow("名称", labelField))

        FormStyle.apply(to: identityField)
        identityField.placeholderString = "邮箱 / 用户名（可选）"
        identityField.setAccessibilityLabel("账户标识")
        identityField.translatesAutoresizingMaskIntoConstraints = false
        identityField.widthAnchor.constraint(equalToConstant: 364).isActive = true
        formStack.addArrangedSubview(formRow("账户标识", identityField))

        if provider == "opencode" {
            accountMode.selectedSegment = 0
            accountMode.setAccessibilityLabel("账户额度模式")
            accountMode.target = self
            accountMode.action = #selector(accountModeChanged)
            formStack.addArrangedSubview(formRow("额度模式", accountMode))
        }
        for key in AccountStore.credentialKeys(for: provider) {
            if key == "edition" {
                for (id, name) in ProviderRegistry.traeEditions {
                    editionSelector.addItem(withTitle: name)
                    editionSelector.lastItem?.representedObject = id
                }
                editionSelector.setAccessibilityLabel("Trae 版本")
                formStack.addArrangedSubview(formRow("版本", editionSelector))
                continue
            }
            let field: NSTextField = Self.isSecret(key) ? QuotaSecureTextField() : QuotaTextField()
            FormStyle.apply(to: field)
            field.placeholderString = Self.placeholder(for: key)
            field.setAccessibilityLabel(Self.displayName(for: key))
            field.translatesAutoresizingMaskIntoConstraints = false
            field.widthAnchor.constraint(equalToConstant: 364).isActive = true
            credentialFields[key] = field
            let row = formRow(Self.displayName(for: key), field)
            credentialRows[key] = row
            formStack.addArrangedSubview(row)
        }

        statusLabel.font = .systemFont(ofSize: 12)
        statusLabel.textColor = Theme.secondary
        statusLabel.lineBreakMode = .byTruncatingTail
        statusLabel.setAccessibilityLabel("账户操作状态")
        formStack.addArrangedSubview(statusLabel)

        let save = ThemeButton(title: "保存账户", target: self, action: #selector(saveTapped))
        save.bezelStyle = .rounded
        save.primaryAction = true
        save.font = .systemFont(ofSize: 12, weight: .medium)
        save.keyEquivalent = "\r"

        let cancel = ThemeButton(title: "取消", target: self, action: #selector(cancelTapped))
        cancel.bezelStyle = .rounded

        cancel.keyEquivalent = "\u{1b}"
        let buttons = NSStackView(views: [NSView(), cancel, save])
        for button in [cancel, save] {
            button.widthAnchor.constraint(equalToConstant: button === save ? 108 : 72).isActive = true
            button.heightAnchor.constraint(equalToConstant: 32).isActive = true
        }
        buttons.orientation = .horizontal
        buttons.spacing = 10
        buttons.translatesAutoresizingMaskIntoConstraints = false
        formStack.addArrangedSubview(buttons)
        for row in formStack.arrangedSubviews { row.widthAnchor.constraint(equalTo: formStack.widthAnchor).isActive = true }
    }

    private func formRow(_ title: String, _ control: NSView) -> NSView {
        let titleLabel = label(title, size: 12, color: Theme.secondary)
        titleLabel.setContentHuggingPriority(.required, for: .horizontal)
        titleLabel.widthAnchor.constraint(equalToConstant: 130).isActive = true
        let row = NSStackView(views: [titleLabel, NSView(), control])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 10
        row.translatesAutoresizingMaskIntoConstraints = false
        return row
    }

    // MARK: 列表

    private func reload(revealing accountID: String? = nil) {
        if formContainer.isHidden { accountTitle.stringValue = providerName + " 账户" }
        listStack.isHidden = !formContainer.isHidden
        accounts = store.accounts(for: provider)
        listStack.arrangedSubviews.forEach {
            listStack.removeArrangedSubview($0)
            $0.removeFromSuperview()
        }
        let activeID = store.activeAccountID(for: provider)
        defer { resizeSheet(expanded: !formContainer.isHidden) }
        if provider == "workbuddy" || provider == "opencode" {
            let toggle = AccentSwitch()
            toggle.isOn = service.config.bool("providers.\(provider).autoCookie", default: false)
            toggle.setAccessibilityLabel(providerName + " 自动从 Chrome 读取 Cookie")
            toggle.target = self
            toggle.action = #selector(browserChanged(_:))
            let browser = NSStackView(views: [label("允许从 Chrome 读取登录状态", size: 13), NSView(), toggle])
            browser.toolTip = "首次使用可能需要钥匙串授权"
            browser.alignment = .centerY
            listStack.addArrangedSubview(browser)
            browser.widthAnchor.constraint(equalTo: listStack.widthAnchor).isActive = true
        }
        guard !accounts.isEmpty else {
            let live = service.snapshot?.providers.first { $0.id == provider }
            let connected = live?.isUsable == true && live?.cached != true
            let title = connected ? "正在使用本机登录状态" : "尚未添加账户"
            let detail: String
            switch provider {
            case "claude": detail = "登录 Claude Code 或在这里添加账户。"
            case "codex": detail = "登录 Codex 或导入登录文件。"
            case "deepseek": detail = "添加账户后可查看余额和用量。"
            default: detail = "添加后可在服务列表切换账户。"
            }
            let info = NSStackView(views: [label(title, size: 16, weight: .semibold), label(detail, size: 12, color: Theme.secondary)])
            info.orientation = .vertical
            info.alignment = .leading
            info.spacing = 5
            let icon = NSImageView(image: NSImage(systemSymbolName: connected ? "checkmark.circle" : "person.crop.circle.badge.plus", accessibilityDescription: nil)!.withSymbolConfiguration(.init(pointSize: 29, weight: .regular))!)
            icon.contentTintColor = Theme.accent
            let state = NSStackView(views: [icon, info, NSView()])
            state.spacing = 16
            state.alignment = .centerY
            state.edgeInsets = NSEdgeInsets(top: 21, left: 20, bottom: 21, right: 20)
            state.wantsLayer = true
            state.layer?.backgroundColor = Theme.surface.resolvedCGColor()
            state.layer?.cornerRadius = Theme.cardRadius
            listStack.addArrangedSubview(state)
            state.widthAnchor.constraint(equalTo: listStack.widthAnchor).isActive = true
            return
        }
        let pageSize = 4
        let pageCount = (accounts.count + pageSize - 1) / pageSize
        if let accountID, let index = accounts.firstIndex(where: { $0.id == accountID }) {
            accountPage = index / pageSize
        }
        accountPage = min(max(0, accountPage), pageCount - 1)
        for account in accounts.dropFirst(accountPage * pageSize).prefix(pageSize) {
            let card = accountCard(account, activeID: activeID)
            listStack.addArrangedSubview(card)
            card.widthAnchor.constraint(equalTo: listStack.widthAnchor).isActive = true
        }
        if pageCount > 1 {
            let prev = ThemeButton(title: "上一页", target: self, action: #selector(turnAccountPage(_:)))
            let next = ThemeButton(title: "下一页", target: self, action: #selector(turnAccountPage(_:)))
            prev.tag = -1
            next.tag = 1
            prev.isEnabled = accountPage > 0
            next.isEnabled = accountPage + 1 < pageCount
            listStack.addArrangedSubview(NSStackView(views: [prev, label("\(accountPage + 1) / \(pageCount)", size: 12), next]))
        }
    }

    @objc private func browserChanged(_ toggle: AccentSwitch) {
        do {
            try service.config.withRollback {
                service.config.set("providers.\(provider).autoCookie", toggle.isOn)
                try service.config.save()
            }
            setStatus(toggle.isOn ? "已允许浏览器授权" : "已关闭浏览器授权", error: false)
            service.refresh(only: provider)
        } catch {
            toggle.isOn.toggle()
            setStatus("未能保存授权设置", error: true)
        }
    }

    @objc private func turnAccountPage(_ sender: NSButton) {
        accountPage += sender.tag
        reload()
        QuotaMotion.page(listStack, forward: sender.tag > 0)
    }

    private func accountCard(_ account: ProviderAccount, activeID: String?) -> NSView {
        let card = ThemedSurfaceView()
        card.wantsLayer = true
        card.surfaceColor = Theme.surface
        card.surfaceBorderColor = Theme.separator
        card.surfaceBorderWidth = 1
        card.layer?.cornerRadius = Theme.cardRadius
        card.layer?.cornerCurve = .continuous
        card.translatesAutoresizingMaskIntoConstraints = false

        let title = label(account.label, size: 13, weight: .semibold)
        title.toolTip = account.label
        title.lineBreakMode = .byTruncatingMiddle
        title.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        title.widthAnchor.constraint(lessThanOrEqualToConstant: 320).isActive = true
        var details: [String] = []
        if let identity = account.account, !identity.isEmpty { details.append(identity) }
        if account.isLegacy { details.append("在“登录与接入”中更新") }
        let subtitle = label(details.joined(separator: " · "), size: 12, color: Theme.tertiary)
        subtitle.lineBreakMode = .byTruncatingMiddle

        subtitle.widthAnchor.constraint(lessThanOrEqualToConstant: 320).isActive = true
        let info = NSStackView(views: details.isEmpty ? [title] : [title, subtitle])
        info.orientation = .vertical
        info.alignment = .leading
        info.spacing = 2

        let spacer = NSView()
        spacer.setContentHuggingPriority(NSLayoutConstraint.Priority(1), for: .horizontal)

        var trailing: [NSView] = []
        if account.isLegacy {
            trailing.append(label("当前", size: 10, weight: .semibold, color: Theme.success))
        } else {
            if activeID == account.id {
                trailing.append(label("当前", size: 10, weight: .semibold, color: Theme.success))
            } else {
                let activate = ClosureButton(title: "设为当前") { [weak self] in self?.activate(account) }
                activate.font = .systemFont(ofSize: 11, weight: .medium)
                activate.contentTintColor = Theme.accent
                trailing.append(activate)
            }
            let edit = ClosureButton(title: "编辑") { [weak self] in self?.beginForm(editing: account) }
            edit.font = .systemFont(ofSize: 11, weight: .medium)
            edit.contentTintColor = Theme.accent
            trailing.append(edit)

            let delete = ClosureButton(title: "删除") { [weak self] in self?.requestDelete(account) }
            delete.font = .systemFont(ofSize: 11, weight: .medium)
            delete.contentTintColor = Theme.danger
            trailing.append(delete)
        }

        let row = NSStackView(views: [info, spacer] + trailing)
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 10
        row.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(row)
        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: card.topAnchor, constant: 12),
            row.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -12),
            row.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 14),
            row.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -14),
        ])
        return card
    }

    // MARK: 表单

    @objc private func accountModeChanged() {
        let go = accountMode.selectedSegment == 0
        credentialRows["apiKey"]?.isHidden = !go
        credentialRows["cookie"]?.isHidden = go
        credentialRows["workspaceId"]?.isHidden = go
        formRevision = UUID()
        statusLabel.stringValue = ""
        if !formContainer.isHidden {
            resizeSheet(expanded: true)
            if let active = credentialRows[go ? "apiKey" : "cookie"] { QuotaMotion.page(active, forward: !go) }
        }
    }

    private func beginForm(editing account: ProviderAccount?) {
        formRevision = UUID()
        editingAccount = account
        if !showingForm { buildForm(); showingForm = true }
        accountTitle.stringValue = (account == nil ? "添加 " : "编辑 ") + providerName + " 账户"
        if provider == "opencode" {
            accountMode.selectedSegment = AccountStore.mode(for: account?.credentials ?? [:], fallback: account?.credentials["mode"] ?? "go") == "go" ? 0 : 1
            accountModeChanged()
        }
        if provider == "trae" {
            let edition = account?.credentials["edition"] ?? service.config.string("providers.trae.edition", default: "cn")
            editionSelector.selectItem(at: editionSelector.itemArray.firstIndex { $0.representedObject as? String == edition } ?? 0)
        }
        labelField.stringValue = account?.label ?? ""
        identityField.stringValue = account?.account ?? ""
        for (key, field) in credentialFields {
            field.stringValue = account?.credentials[key] ?? ""
        }
        statusLabel.stringValue = ""
        formFooter?.isHidden = true
        listStack.isHidden = true
        formContainer.isHidden = false
        contentStack.layoutSubtreeIfNeeded()
        resizeSheet(expanded: true)
        window?.makeFirstResponder(labelField)
        QuotaMotion.page(formContainer, forward: true)
    }

    private func resizeSheet(expanded: Bool) {
        guard let window else { return }
        let available = window.screen?.visibleFrame.height ?? 720
        let contentHeight = contentStack.fittingSize.height + (expanded ? 86 : 126)
        let target = window.frameRect(forContentRect: NSRect(x: 0, y: 0, width: 600, height: contentHeight))
        let height = min(available, target.height)
        var frame = window.frame
        let delta = height - frame.height
        frame.size.height = height
        frame.origin.y -= delta
        window.setFrame(frame, display: true, animate: window.isVisible && !QuotaMotion.reducesMotion)
        contentStack.layoutSubtreeIfNeeded()
    }

    private func cancelForm() {
        accountTitle.stringValue = providerName + " 账户"
        for field in credentialFields.values { field.stringValue = "" }
        formRevision = UUID()
        listStack.isHidden = false
        editingAccount = nil
        formFooter?.isHidden = false
        formContainer.isHidden = true
        statusLabel.stringValue = ""
        footerStatusLabel.stringValue = ""
        resizeSheet(expanded: false)
        QuotaMotion.page(listStack, forward: false)
    }

    @objc private func addTapped() {
        beginForm(editing: nil)
    }

    @objc private func cancelTapped() {
        cancelForm()
    }

    @objc private func saveTapped() {
        let labelText = labelField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !labelText.isEmpty else {
            setStatus("请填写账户名称", error: true)
            return
        }
        let identity = identityField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        var credentials: [String: String] = [:]
        for (key, field) in credentialFields {
            if credentialRows[key]?.isHidden == true { continue }
            let value = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if !value.isEmpty { credentials[key] = value }
        }

        if provider == "opencode" {
            let go = accountMode.selectedSegment == 0
            guard credentials[go ? "apiKey" : "cookie"]?.isEmpty == false else {
                setStatus(go ? "请填写 Go API Key" : "请填写 Zen Cookie", error: true)
                return
            }
            credentials["mode"] = go ? "go" : "zen"
        } else if provider == "trae" {
            credentials["edition"] = editionSelector.selectedItem?.representedObject as? String
        }
        do { try AccountStore.validate(credentials, for: provider) }
        catch { setStatus(error.localizedDescription, error: true); return }

        let draft = credentialFields.mapValues(\.stringValue)
        let id = UUID()
        formRevision = id
        let selection = service.config.string("providers.\(provider).selectionRevision")
        let accountRevision = service.config.string("providers.\(provider).quotaRevision")
        var candidate = service.config.dictionary("providers." + provider) ?? [:]
        for key in AccountStore.credentialKeys(for: provider) { candidate.removeValue(forKey: key) }
        for (key, value) in credentials { candidate[key] = value }
        candidate["enabled"] = true
        setStatus("正在验证…", error: false)
        service.verify(provider: provider, candidate: candidate) { [weak self] result in
            guard let self, self.formRevision == id else { return }
            guard (self.provider != "trae" || self.editionSelector.selectedItem?.representedObject as? String == credentials["edition"]), self.credentialFields.mapValues(\.stringValue) == draft,
                  self.labelField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) == labelText,
                  self.identityField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) == identity,
                  self.service.config.string("providers.\(self.provider).selectionRevision") == selection,
                  self.service.config.string("providers.\(self.provider).quotaRevision") == accountRevision else {
                self.setStatus("输入或当前账户已变更，请重新验证", error: true)
                return
            }
            guard case .success(let status) = result, status.isUsable else {
                self.setStatus("验证失败，原账户已保留", error: true)
                return
            }
            self.commitAccount(labelText, identity: identity, credentials: credentials)
        }
    }

    private func commitAccount(_ labelText: String, identity: String, credentials: [String: String]) {
        do {
            let savedID: String
            if var account = editingAccount {
                savedID = account.id
                account.label = labelText
                account.account = identity.isEmpty ? nil : identity
                // Preserve existing inactive credentials, never the hidden draft.
                let inactive = account.credentials.filter { credentialRows[$0.key]?.isHidden == true }
                account.credentials = credentials.merging(inactive) { current, _ in current }
                try store.updateAccount(account, for: provider)
            } else {
                savedID = try store.addAccount(for: provider, label: labelText, account: identity.isEmpty ? nil : identity, credentials: credentials).id
            }
            formRevision = UUID()
            editingAccount = nil
            for field in credentialFields.values { field.stringValue = "" }
            formFooter?.isHidden = false
            formContainer.isHidden = true
            reload(revealing: savedID)
            setStatus("已保存", error: false)
            QuotaMotion.page(listStack, forward: false)
            onChanged()
        } catch {
            setStatus("保存失败：\(error.localizedDescription)", error: true)
        }
    }

    private func activate(_ account: ProviderAccount) {
        do {
            _ = try store.activate(account.id, for: provider)
            setStatus("已切换为「\(account.label)」", error: false)
            reload()
            onChanged()
        } catch {
            setStatus("切换失败：\(error.localizedDescription)", error: true)
        }
    }

    private func requestDelete(_ account: ProviderAccount) {
        let alert = NSAlert()
        alert.messageText = "删除账户「\(account.label)」？"
        alert.informativeText = "会从本地配置中移除该账户及保存的凭据，无法撤销。"
        alert.alertStyle = .warning
        alert.addButton(withTitle: "取消").keyEquivalent = "\r"
        alert.addButton(withTitle: "删除").hasDestructiveAction = true
        guard alert.runModal() == .alertSecondButtonReturn else { return }
        do {
            try store.removeAccount(withID: account.id, for: provider)
            if editingAccount?.id == account.id {
                cancelForm()
            }
            reload()
            setStatus("已删除「\(account.label)」", error: false)
            onChanged()
        } catch {
            setStatus("删除失败：\(error.localizedDescription)", error: true)
        }
    }

    @objc private func setupTapped() {
        guard let window, let parent = window.sheetParent else { return }
        parent.endSheet(window, returnCode: .OK)
    }

    @objc private func doneTapped() {
        guard let window else { return }
        if let parent = window.sheetParent {
            parent.endSheet(window, returnCode: .cancel)
        } else {
            close()
        }
    }

    private func setStatus(_ text: String, error: Bool) {
        statusLabel.stringValue = text
        statusLabel.textColor = error ? Theme.danger : Theme.success
        footerStatusLabel.stringValue = text
        footerStatusLabel.textColor = error ? Theme.danger : Theme.success
    }



    // MARK: 文案

    private static func displayName(for key: String) -> String {
        switch key {
        case "apiKey": return "API Key"
        case "cookie": return "Console Cookie"
        case "workspaceId": return "Workspace ID"
        case "token": return "Access Token"
        case "uid": return "UID"
        case "edition": return "版本（cn/solo/sg/solo-sg）"
        case "authPath": return "auth.json 路径"
        case "codexHome": return "CODEX_HOME"
        default: return key
        }
    }

    private static func isSecret(_ key: String) -> Bool {
        ["apiKey", "cookie", "token"].contains(key)
    }

    private static func placeholder(for key: String) -> String {
        switch key {
        case "apiKey": return "sk-..."
        case "cookie": return "__Host-console_session（登录后自动写入）"
        case "workspaceId": return "wrk_...（可选，留空自动获取）"
        case "token": return "eyJ... 或 Bearer eyJ..."
        case "uid": return "可选，留空自动识别"
        case "edition": return "cn / solo / sg / solo-sg"
        case "authPath": return "~/.codex/auth.json（留空使用默认）"
        case "codexHome": return "~/.codex（留空使用默认）"
        default: return ""
        }
    }
}

private final class FlippedStackView: NSStackView {
    override var isFlipped: Bool { true }
}


func makePaperPanel(cornerRadius: CGFloat) -> NSView {
    let view = ThemedSurfaceView()
    view.wantsLayer = true
    view.surfaceColor = Theme.surfaceAlt
    view.surfaceBorderColor = Theme.separator
    view.surfaceBorderWidth = 1
    view.layer?.cornerRadius = cornerRadius
    view.layer?.cornerCurve = .continuous
    return view
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}
