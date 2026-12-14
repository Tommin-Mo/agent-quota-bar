import AppKit

/// Scrub Field：阈值用“拖动数字 + 点击输入”，不再用系统滑块。
/// 原生 AppKit 实现，只借 ReactBits Scrub Field 的交互，不嵌入 Web。
final class ScrubValueField: NSView, NSTextFieldDelegate {
    var minValue: Double = 1
    var maxValue: Double = 99
    var step: Double = 1
    var suffix: String = "%"
    var onChange: ((Double) -> Void)?
    var onInvalidInput: (() -> Void)?

    var value: Double = 45 {
        didSet {
            value = min(maxValue, max(minValue, value))
            needsDisplay = true
            setAccessibilityValue(NSNumber(value: value))
            setAccessibilityValueDescription(displayNumber + suffix)
        }
    }

    private var startX: CGFloat = 0
    private var startValue: Double = 0
    private var moved = false
    private var editor: NSTextField?
    private var displayNumber: String { value == value.rounded() ? String(Int(value)) : String(value) }

    override var intrinsicContentSize: NSSize { NSSize(width: 88, height: 28) }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        translatesAutoresizingMaskIntoConstraints = false
        wantsLayer = true
        layer?.cornerRadius = 7
        setAccessibilityElement(true)
        setAccessibilityRole(.slider)
        setAccessibilityValue(NSNumber(value: value))
        setAccessibilityValueDescription(displayNumber + suffix)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        let bg = Theme.surfaceAlt.resolvedForAppearance()
        let focused = editor != nil || window?.firstResponder === self
        let border = (focused ? Theme.accent : Theme.separator).resolvedForAppearance()
        bg.setFill()
        NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 7, yRadius: 7).fill()
        border.setStroke()
        let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 7, yRadius: 7)
        path.lineWidth = focused ? 2 : 1
        path.stroke()

        guard editor == nil else { return }
        let text = displayNumber + suffix
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 13, weight: .semibold),
            .foregroundColor: Theme.text.resolvedForAppearance(),
        ]
        let size = (text as NSString).size(withAttributes: attrs)
        (text as NSString).draw(
            at: NSPoint(x: bounds.midX - size.width / 2, y: bounds.midY - size.height / 2),
            withAttributes: attrs
        )
    }

    override var acceptsFirstResponder: Bool { true }
    override func becomeFirstResponder() -> Bool { needsDisplay = true; return super.becomeFirstResponder() }
    override func resignFirstResponder() -> Bool { needsDisplay = true; return super.resignFirstResponder() }

    override func accessibilityPerformIncrement() -> Bool { value += step; onChange?(value); return true }
    override func accessibilityPerformDecrement() -> Bool { value -= step; onChange?(value); return true }
    override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 123, 125: _ = accessibilityPerformDecrement()
        case 124, 126: _ = accessibilityPerformIncrement()
        case 36, 49: beginEditing()
        default: super.keyDown(with: event)
        }
    }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: .resizeLeftRight)
    }

    override var mouseDownCanMoveWindow: Bool { false }

    override func mouseDown(with event: NSEvent) {
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        startX = event.locationInWindow.x
        startValue = value
        moved = false
        window?.makeFirstResponder(self)
    }

    override func mouseDragged(with event: NSEvent) {
        let dx = event.locationInWindow.x - startX
        guard abs(dx) > 2 else { return }
        moved = true
        let units = Double(dx / 6)
        let newValue = (startValue + units * step).rounded()
        if newValue != value {
            value = newValue
            onChange?(value)
        }
    }

    override func mouseUp(with event: NSEvent) {
        if !moved { beginEditing() }
    }

    private func beginEditing() {
        guard editor == nil else { return }
        let field = NSTextField(frame: bounds.insetBy(dx: 4, dy: 3))
        field.stringValue = displayNumber
        field.setAccessibilityLabel(accessibilityLabel())
        field.font = .monospacedDigitSystemFont(ofSize: 13, weight: .semibold)
        field.alignment = .center
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.delegate = self
        field.target = self
        field.action = #selector(commitEditor)
        addSubview(field)
        editor = field
        needsDisplay = true
        window?.makeFirstResponder(field)
        field.currentEditor()?.selectAll(nil)
    }

    @objc private func commitEditor() {
        guard let editor else { return }
        let parsed = Double(editor.stringValue)
        self.editor = nil
        editor.removeFromSuperview()
        needsDisplay = true
        guard let parsed, parsed.isFinite, (minValue...maxValue).contains(parsed) else { onInvalidInput?(); return }
        value = parsed
        onChange?(value)
    }

    func controlTextDidEndEditing(_ obj: Notification) {
        commitEditor()
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        guard let field = editor, let window else { return false }
        switch commandSelector {
        case #selector(NSResponder.cancelOperation(_:)):
            editor = nil
            window.makeFirstResponder(self)
            field.removeFromSuperview()
            needsDisplay = true
        case #selector(NSResponder.insertNewline(_:)):
            commitEditor()
            window.makeFirstResponder(self)
        case #selector(NSResponder.insertTab(_:)):
            commitEditor()
            window.selectKeyView(following: self)
        case #selector(NSResponder.insertBacktab(_:)):
            commitEditor()
            window.selectKeyView(preceding: self)
        default: return false
        }
        return true
    }
}

