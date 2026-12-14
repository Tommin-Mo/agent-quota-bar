import AppKit

enum DesignTheme: String, CaseIterable {
    case original, ink, glass, claude // Keep the saved keys, including "claude" for 赤陶.

    var title: String {
        switch self {
        case .original: return "墨绿"
        case .ink: return "水墨账簿"
        case .glass: return "靛蓝双环"
        case .claude: return "赤陶"
        }
    }

    init(setting: String) { self = Self(rawValue: setting) ?? .original }
}

enum Theme {
    static var design = DesignTheme.original

    private static func wenKaiFont(size: CGFloat, bold: Bool = false, mono: Bool = false) -> NSFont? {
        let names = mono
            ? (bold ? ["LXGWWenKaiMono-Bold", "LXGWWenKaiMono-Regular"]
                    : ["LXGWWenKaiMono-Regular", "LXGWWenKaiMono-Light"])
            : (bold ? ["LXGWWenKai-Bold", "LXGWWenKai-Regular"]
                    : ["LXGWWenKai-Regular", "LXGWWenKai-Light"])
        for name in names {
            if let font = NSFont(name: name, size: size) { return font }
        }
        return nil
    }

    static var cardRadius: CGFloat {
        switch design {
        case .original: return 10
        case .ink: return 6
        case .glass: return 16
        case .claude: return 12
        }
    }

    static func headingFont(size: CGFloat, weight: NSFont.Weight) -> NSFont {
        headingFont(for: design, size: size, weight: weight)
    }

    static func headingFont(for design: DesignTheme, size: CGFloat, weight: NSFont.Weight) -> NSFont {
        switch design {
        case .claude:
            return NSFont(name: "Poppins-SemiBold", size: size) ?? NSFont(name: "Arial-BoldMT", size: size) ?? .systemFont(ofSize: size, weight: weight)
        case .ink:
            return NSFont(name: "Songti SC Bold", size: size) ?? NSFont(name: "STSongti-SC-Bold", size: size) ?? .systemFont(ofSize: size, weight: weight)
        case .glass:
            return .systemFont(ofSize: size, weight: weight)
        case .original:
            return wenKaiFont(size: size, bold: weight == .bold || weight == .semibold)
                ?? .systemFont(ofSize: size, weight: weight)
        }
    }

    static func providerFont(size: CGFloat, weight: NSFont.Weight) -> NSFont {
        if design == .claude { return NSFont(name: "Lora-Medium", size: size) ?? NSFont(name: "Georgia", size: size) ?? .systemFont(ofSize: size, weight: weight) }
        return headingFont(size: size, weight: weight)
    }

    static func bodyFont(size: CGFloat, weight: NSFont.Weight) -> NSFont {
        if design == .claude && size >= 14 && weight == .regular { return providerFont(size: size, weight: weight) }
        return .systemFont(ofSize: size, weight: weight)
    }

    static func metadataFont(size: CGFloat) -> NSFont {
        .systemFont(ofSize: size, weight: .medium)
    }

    static func valueFont(size: CGFloat, weight: NSFont.Weight) -> NSFont {
        .monospacedDigitSystemFont(ofSize: size, weight: weight)
    }

    static var providerNameSize: CGFloat {
        switch design {
        case .claude: return 17
        case .original: return 18
        case .ink: return 16
        case .glass: return 16
        }
    }
    static var metadataSize: CGFloat { design == .claude ? 12 : (design == .glass ? 11.5 : 11) }
    static var subtitleSize: CGFloat { design == .claude ? 11.5 : 11 }
    static var valueSize: CGFloat { design == .claude ? 26 : 22 }

    /// 显式外观优先于 effectiveAppearance。
    /// 切换外观后 effectiveAppearance 可能晚一个 runloop 才更新，旧代码会在同一帧里
    /// 用深色文字配浅色背景（或反过来）。
    static var currentAppearance: NSAppearance {
        NSApp.appearance ?? NSApp.effectiveAppearance
    }

    /// 判断指定外观是否为深色；绘制菜单栏图标时传当前绘制外观。
    static func isDark(_ appearance: NSAppearance? = nil) -> Bool {
        let target = appearance ?? currentAppearance
        return target.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }

    static func hex(_ value: UInt32) -> NSColor {
        NSColor(
            srgbRed: CGFloat((value >> 16) & 0xFF) / 255,
            green: CGFloat((value >> 8) & 0xFF) / 255,
            blue: CGFloat(value & 0xFF) / 255,
            alpha: 1
        )
    }

