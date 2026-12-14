import AppKit

struct MenuBarIcon {
    private struct Label: Equatable {
        let provider: String
        let text: String
        let scale: CGFloat
        let hasLimit: Bool
    }
    private let label: Label
    let foreground: NSImage
    let progress: NSImage?
    var size: NSSize { foreground.size }

    static func make(provider: String, value: String, remaining: Double?, severity: QuotaSeverity? = nil, scale: CGFloat = 1.25, reusing previous: Self? = nil) -> Self {
        let s = max(0.3, scale)
        let logoSize = 12 * s
        let height = ceil(15.4 * s + 2)
        let hasLimit = remaining != nil
        let font = NSFont.monospacedDigitSystemFont(ofSize: (hasLimit ? 8.5 : 9.5) * s, weight: .medium)
        let text = (hasLimit ? value + "%" : value) as NSString
        let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: NSColor.black]
        let textSize = text.size(withAttributes: attrs)
        let padding = hasLimit ? 0 : 2 * s
        let valueX = padding + logoSize + 2.5 * s
        let width = hasLimit ? max(textSize.width, ("88%" as NSString).size(withAttributes: attrs).width) : textSize.width
        let size = NSSize(width: ceil(valueX + width + padding), height: height)
        let track = NSRect(x: valueX, y: 1.5 * s, width: width, height: max(1, 1.25 * s))
        // Reuse only the immutable template currently on screen. Local SVG
        // files can change independently, and the colored bar is always live.
        let label = Label(provider: provider, text: value, scale: s, hasLimit: hasLimit)
        let foreground: NSImage
        if let previous, previous.label == label, previous.size == size,
           ProviderRegistry.builtins.contains(where: { $0.id == provider }) {
            foreground = previous.foreground
        } else {
            foreground = NSImage(size: size, flipped: false) { _ in
                let logo = NSRect(x: padding, y: (size.height - logoSize) / 2, width: logoSize, height: logoSize)
                drawLogo(provider: provider, in: logo, ink: .black)
                if hasLimit {
                    NSColor.black.withAlphaComponent(0.22).setFill()
                    NSBezierPath(roundedRect: track, xRadius: 1, yRadius: 1).fill()
                }
                text.draw(at: NSPoint(x: valueX + (width - textSize.width) / 2,
                                       y: (height - textSize.height) / 2 + (hasLimit ? s : 0)), withAttributes: attrs)
                return true
            }
            foreground.isTemplate = true
        }
        let progress = remaining.flatMap { remaining -> NSImage? in
            guard remaining > 0 else { return nil }
            let image = NSImage(size: size, flipped: false) { _ in
                (severity ?? QuotaSeverity.from(remaining: remaining)).color.setFill()
                var bar = track
                bar.size.width = max(track.height, track.width * min(1, remaining / 100))
                NSBezierPath(roundedRect: bar, xRadius: 1, yRadius: 1).fill()
                return true
            }
            image.cacheMode = .never
            return image
        }
        return Self(label: label, foreground: foreground, progress: progress)
    }

    func draw(in rect: NSRect) {
        foreground.tintedTemplate(color: .labelColor).draw(in: rect)
        progress?.draw(in: rect)
    }

    // MARK: - Logo

    private static func drawLogo(provider: String, in rect: NSRect, ink: NSColor) {
        if provider == "quota" {
            ink.setStroke()
            let ring = NSBezierPath(ovalIn: rect.insetBy(dx: 1, dy: 1))
            ring.lineWidth = 1.5
            ring.stroke()
            let needle = NSBezierPath()
            needle.move(to: NSPoint(x: rect.midX, y: rect.midY))
            needle.line(to: NSPoint(x: rect.maxX - 2, y: rect.maxY - 2))
            needle.stroke()
            return
        }
        if let logo = ProviderLogo.image(for: provider, size: rect.width, color: ink) {
            logo.draw(in: rect)
            return
        }
        let letter = ProviderStyles.style(for: provider).letter
        let font = NSFont.systemFont(ofSize: 10, weight: .bold)
        let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: ink]
        let text = letter as NSString
        let size = text.size(withAttributes: attrs)
        text.draw(
            at: NSPoint(x: rect.midX - size.width / 2, y: rect.midY - size.height / 2),
            withAttributes: attrs
        )
    }

}

// Only the progress line needs a color of its own. AppKit draws the template underneath
// with the same foreground and highlight treatment as adjacent status items.
final class MenuBarProgressView: NSView {
    var progress: NSImage? { didSet { needsDisplay = true } }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let button = superview as? NSStatusBarButton, let cell = button.cell else { return }
        let rect = convert(cell.imageRect(forBounds: button.bounds), from: button)
        progress?.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
    }
}
