import AppKit
import QuartzCore

/// One motion language for AgentQuotaBar.
///
/// Fast feedback (120 ms), routine state changes (180 ms), spatial/layout
/// transitions (240 ms), exits (100 ms). Movement explains where a thing came
/// from or where it went; opacity is used when no spatial relationship exists.
enum QuotaMotion {
    static let feedback: TimeInterval = 0.12
    static let standard: TimeInterval = 0.18
    static let layout: TimeInterval = 0.24
    static let exit: TimeInterval = 0.10

    /// A confident, natural deceleration; not a bounce and not a linear slide.
    static let enterEase = CAMediaTimingFunction(controlPoints: 0.16, 1, 0.3, 1)
    static let exitEase = CAMediaTimingFunction(controlPoints: 0.4, 0, 1, 1)

    static var reducesMotion: Bool {
        NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    }

    /// Animate only presentation. Model values, hit testing and focus are final
    /// before the next click, even when a transition is interrupted.
    private static func target(_ view: NSView, key: String) -> CALayer? {
        guard !reducesMotion, view.window?.isVisible == true, !view.isHiddenOrHasHiddenAncestor else {
            view.layer?.removeAnimation(forKey: key)
            return nil
        }
        view.wantsLayer = true
        return view.layer
    }

    // Many actions can land inside one AppKit transaction. Start the clock
    // now; a delayed commit must not replay an obsolete motion later.
    private static func play(_ animation: CAAnimation, on layer: CALayer, key: String) {
        let now = layer.convertTime(CACurrentMediaTime(), from: nil)
        animation.beginTime = now
        layer.add(animation, forKey: key)
        // AppKit can defer retiring animations on occluded windows. Expire
        // only the matching presentation, never a newer gesture or its model.
        DispatchQueue.main.asyncAfter(deadline: .now() + animation.duration + 0.02) { [weak layer] in
            guard let layer, layer.animation(forKey: key)?.beginTime == now else { return }
            layer.removeAnimation(forKey: key)
        }
    }

    static func reveal(_ view: NSView, duration: TimeInterval = standard, offset: CGFloat = 0,
                       horizontal: CGFloat = 0, initial: Float = 0.18) {
        let key = "aqb.reveal"
        guard let layer = target(view, key: key) else { return }
        let interrupted = layer.animation(forKey: key) != nil
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = interrupted ? max(initial, layer.presentation()?.opacity ?? initial) : initial
        fade.toValue = layer.opacity
        var tracks: [CAAnimation] = [fade]
        if horizontal != 0 || offset != 0 {
            let slide = CABasicAnimation(keyPath: horizontal != 0 ? "transform.translation.x" : "transform.translation.y")
            slide.fromValue = horizontal != 0 ? horizontal : offset
            slide.toValue = 0
            tracks.append(slide)
        }
        let group = CAAnimationGroup()
        group.animations = tracks
        group.duration = duration
        group.timingFunction = enterEase
        play(group, on: layer, key: key)
    }

    static func page(_ view: NSView, forward: Bool) {
        let delta: CGFloat = forward ? 9 : -9
        reveal(view, offset: 0, horizontal: delta, initial: 0.45)
    }

    /// Reflow siblings from their previous visual position without animating
    /// Auto Layout or delaying a new target frame.
    static func shift(_ view: NSView, by distance: CGFloat, duration: TimeInterval = layout) {
        let key = "aqb.reflow"
        guard abs(distance) > 0.5, let layer = target(view, key: key) else { return }
        let slide = CABasicAnimation(keyPath: "position.y")
        let residual = (layer.presentation()?.position.y ?? layer.position.y) - layer.position.y
        slide.fromValue = layer.position.y + distance + (layer.animation(forKey: key) == nil ? 0 : residual)
        slide.toValue = layer.position.y
        slide.duration = duration
        slide.timingFunction = enterEase
        play(slide, on: layer, key: key)
    }

    static func pulse(_ view: NSView) {
        let key = "aqb.press"
        guard let layer = target(view, key: key) else { return }
        let tap = CAKeyframeAnimation(keyPath: "opacity")
        tap.values = [layer.opacity, layer.opacity * 0.62, layer.opacity]
        tap.keyTimes = [0, 0.28, 1]
        tap.duration = feedback
        play(tap, on: layer, key: key)
    }

