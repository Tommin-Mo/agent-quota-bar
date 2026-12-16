import AppKit

/// Cards paint in their own palette, independent of the active window theme.
final class ThemeChoicePicker: AppearanceSegments {
    override var intrinsicContentSize: NSSize { NSSize(width: 480, height: 134) }
    override var alignmentRectInsets: NSEdgeInsets { .init() }
    override var isFlipped: Bool { true }
    private var pressed: Int?

    func cardFrame(_ index: Int) -> NSRect {
        let count = max(1, segmentCount)
        let width = (bounds.width - CGFloat(count - 1) * 12) / CGFloat(count)
        let slot = userInterfaceLayoutDirection == .rightToLeft ? count - 1 - index : index
        return NSRect(x: CGFloat(slot) * (width + 12), y: 0, width: width, height: bounds.height).insetBy(dx: 2, dy: 2)
    }

    private func card(at event: NSEvent) -> Int? {
        let point = convert(event.locationInWindow, from: nil)
        return (0..<segmentCount).first { cardFrame($0).contains(point) }
    }

    override func mouseDown(with event: NSEvent) {
        guard isEnabled, let index = card(at: event), isEnabled(forSegment: index) else { return }
        window?.makeFirstResponder(self)
        pressed = index
        QuotaMotion.sheen(self, at: convert(event.locationInWindow, from: nil),
                          rect: cardFrame(index), color: Theme.isDark(effectiveAppearance) ? .white : .black)
        updatePreview()
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        let index = pressed
        pressed = nil
        defer { updatePreview() }
        needsDisplay = true
        guard isEnabled, let index, card(at: event) == index, isEnabled(forSegment: index),
              selectedSegment != index else { return }
        selectedSegment = index
        _ = sendAction(action, to: target)
        window?.makeFirstResponder(self)
    }

    private let preview = CALayer()

    override func layout() {
        super.layout()
        if preview.superlayer == nil {
            wantsLayer = true
            layer?.addSublayer(preview)
        }
        if preview.frame != bounds { updatePreview() }
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        updatePreview()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updatePreview()
    }

    override func draw(_ dirtyRect: NSRect) { drawKeyboardFocus() }

    func updatePreview() {
        renderBitmap(in: preview, draw: paintCards)
    }

    private func paintCards() {
        let dark = Theme.isDark(effectiveAppearance)
        func color(_ light: UInt32, _ dim: UInt32) -> NSColor { Theme.hex(dark ? dim : light) }
        for (index, design) in DesignTheme.allCases.enumerated() {
            let rect = cardFrame(index)
            let selected = selectedSegment == index
            let paper: NSColor, ink: NSColor, accent: NSColor
            switch design {
            case .original:
                paper = color(0xFBFDFC, 0x0E2923)
                ink = color(0x152F2C, 0xEFF8EF)
                accent = color(0x0B6B5E, 0x9AD9B1)
            case .ink:
                paper = color(0xF8F7F0, 0x13232A)
                ink = color(0x1D3632, 0xF1EBD9)
                accent = color(0x20634F, 0xAAD5CB)
            case .glass:
                paper = color(0xF5F6F9, 0x24252A)
                ink = color(0x1D2029, 0xF5F5F7)
                accent = color(0x5353C7, 0xADAEFF)
            case .claude:
                paper = color(0xFAF9F5, 0x201E1B)
                ink = color(0x27231E, 0xFAF6EC)
                accent = color(0xAD5130, 0xE9A185)
            }
            func fill(_ r: NSRect, _ color: NSColor, _ radius: CGFloat = 3) {
                color.setFill()
                NSBezierPath(roundedRect: r, xRadius: radius, yRadius: radius).fill()
            }
            let corner: CGFloat = design == .glass ? 17 : (design == .original ? 6 : 12)
            let border = NSBezierPath(roundedRect: rect, xRadius: corner, yRadius: corner)
            paper.setFill()
            border.fill()
            NSGraphicsContext.saveGraphicsState()
            border.addClip()
            let x = rect.minX, y = rect.minY, w = rect.width
            let muted = ink.withAlphaComponent(0.18)
            if design == .ink {
                paintSeal(in: NSRect(x: x+14, y: y+13, width: 16, height: 16))
                fill(NSRect(x:x+37,y:y+19,width:w*0.28,height:4), ink)
                QuotaLandscape.draw(in:NSRect(x:x,y:y+33,width:w,height:53), dark:dark, accent:accent, paper:paper)
            } else if design == .claude {
                fill(NSRect(x:rect.midX,y:y+15,width:1,height:61),muted)
                for left in [x+13,rect.midX+11] {
                    fill(NSRect(x:left,y:y+18,width:w*0.25,height:4),ink)
                    for i in 0..<10 {
                        fill(NSRect(x:left+CGFloat(i)*(w/2-22)/10,y:y+36,width:(w/2-22)/10-1,height:11), i<6 ? accent : muted,0)
                    }
                    fill(NSRect(x:left,y:y+61,width:w*0.26,height:3),muted)
                }
            } else {
                for row in 0..<2 {
                    let top = y+16+CGFloat(row)*33
                    fill(NSRect(x:x+13,y:top+7,width:w*0.24,height:5),ink)
                    if design == .glass {
                        let circle = NSBezierPath(ovalIn:NSRect(x:rect.midX-10,y:top,width:20,height:20))
                        circle.lineWidth = 2.5
                        accent.setStroke()
                        circle.stroke()
                        fill(NSRect(x:rect.midX+18,y:top+8,width:w/2-31,height:4),muted)
                    } else {
                        let step = (w*0.68-19)/3
                        for i in 0..<3 {
                            let left = x+w*0.32+9+CGFloat(i)*step
                            fill(NSRect(x:left,y:top+3,width:step-5,height:4),muted)
                            fill(NSRect(x:left,y:top+13,width:(step-5)*CGFloat(3-i)/3,height:3),accent)
                        }
                    }
                }
            }
            let title = design.title as NSString
            let attributes: [NSAttributedString.Key: Any] = [.font:Theme.headingFont(for:design,size:15,weight:.semibold),.foregroundColor:ink]
            title.draw(at:NSPoint(x:x+12,y:rect.maxY-20-title.size(withAttributes:attributes).height/2),withAttributes:attributes)
            if selected, let check = NSImage(systemSymbolName:"checkmark.circle.fill",accessibilityDescription:nil) {
                ProviderLogo.tint(check,color:accent).draw(in:NSRect(x:rect.maxX-34,y:rect.maxY-29,width:19,height:19))
            }
            if pressed == index { ink.withAlphaComponent(0.09).setFill(); border.fill() }
            NSGraphicsContext.restoreGraphicsState()
            (selected ? accent : Theme.separator).setStroke()
            border.lineWidth = selected ? 2 : 1
            border.stroke()
        }
    }

    private func paintSeal(in rect: NSRect) {
        Theme.hex(0xAC4935).setFill()
        NSBezierPath(roundedRect:rect,xRadius:3,yRadius:3).fill()
        let title = "余" as NSString
        let attributes: [NSAttributedString.Key: Any] = [.font:Theme.headingFont(for:.ink,size:rect.height*0.73,weight:.semibold),.foregroundColor:NSColor.white]
        let size = title.size(withAttributes: attributes)
        title.draw(at:NSPoint(x:rect.midX-size.width/2,y:rect.midY-size.height/2),withAttributes:attributes)
    }
}