    static func dynamic(_ light: NSColor, _ dark: NSColor) -> NSColor {
        NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
        }
    }

    private static func role(_ original: (UInt32, UInt32), _ glass: (UInt32, UInt32), _ claude: (UInt32, UInt32), _ ink: (UInt32, UInt32)? = nil) -> NSColor {
        NSColor(name: nil) { appearance in
            let pair: (UInt32, UInt32)
            switch design {
            case .original: pair = original
            case .ink: pair = ink ?? original
            case .glass: pair = glass
            case .claude: pair = claude
            }
            return hex(isDark(appearance) ? pair.1 : pair.0)
        }
    }

    static func refreshViews(_ node: NSView) {
        (node as? ThemedSurfaceView)?.updateDesignLayout()
        (node as? ThemedSurfaceView)?.applySurface()
        (node as? ProviderMarkView)?.refreshInk()
        (node as? GlidePopUpButton)?.applyColors()
        (node as? SettingsPopUpButton)?.refreshDesign()
        if let periods = node as? PeriodSegments {
            periods.selectedSegmentBezelColor = segmentTint
            periods.needsLayout = true
        }
        if let label = node as? ThemedLabel { label.applyRole(label.roleColor) }
        if let label = node as? ThemedWrappingLabel { label.textColor = label.roleColor.resolvedForAppearance() }
        if let toggle = node as? AccentSwitch { toggle.needsLayout = true }
        node.needsDisplay = true
        node.subviews.forEach(refreshViews)
    }

    static var segmentTint: NSColor? { design == .glass ? nil : forest.resolvedForAppearance() }

    static let background = role((0xFBFDFC, 0x0E2923), (0xF5F6F9, 0x18191D), (0xFAF9F5, 0x201E1B), (0xF8F7F0, 0x13232A))
    static let sidebar = role((0xE2EBE0, 0x172A24), (0xDEE8F3, 0x252D38), (0xF0EFEA, 0x242421))
    static let surface = role((0xFFFFFF, 0x1D2823), (0xFFFFFF, 0x24252A), (0xFFFEFA, 0x302C27), (0xFFFEF7, 0x21363F))
    static let surfaceAlt = role((0xF9F9F5, 0x243029), (0xF3F6FB, 0x272F3C), (0xF6F4EB, 0x312F2A))
    static let text = role((0x152F2C, 0xEFF8EF), (0x1D2029, 0xF5F5F7), (0x27231E, 0xFAF6EC), (0x1D3632, 0xF1EBD9))
    static let secondary = role((0x586D68, 0xAFC6B9), (0x5C606C, 0xB7BAC4), (0x70675F, 0xC5BBAE), (0x50655B, 0xB1C7C5))
    static let tertiary = role((0x596B67, 0x93A3B1), (0x566778, 0xA3B3C6), (0x686357, 0xB7B2A7))
    static let separator = role((0xE3EDEA, 0x25423A), (0xDFE1E8, 0x38393F), (0xE2DDD4, 0x423E38), (0xD6DED4, 0x30464C))
    static let hover = role((0xE8EEE6, 0x28372E), (0xE2EAF4, 0x2F3C50), (0xF0EBE1, 0x39342E))
    static let accent = role((0x0B6B5E, 0x9AD9B1), (0x5353C7, 0xADAEFF), (0x9B4932, 0xE9A185), (0x20634F, 0xAAD5CB))
    static let accentSoft = role((0xDDF1ED, 0x103029), (0xDCEBFF, 0x203B60), (0xF6E6DC, 0x442F26))
    static let forest = role((0x0B6B5E, 0x0B6B5E), (0x234D73, 0x294C6E), (0x85432F, 0x693B2D))
    static let mint = role((0xD6F0EB, 0xD6F0EB), (0xE2F1FF, 0xE2F1FF), (0xFCEBDD, 0xFCEBDD))
    static let heatIdle = role((0xF0F0E9, 0x28332F), (0xECF0F5, 0x2C343F), (0xEFEDE5, 0x302F2B))
    static let heatLight = role((0xCCE7E2, 0x244A43), (0xD1E6FC, 0x304867), (0xF5D9C8, 0x563E32))
    static let heatMedium = role((0x87BDB4, 0x347562), (0x9FC3EC, 0x446183), (0xE9AE90, 0x785741))
    static let heatHigh = role((0x0B6B5E, 0x78BDAA), (0x5353C7, 0xADAEFF), (0x9B4932, 0xE9A185), (0x20634F, 0xAAD5CB))
    static let ornament = role((0xAC4935, 0xEF836E), (0x5353C7, 0xADAEFF), (0xD97757, 0xD97757))
    static let quotaHealthy = accent
    static let quotaWarning = role((0xB45309, 0xF5B544), (0x995300, 0xF7BD69), (0x8E5D12, 0xEBC278))
    static let quotaDanger = role((0xB82F37, 0xF87171), (0xBA2548, 0xFF8DA0), (0x9D2935, 0xF09091))
    static let success = accent
    static let warning = quotaWarning
    static let danger = quotaDanger
    static let tile = dynamic(hex(0x152029), hex(0x111A21))
}