    static func background(_ view: NSView, to color: NSColor) {
        guard let layer = view.layer else { return }
        let key = "aqb.tint"
        let old = layer.presentation()?.backgroundColor ?? layer.backgroundColor
        let next = color.resolvedCGColor()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.backgroundColor = next
        CATransaction.commit()
        guard let old, old != next, target(view, key: key) != nil else { return }
        let tint = CABasicAnimation(keyPath: "backgroundColor")
        tint.fromValue = old
        tint.toValue = next
        tint.duration = feedback
        tint.timingFunction = enterEase
        play(tint, on: layer, key: key)
    }

    static func enter(_ window: NSWindow?) {
        guard let content = window?.contentView else { return }
        reveal(content, duration: standard, offset: 5, initial: 0.55)
    }

    /// Animate an unhidden view in. The model stays visible even if the
    /// animation is interrupted or Reduce Motion is enabled.
    static func show(_ view: NSView, offset: CGFloat = 3) {
        view.isHidden = false
        view.alphaValue = 1
        reveal(view, duration: standard, offset: offset)
    }

    /// Animate a value/label-only change without moving layout.
    static func settle(_ view: NSView, duration: TimeInterval = feedback) {
        reveal(view, duration: duration, offset: 2, initial: 0.62)
    }
}

/// A short-lived caption shared by the header icons; it never intercepts a click.
final class HeaderHint: NSView {
    private let text = NSTextField(labelWithString: "")
    private var pending: DispatchWorkItem?
    private var warmUntil: TimeInterval = 0

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 5
        text.font = .systemFont(ofSize: 11, weight: .medium)
        text.alignment = .center
        addSubview(text)
        setAccessibilityElement(false)
        text.setAccessibilityElement(false)
        isHidden = true
    }

    required init?(coder: NSCoder) { fatalError() }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func reset() {
        pending?.cancel()
        pending = nil
        isHidden = true
        warmUntil = 0
    }

    func track(_ button: HeaderIconButton?) {
        pending?.cancel()
        isHidden = true
        guard let button, let root = superview else { return }
        let show = DispatchWorkItem { [weak self, weak button, weak root] in
            guard let self, let button, let root, root.window?.isVisible == true else { return }
            let anchor = button.convert(button.bounds, to: root)
            self.text.stringValue = button.hintText
            self.text.textColor = .labelColor
            root.effectiveAppearance.performAsCurrentDrawingAppearance {
                self.layer?.backgroundColor = NSColor.controlBackgroundColor.cgColor
                self.layer?.borderColor = NSColor.separatorColor.cgColor
            }
            self.layer?.borderWidth = 1
            let width = ceil(self.text.fittingSize.width) + 14
            self.frame = NSRect(x: min(max(4, anchor.midX - width / 2), root.bounds.width - width - 4),
                                y: anchor.minY - 23, width: width, height: 21).integral
            self.text.frame = self.bounds.insetBy(dx: 4, dy: 3)
            self.isHidden = false
            QuotaMotion.reveal(self, duration: QuotaMotion.feedback, offset: 2)
        }
        pending = show
        let warm = ProcessInfo.processInfo.systemUptime <= warmUntil
        DispatchQueue.main.asyncAfter(deadline: .now() + (warm ? 0.04 : 0.45), execute: show)
    }

    override var isHidden: Bool {
        willSet {
            if newValue && !isHidden { warmUntil = ProcessInfo.processInfo.systemUptime + 0.4 }
        }
    }
}

