import AppKit

/// Only the service identity is draggable. The switch and account controls
/// remain siblings with their own mouse and keyboard handling.
final class ServiceOrderHandle: NSStackView {
    var onMove: ((Int) -> Bool)?
    private var start: NSPoint?
    private lazy var marker = CALayer()
    private var rows: [NSView] {
        (superview?.superview as? NSStackView)?.arrangedSubviews.filter { $0 is NSStackView } ?? []
    }

    override var mouseDownCanMoveWindow: Bool { false }
    override var acceptsFirstResponder: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { super.hitTest(point) == nil ? nil : self }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }
    override var focusRingMaskBounds: NSRect { bounds }
    override func drawFocusRingMask() { NSBezierPath(roundedRect: bounds, xRadius: 6, yRadius: 6).fill() }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        start = event.locationInWindow
    }

    private func destination(_ event: NSEvent) -> Int? {
        guard let row = superview, let list = row.superview else { return nil }
        let point = list.convert(event.locationInWindow, from: nil)
        guard list.visibleRect.insetBy(dx: -12, dy: -12).contains(point) else { return nil }
        return rows.filter { $0 !== row && $0.frame.midY < point.y }.count
    }

    override func mouseDragged(with event: NSEvent) {
        guard let start, abs(event.locationInWindow.y - start.y) >= 3 || marker.superlayer != nil,
              let row = superview, let list = row.superview else { return }
        list.autoscroll(with: event)
        let others = rows.filter { $0 !== row }
        guard let index = destination(event), !others.isEmpty, index != rows.firstIndex(of: row) else {
            clearPreview()
            return
        }
        let y = index < others.count ? others[index].frame.minY : others.last!.frame.maxY
        list.wantsLayer = true
        wantsLayer = true
        CATransaction.begin()
        layer?.cornerRadius = 6
        layer?.backgroundColor = Theme.accentSoft.cgColor
        CATransaction.setDisableActions(true)
        marker.backgroundColor = Theme.accent.cgColor
        marker.cornerRadius = 1
        marker.zPosition = 1
        marker.frame = CGRect(x: 0, y: min(list.bounds.height - 2, max(0, y - 1)), width: list.bounds.width, height: 2)
        list.layer?.addSublayer(marker)
        CATransaction.commit()
    }

    override func mouseUp(with event: NSEvent) {
        defer { cancelOperation(nil) }
        guard start != nil, marker.superlayer != nil, let index = destination(event) else { return }
        _ = onMove?(index)
    }

    private func clearPreview() {
        marker.removeFromSuperlayer()
        layer?.backgroundColor = nil
    }

    override func cancelOperation(_ sender: Any?) {
        if start != nil { clearPreview() }
        start = nil
    }

    override func resignFirstResponder() -> Bool {
        cancelOperation(nil)
        return super.resignFirstResponder()
    }

    private func move(_ delta: Int) -> Bool {
        guard let row = superview, let index = rows.firstIndex(of: row) else { return false }
        return onMove?(index + delta) == true
    }

    override func accessibilityPerformIncrement() -> Bool { move(1) }
    override func accessibilityPerformDecrement() -> Bool { move(-1) }
    override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 53: cancelOperation(nil)
        case 126: _ = move(-1)
        case 125: _ = move(1)
        default: super.keyDown(with: event)
        }
    }
}