/// 记录“语义色角色”的视图：外观变化时重新解析 CALayer 颜色。
/// CALayer 的 backgroundColor / borderColor 是静态 CGColor，一旦写入就不会跟随外观。
class ThemedSurfaceView: NSView {
    var isWindowCanvas = false
    var designLayout: ((DesignTheme) -> Void)? {
        didSet { lastDesign = nil; updateDesignLayout() }
    }
    private var lastDesign: DesignTheme?

    func updateDesignLayout() {
        guard let designLayout, lastDesign != Theme.design else { return }
        lastDesign = Theme.design
        designLayout(Theme.design)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if isWindowCanvas {
            if let window, window.styleMask.contains(.titled) {
                // Keep the window backing stable; the content draws the opaque themes.
                window.isOpaque = false
                window.backgroundColor = .clear
            }
            applySurface()
        }
    }

    var isNavigationSurface = false
    private var materialView: NSView?

    func updateMaterial(reduceTransparency: Bool, increaseContrast: Bool) {
        guard isNavigationSurface else { return }
        let needsMaterial = Theme.design == .glass && !reduceTransparency && !increaseContrast
        guard needsMaterial != (materialView != nil) else { return }
        guard needsMaterial else {
            materialView?.removeFromSuperview()
            materialView = nil
            return
        }
        let material: NSView
        if #available(macOS 26, *) {
            let glass = NSGlassEffectView(frame: bounds)
            glass.style = .regular
            glass.cornerRadius = layer?.cornerRadius ?? 0
            material = glass
        } else {
            let blur = NSVisualEffectView(frame: bounds)
            blur.material = .sidebar
            blur.blendingMode = .withinWindow
            blur.wantsLayer = true
            blur.layer?.cornerRadius = layer?.cornerRadius ?? 0
            blur.layer?.masksToBounds = true
            material = blur
        }
        material.autoresizingMask = [.width, .height]
        material.setAccessibilityElement(false)
        addSubview(material, positioned: .below, relativeTo: nil)
        materialView = material
    }

    var surfaceColor: NSColor? {
        didSet { applySurface() }
    }
    var surfaceBorderColor: NSColor? {
        didSet { applySurface() }
    }
    var surfaceBorderWidth: CGFloat = 0 {
        didSet { applySurface() }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applySurface()
    }

    func applySurface() {
        guard wantsLayer else { return }
        let workspace = NSWorkspace.shared
        if isNavigationSurface {
            updateMaterial(reduceTransparency: workspace.accessibilityDisplayShouldReduceTransparency,
                           increaseContrast: workspace.accessibilityDisplayShouldIncreaseContrast)
        }
        // 显式外观优先（NSApp.appearance），避免 effectiveAppearance 晚一拍。
        let appearance = Theme.currentAppearance
        if let surfaceColor {
            layer?.backgroundColor = (materialView != nil ? NSColor.clear : surfaceColor).resolvedForAppearance(appearance).cgColor
        }
        if let surfaceBorderColor {
            layer?.borderColor = surfaceBorderColor.resolvedForAppearance(appearance).cgColor
            layer?.borderWidth = surfaceBorderWidth
        }
    }
}

extension NSColor {
    /// 在 app 当前外观下解析动态色，再转 CGColor；避免重建 UI 时拿到旧外观的颜色。
    func resolvedCGColor() -> CGColor {
        var resolved = cgColor
        Theme.currentAppearance.performAsCurrentDrawingAppearance {
            resolved = cgColor
        }
        return resolved
    }

    /// 把动态色固定成指定外观下的具体颜色，避免 NSTextField 缓存了错误外观的颜色。
    func resolvedForAppearance(_ appearance: NSAppearance? = nil) -> NSColor {
        let target = appearance ?? Theme.currentAppearance
        var color = cgColor
        target.performAsCurrentDrawingAppearance {
            color = cgColor
        }
        return NSColor(cgColor: color) ?? self
    }
}