/// The segmented control owns tracking, selection, focus and accessibility in
/// both designs. The paper theme draws its choices on a common writing line.
class ThemeSegments: NSSegmentedControl {
    private var showsKeyboardFocus = false

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        focusRingType = .none
    }

    func showKeyboardFocus() {
        showsKeyboardFocus = true
        needsDisplay = true
    }

    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder()
        if accepted {
            showsKeyboardFocus = NSApp.currentEvent?.type != .leftMouseDown && NSApp.currentEvent?.type != .leftMouseUp
            needsDisplay = true
        }
        return accepted
    }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        if resigned { showsKeyboardFocus = false; needsDisplay = true }
        return resigned
    }

    override func mouseDown(with event: NSEvent) {
        let before = selectedSegment
        super.mouseDown(with: event)
        if selectedSegment != before { QuotaMotion.pulse(self) }
        showsKeyboardFocus = false
        needsDisplay = true
    }

    override func keyDown(with event: NSEvent) {
        showKeyboardFocus()
        super.keyDown(with: event)
    }

    func drawKeyboardFocus() {
        guard showsKeyboardFocus, window?.firstResponder === self, window?.isKeyWindow == true else { return }
        let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 1.5, dy: 1.5), xRadius: 5, yRadius: 5)
        path.lineWidth = 2
        Theme.accent.setStroke()
        path.stroke()
    }

    override func draw(_ dirtyRect: NSRect) {
        defer { drawKeyboardFocus() }
        guard segmentCount > 0 else { return }
        let slot = bounds.width / CGFloat(segmentCount)
        let bottom = isFlipped ? bounds.maxY - 2 : bounds.minY
        Theme.accent.withAlphaComponent(0.09).setFill()
        NSBezierPath(roundedRect: bounds, xRadius: 7, yRadius: 7).fill()
        for index in 0..<segmentCount {
            let visual = userInterfaceLayoutDirection == .rightToLeft ? segmentCount - 1 - index : index
            let x = CGFloat(visual) * slot
            let selected = isSelected(forSegment: index)
            let active = isEnabled && isEnabled(forSegment: index)
            let text = (label(forSegment: index) ?? "") as NSString
            let solid = selected && Theme.design != .claude
            if solid {
                Theme.accent.withAlphaComponent(active ? 1 : 0.4).setFill()
                NSBezierPath(roundedRect: NSRect(x: x + 2, y: 2, width: slot - 4, height: bounds.height - 4), xRadius: 6, yRadius: 6).fill()
            }
            let contrast: NSColor = Theme.isDark(effectiveAppearance) ? Theme.background : .white
            let ink = active ? (solid ? contrast : Theme.accent) : NSColor.disabledControlTextColor
            let style: [NSAttributedString.Key: Any] = [.foregroundColor: ink,
                .font: NSFont.systemFont(ofSize: 13, weight: selected ? .semibold : .regular)]
            let size = text.size(withAttributes: style)
            text.draw(at: NSPoint(x: x + (slot - size.width) / 2, y: bounds.midY - size.height / 2), withAttributes: style)
            if selected && !solid {
                ink.setFill()
                NSBezierPath(rect: NSRect(x: x + 4, y: bottom, width: slot - 8, height: 2)).fill()
            }
        }
    }
}

/// Keeps native selection, hit testing, keyboard navigation and accessibility.
final class PeriodSegments: ThemeSegments {
    private let selectionLine = CALayer()
    private var displayedSegment = -1

    override func layout() {
        super.layout()
        selectionLine.isHidden = Theme.design == .claude
        if selectionLine.superlayer == nil {
            wantsLayer = true
            layer?.addSublayer(selectionLine)
        }
        positionLine(animated: false)
    }

    func moveSelection() { positionLine(animated: true) }

    private func positionLine(animated: Bool) {
        guard selectedSegment >= 0, segmentCount > 0, bounds.width > 0 else { return }
        let slot = bounds.width / CGFloat(segmentCount)
        let visual = userInterfaceLayoutDirection == .rightToLeft ? segmentCount - 1 - selectedSegment : selectedSegment
        let center = slot * (CGFloat(visual) + 0.5)
        let old = selectionLine.presentation()?.position.x ?? selectionLine.position.x
        let shouldSlide = animated && displayedSegment >= 0 && selectedSegment != displayedSegment
        displayedSegment = selectedSegment
        if !animated { selectionLine.removeAnimation(forKey: "period") }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        selectionLine.backgroundColor = Theme.accent.resolvedCGColor()
        selectionLine.cornerRadius = 1
        selectionLine.bounds = CGRect(x: 0, y: 0, width: max(2, slot - 12), height: 2)
        selectionLine.position = CGPoint(x: center, y: isFlipped ? bounds.height - 3 : 3)
        CATransaction.commit()
        if shouldSlide && !QuotaMotion.reducesMotion {
            let slide = CABasicAnimation(keyPath: "position.x")
            slide.fromValue = old
            slide.toValue = center
            slide.duration = QuotaMotion.feedback
            slide.timingFunction = QuotaMotion.enterEase
            selectionLine.add(slide, forKey: "period")
        }
    }
}