/// Keep AppKit tracking and keyboard input. A cell's knobRect can still
/// refer to another layout, so draw only in this slider's current bounds.
final class ThemeSlider: NSSlider {
    override func draw(_ dirtyRect: NSRect) {
        let radius = min(9, bounds.height / 2, bounds.width / 2)
        guard radius >= 3 else { return }
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSBezierPath(rect: bounds).addClip()
        let range = maxValue - minValue
        let value = range > 0 ? (doubleValue - minValue) / range : 0
        let progress = CGFloat(value.isFinite ? min(1, max(0, value)) : 0)
        let rtl = userInterfaceLayoutDirection == .rightToLeft
        let x = bounds.minX + radius + (bounds.width - radius * 2) * (rtl ? 1 - progress : progress)
        let track = NSRect(x: bounds.minX + 3, y: bounds.midY - 3, width: max(0, bounds.width - 6), height: 6)
        let alpha: CGFloat = isEnabled ? 1 : 0.40
        Theme.accent.withAlphaComponent(alpha * 0.20).setFill()
        NSBezierPath(roundedRect: track, xRadius: 3, yRadius: 3).fill()
        Theme.accent.withAlphaComponent(alpha).setFill()
        let filled = NSRect(x: rtl ? x : track.minX, y: track.minY, width: max(0, rtl ? track.maxX - x : x - track.minX), height: 6)
        NSBezierPath(roundedRect: filled, xRadius: 3, yRadius: 3).fill()
        let thumb = NSRect(x: x - radius, y: bounds.midY - radius, width: radius * 2, height: radius * 2)
        NSBezierPath(ovalIn: thumb).fill()
        Theme.surface.setFill()
        let inset = min(radius, isHighlighted ? 5 : 3)
        NSBezierPath(ovalIn: thumb.insetBy(dx: inset, dy: inset)).fill()
    }
}

class ThemeButton: NSButton {
    // Custom bezels fill our bounds, without the system button's shadow margins.
    override var alignmentRectInsets: NSEdgeInsets { isBordered ? NSEdgeInsets() : super.alignmentRectInsets }

    override func mouseDown(with event: NSEvent) {
        if isEnabled { QuotaMotion.pulse(self) }
        super.mouseDown(with: event)
    }

    var primaryAction = false
    override func draw(_ dirtyRect: NSRect) {
        guard isBordered else { super.draw(dirtyRect); return }
        let strong = primaryAction != isHighlighted
        let alpha: CGFloat = isEnabled ? 1 : 0.48
        (strong ? Theme.accent : Theme.accentSoft).withAlphaComponent(alpha).setFill()
        NSBezierPath(roundedRect: bounds.insetBy(dx: 1, dy: 1), xRadius: 7, yRadius: 7).fill()
        let contrast: NSColor = Theme.isDark(effectiveAppearance) ? Theme.background : .white
        let ink = (strong ? contrast : Theme.accent).withAlphaComponent(alpha)
        if imagePosition == .imageOnly, let image {
            let size = image.size
            image.tintedTemplate(color: ink).draw(in: NSRect(x: (bounds.width-size.width)/2, y: (bounds.height-size.height)/2, width: size.width, height: size.height),
                from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
        } else {
            let attrs: [NSAttributedString.Key: Any] = [.foregroundColor: ink, .font: font ?? NSFont.systemFont(ofSize: 12, weight: .medium)]
            let size = (title as NSString).size(withAttributes: attrs)
            (title as NSString).draw(at: NSPoint(x: ((bounds.width-size.width)/2).rounded(), y: ((bounds.height-size.height)/2).rounded()), withAttributes: attrs)
        }
    }
}

final class SettingsPopUpButton: NSPopUpButton {
    override var alignmentRectInsets: NSEdgeInsets { NSEdgeInsets() }

