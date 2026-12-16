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

    // Short, staggered arrivals for changed readings only. The underlying
    // strings (including VoiceOver) already contain the final values.
    static func reading(_ view: NSView, index: Int) {
        let key = "aqb.reading"
        guard let layer = target(view, key: key) else { return }
        let slide = CABasicAnimation(keyPath: "transform.translation.y")
        slide.fromValue = view.isFlipped ? 4 : -4
        slide.toValue = 0
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 0.60
        fade.toValue = layer.opacity
        let delay = Double(min(2, index)) * 0.05
        let group = CAAnimationGroup()
        for track in [slide, fade] {
            track.beginTime = delay
            track.duration = standard
            track.fillMode = .backwards
            track.timingFunction = enterEase
        }
        group.animations = [slide, fade]
        group.duration = standard + slide.beginTime
        play(group, on: layer, key: key)
    }

    // One temporary marker per container. Keep controls, hit areas and the
    // selected state at their final positions even during rapid navigation.
    static func glide(from source: NSView, to destination: NSView, in host: NSView, calendar: Bool) {
        let key = "aqb.selection"
        let old = host.layer?.sublayers?.first { $0.name == key }
        let current = old?.presentation()?.position
        old?.removeFromSuperlayer()
        guard source !== destination, source.isDescendant(of: host), destination.isDescendant(of: host),
              !source.bounds.isEmpty, !destination.bounds.isEmpty,
              let parent = target(host, key: key) else { return }
        func rect(_ view: NSView) -> NSRect {
            let r = view.convert(view.bounds, to: host)
            if calendar { return r }
            return NSRect(x: r.midX - 18, y: host.isFlipped ? r.maxY - 3 : r.minY + 1, width: 36, height: 2)
        }
        let a = rect(source), b = rect(destination)
        var start = current ?? CGPoint(x: a.midX, y: a.midY)
        let end = CGPoint(x: b.midX, y: b.midY)
        // Don't sweep across unrelated dates on a week wrap or distant jump.
        if calendar && (abs(start.x - end.x) > b.width + 10 || abs(start.y - end.y) > b.height + 10) {
            start = end
        }
        let marker = CALayer()
        marker.name = key
        marker.frame = b
        marker.zPosition = 1
        marker.cornerRadius = calendar ? 7 : 1
        if calendar {
            marker.borderColor = Theme.text.resolvedCGColor()
            marker.borderWidth = 2.5
            // Hand the outline to the real cell only once the marker arrives.
            source.layer?.removeAnimation(forKey: key)
            if let cell = destination.layer {
                let outline = CAKeyframeAnimation(keyPath: "borderWidth")
                outline.values = [0, 0, cell.borderWidth]
                outline.keyTimes = [0, 0.65, 1]
                outline.duration = layout
                play(outline, on: cell, key: key)
            }
        } else {
            marker.backgroundColor = Theme.accent.resolvedCGColor()
        }
        let move = CABasicAnimation(keyPath: "position")
        move.fromValue = start
        move.toValue = end
        move.timingFunction = enterEase
        let stretch = CAKeyframeAnimation(keyPath: calendar ? "transform.scale" : "transform.scale.x")
        stretch.values = calendar ? [0.86, 1.04, 1] : [0.6, 1.65, 1]
        transient(marker, on: parent, tracks: [move, stretch], duration: layout)
    }

    // Feedback is painted inside the control. Never scale text, the field
    // editor or the tracking area, even when the user interrupts the gesture.
    static func accent(_ view: NSView, thumb: NSRect? = nil, invalid: Bool = false) {
        let key = "aqb.accent"
        view.layer?.sublayers?.first { $0.name == key }?.removeFromSuperlayer()
        guard !view.bounds.isEmpty, let parent = target(view, key: key) else { return }
        let mark = CALayer()
        mark.name = key
        mark.zPosition = 1
        let color = (invalid ? Theme.danger : Theme.accent).resolvedCGColor()
        if let thumb {
            mark.frame = thumb.insetBy(dx: 2, dy: 2)
            mark.cornerRadius = mark.bounds.height / 2
            mark.borderWidth = 3
            mark.borderColor = color
        } else {
            let r = view.bounds
            mark.frame = NSRect(x: r.minX + 8, y: view.isFlipped ? r.maxY - 3 : r.minY + 1,
                                width: max(0, r.width - 16), height: 2)
            mark.cornerRadius = 1
            mark.backgroundColor = color
        }
        let stretch = CAKeyframeAnimation(keyPath: thumb == nil ? "transform.scale.x" : "transform.scale")
        stretch.values = thumb == nil ? [0.15, 1, 1] : [0.78, 1.12, 1]
        transient(mark, on: parent, tracks: [stretch], duration: invalid ? 0.4 : standard)
    }

    // A local highlight follows the press. No pointer polling or idle shimmer.
    static func sheen(_ view: NSView, at point: NSPoint, rect: NSRect? = nil, color: NSColor = Theme.accent) {
        let key = "aqb.sheen"
        view.layer?.sublayers?.first { $0.name == key }?.removeFromSuperlayer()
        let area = (rect ?? view.bounds).insetBy(dx: 1, dy: 1)
        guard !area.isEmpty, let parent = target(view, key: key) else { return }
        let light = CAGradientLayer()
        light.name = key
        light.frame = area
        light.zPosition = 1
        light.cornerRadius = FormStyle.radius
        light.type = .radial
        light.colors = [color.withAlphaComponent(0.19).resolvedCGColor(), color.withAlphaComponent(0).resolvedCGColor()]
        let x = (point.x - area.minX) / area.width
        light.startPoint = CGPoint(x: x, y: (point.y - area.minY) / area.height)
        light.endPoint = CGPoint(x: x + 0.6, y: light.startPoint.y + 1)
        let spread = CABasicAnimation(keyPath: "endPoint")
        spread.fromValue = CGPoint(x: x + 0.08, y: light.startPoint.y + 0.15)
        spread.toValue = light.endPoint
        spread.timingFunction = enterEase
        transient(light, on: parent, tracks: [spread], duration: layout)
    }

    static func segment(_ view: NSSegmentedControl, from previous: Int) {
        let key = "aqb.segment"
        let old = view.layer?.sublayers?.first { $0.name == key }
        let start = old?.presentation()?.position.x
        old?.removeFromSuperlayer()
        guard previous != view.selectedSegment, (0..<view.segmentCount).contains(previous),
              view.selectedSegment >= 0, view.bounds.height > 6, let parent = target(view, key: key) else { return }
        let slot = view.bounds.width / CGFloat(view.segmentCount)
        func center(_ index: Int) -> CGFloat {
            let rtl = view.userInterfaceLayoutDirection == .rightToLeft
            return slot * (CGFloat(rtl ? view.segmentCount - index - 1 : index) + 0.5)
        }
        let pill = CALayer()
        pill.name = key
        pill.frame = CGRect(x: center(view.selectedSegment) - slot / 2 + 2, y: 2,
                            width: slot - 4, height: view.bounds.height - 4)
        pill.cornerRadius = FormStyle.radius - 1
        pill.backgroundColor = Theme.accent.withAlphaComponent(0.16).resolvedCGColor()
        let slide = CABasicAnimation(keyPath: "position.x")
        slide.fromValue = start ?? center(previous)
        slide.toValue = pill.position.x
        slide.timingFunction = enterEase
        let stretch = CAKeyframeAnimation(keyPath: "transform.scale.x")
        stretch.values = [0.9, 1.09, 1]
        transient(pill, on: parent, tracks: [slide, stretch], duration: standard)
    }

    private static func transient(_ mark: CALayer, on parent: CALayer, tracks: [CAAnimation], duration: TimeInterval) {
        guard let key = mark.name else { return }
        mark.opacity = 0
        parent.addSublayer(mark)
        let fade = CAKeyframeAnimation(keyPath: "opacity")
        fade.values = [0.85, 1, 0]
        fade.keyTimes = [0, 0.65, 1]
        let group = CAAnimationGroup()
        group.animations = tracks + [fade]
        group.duration = duration
        CATransaction.begin()
        CATransaction.setCompletionBlock { [weak mark] in mark?.removeFromSuperlayer() }
        play(group, on: mark, key: key)
        CATransaction.commit()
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
        super.mouseDown(with: event)
        showsKeyboardFocus = false
        needsDisplay = true
    }

    override func keyDown(with event: NSEvent) {
        showKeyboardFocus()
        super.keyDown(with: event)
    }

    private var lastDrawnSegment = -1

    override func sendAction(_ action: Selector?, to target: Any?) -> Bool {
        if lastDrawnSegment >= 0 { QuotaMotion.segment(self, from: lastDrawnSegment) }
        return super.sendAction(action, to: target)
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
        lastDrawnSegment = selectedSegment
        let bottom = isFlipped ? bounds.maxY - 2 : bounds.minY
        let radius = FormStyle.radius
        Theme.accent.withAlphaComponent(0.09).setFill()
        NSBezierPath(roundedRect: bounds, xRadius: radius, yRadius: radius).fill()
        for index in 0..<segmentCount {
            let visual = userInterfaceLayoutDirection == .rightToLeft ? segmentCount - 1 - index : index
            let x = CGFloat(visual) * slot
            let selected = isSelected(forSegment: index)
            let active = isEnabled && isEnabled(forSegment: index)
            let text = (label(forSegment: index) ?? "") as NSString
            let solid = selected && Theme.design != .claude
            if solid {
                let path = NSBezierPath(roundedRect: NSRect(x: x + 2, y: 2, width: slot - 4, height: bounds.height - 4),
                                        xRadius: radius - 1, yRadius: radius - 1)
                Theme.surface.withAlphaComponent(active ? 1 : 0.4).setFill()
                path.fill()
                Theme.accent.withAlphaComponent(0.24).setStroke()
                path.lineWidth = 1
                path.stroke()
            }
            let ink = active ? (selected ? Theme.accent : Theme.secondary) : NSColor.disabledControlTextColor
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