    override func mouseDown(with event: NSEvent) {
        let old = indexOfSelectedItem
        super.mouseDown(with: event)
        if old != indexOfSelectedItem { QuotaMotion.settle(self) }
    }

    override func draw(_ dirtyRect: NSRect) {
        let alpha: CGFloat = isEnabled ? 1 : 0.5
        let ink = Theme.accent.withAlphaComponent(alpha)
        Theme.accentSoft.withAlphaComponent(alpha).setFill()
        NSBezierPath(roundedRect: bounds.insetBy(dx: 1, dy: 1), xRadius: 7, yRadius: 7).fill()
        let style = NSMutableParagraphStyle()
        style.lineBreakMode = .byTruncatingTail
        let attrs: [NSAttributedString.Key: Any] = [.font: font ?? NSFont.systemFont(ofSize: 12), .foregroundColor: ink, .paragraphStyle: style]
        let text = (titleOfSelectedItem ?? title) as NSString
        let height = text.size(withAttributes: attrs).height
        text.draw(in: NSRect(x: 10, y: ((bounds.height-height)/2).rounded(), width: max(1, bounds.width-34), height: ceil(height)), withAttributes: attrs)
        let arrow = NSImage(systemSymbolName: "chevron.up.chevron.down", accessibilityDescription: nil)
        arrow?.tintedTemplate(color: ink).draw(in: NSRect(x: bounds.maxX - 19, y: bounds.midY - 7, width: 12, height: 14))
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        refreshDesign()
    }

    func refreshDesign() {
        isBordered = true
        bezelStyle = .texturedRounded
    }
}

final class GlidePopUpButton: NSPopUpButton {
    private let chevron = PassthroughImageView()
    private let border = PopupBorderView()

    override init(frame buttonFrame: NSRect, pullsDown flag: Bool) {
        super.init(frame: buttonFrame, pullsDown: flag)
        style()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        style()
    }

    private func style() {
        // 原生 bezel 先保证可点击区域的边界可见；自定义 chevron 只作为辅助。
        isBordered = true
        bezelStyle = .rounded
        focusRingType = .none
        controlSize = .large
        wantsLayer = true
        font = .systemFont(ofSize: 12, weight: .medium)
        chevron.isHidden = true
        chevron.image = NSImage(systemSymbolName: "chevron.down", accessibilityDescription: nil)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 9, weight: .semibold))
        chevron.contentTintColor = Theme.secondary
        chevron.translatesAutoresizingMaskIntoConstraints = false
        addSubview(chevron)
        border.isHidden = true
        border.translatesAutoresizingMaskIntoConstraints = false
        addSubview(border)
        NSLayoutConstraint.activate([
            chevron.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -9),
            chevron.centerYAnchor.constraint(equalTo: centerYAnchor),
            chevron.widthAnchor.constraint(equalToConstant: 12),
            chevron.heightAnchor.constraint(equalToConstant: 12),
            border.topAnchor.constraint(equalTo: topAnchor),
            border.leadingAnchor.constraint(equalTo: leadingAnchor),
            border.trailingAnchor.constraint(equalTo: trailingAnchor),
            border.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
        applyColors()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyColors()
    }

    func applyColors() {
        layer?.cornerRadius = 7
        layer?.cornerCurve = .continuous
        layer?.backgroundColor = Theme.surface.resolvedForAppearance().cgColor
        layer?.borderWidth = 0
        chevron.contentTintColor = Theme.secondary.resolvedForAppearance()
        chevron.needsDisplay = true
        border.needsDisplay = true
    }
}

final class PopupBorderView: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func draw(_ dirtyRect: NSRect) {
        let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 7, yRadius: 7)
        Theme.separator.withAlphaComponent(0.5).resolvedForAppearance().setStroke()
        path.lineWidth = 1
        path.stroke()
    }
}

final class PassthroughImageView: NSImageView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// Status Mark：环 → 进度弧 → 勾 / 断环。用于权限与连接状态。
final class StatusMarkView: NSView {
    enum State { case idle, authorized, denied, working }

    var state: State = .idle {
        didSet { needsDisplay = true; setAccessibilityValue(accessibilityText) }
    }

    override var intrinsicContentSize: NSSize { NSSize(width: 14, height: 14) }

    init() {
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
        setAccessibilityLabel("状态")
    }

    required init?(coder: NSCoder) { fatalError() }

    var ink: NSColor {
        switch state {
        case .idle: return Theme.tertiary
        case .authorized: return Theme.success
        case .denied: return Theme.warning
        case .working: return Theme.accent
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        let rect = bounds.insetBy(dx: 1, dy: 1)
        ink.resolvedForAppearance().setStroke()
        let ring = NSBezierPath(ovalIn: rect)
        ring.lineWidth = 1.5
        ring.stroke()

        if state == .authorized {
            let check = NSBezierPath()
            check.lineWidth = 1.7
            check.lineCapStyle = .round
            check.move(to: NSPoint(x: rect.minX + 3.2, y: rect.midY))
            check.line(to: NSPoint(x: rect.midX - 0.5, y: rect.minY + 3.2))
            check.line(to: NSPoint(x: rect.maxX - 2.8, y: rect.maxY - 3.8))
            check.stroke()
        } else if state == .denied {
            let x = NSBezierPath()
            x.lineWidth = 1.7
            x.lineCapStyle = .round
            x.move(to: NSPoint(x: rect.minX + 3.7, y: rect.minY + 3.7))
            x.line(to: NSPoint(x: rect.maxX - 3.7, y: rect.maxY - 3.7))
            x.move(to: NSPoint(x: rect.maxX - 3.7, y: rect.minY + 3.7))
            x.line(to: NSPoint(x: rect.minX + 3.7, y: rect.maxY - 3.7))
            x.stroke()
        }
    }

    private var accessibilityText: String {
        switch state {
        case .idle: return "未设置"
        case .authorized: return "已授权"
        case .denied: return "未授权"
        case .working: return "处理中"
        }
    }
}

// MARK: - Glide Select / custom text field

enum FormStyle {
    static let height: CGFloat = 30

    static func apply(to field: NSTextField) {
        field.controlSize = .large
        field.isBezeled = true
        field.bezelStyle = .roundedBezel
        field.drawsBackground = true
        field.focusRingType = .default
        field.font = .systemFont(ofSize: 13)
    }

    static func apply(to scroll: NSScrollView) {
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.scrollerStyle = .overlay
    }
}

final class QuotaTextField: NSTextField {
    override var alignmentRectInsets: NSEdgeInsets { NSEdgeInsets(top: 0, left: 0, bottom: 0, right: 0) }

    override var intrinsicContentSize: NSSize {
        NSSize(width: super.intrinsicContentSize.width, height: FormStyle.height)
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        configureField()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        configureField()
    }

    private func configureField() {
        FormStyle.apply(to: self)
        isEditable = true
        isSelectable = true
    }

    override var mouseDownCanMoveWindow: Bool { false }

    override func mouseDown(with event: NSEvent) {
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        super.mouseDown(with: event)
    }

}


extension NSView {
    /// Keep small custom drawings out of the window's graphics render pass.
    /// Each layer owns only the current bitmap at the display's backing scale.
    func renderBitmap(in preview: CALayer, draw: () -> Void) {
        guard bounds.width > 0, bounds.height > 0 else { return }
        let scale = window?.backingScaleFactor ?? 2
        let width = Int(ceil(bounds.width * scale)), height = Int(ceil(bounds.height * scale))
        guard let raster = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                     bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                     bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
        raster.translateBy(x: 0, y: CGFloat(height))
        raster.scaleBy(x: scale, y: -scale)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: raster, flipped: true)
        effectiveAppearance.performAsCurrentDrawingAppearance { draw() }
        NSGraphicsContext.restoreGraphicsState()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        preview.contentsScale = scale
        preview.frame = bounds
        preview.contents = raster.makeImage()
        CATransaction.commit()
    }
}
