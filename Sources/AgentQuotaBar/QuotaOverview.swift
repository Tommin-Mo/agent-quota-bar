import AppKit

// Display coordinates are in points, measured from the top of the panel.
private func paint(_ rect: NSRect, _ color: NSColor, _ radius: CGFloat = 0) {
    color.setFill()
    NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
}

@discardableResult
private func line(_ value: String, _ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ size: CGFloat,
                  _ color: NSColor = Theme.text, _ weight: NSFont.Weight = .regular,
                  _ alignment: NSTextAlignment = .left, font selectedFont: NSFont? = nil) -> CGFloat {
    let font = selectedFont ?? NSFont.systemFont(ofSize: size, weight: weight)
    let style = NSMutableParagraphStyle()
    style.alignment = alignment
    style.lineBreakMode = .byTruncatingTail
    let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color, .paragraphStyle: style]
    let extent = (value as NSString).size(withAttributes: attributes)
    if Theme.design == .ink && (extent.width > width + 0.1 || value.contains("…")) { print("ink-clip",value,"width",width,"needs",ceil(extent.width)) }
    (value as NSString).draw(in: NSRect(x:x, y:floor(y-extent.height/2), width:width, height:ceil(extent.height)+2),
                             withAttributes: attributes)
    return min(width, ceil(extent.width))
}

enum QuotaLandscape {
    static func draw(in rect: NSRect, dark: Bool, accent: NSColor, paper: NSColor) {
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        rect.clip()
        let t = NSAffineTransform()
        t.translateX(by: rect.minX, yBy: rect.minY)
        t.scaleX(by: rect.width/380, yBy: rect.height/75)
        t.concat()
        paint(NSRect(x:268,y:19,width:22,height:22), Theme.hex(dark ? 0xFFE3AB : 0xCA7666), 11)
        for i in 0..<3 {
            let path = NSBezierPath()
            path.move(to: NSPoint(x:0,y:75))
            for x in 0...380 {
                let u = Double(x), phase = Double(i)*2.2
                let wave = sin(u*0.029+phase)*11 + sin(u*0.071+phase)*3 + sin(u*1.3)*0.9
                path.line(to: NSPoint(x:u,y:39+Double(i)*12+wave))
            }
            path.line(to: NSPoint(x:380,y:75))
            path.close()
            (paper.blended(withFraction: CGFloat(i+1)*(dark ? 0.056 : 0.092), of:accent) ?? accent).setFill()
            path.fill()
        }
        accent.setStroke()
        for (x, y) in [(169,24),(181,17)] {
            let bird = NSBezierPath()
            bird.move(to: NSPoint(x:x,y:y))
            bird.curve(to:NSPoint(x:x+5,y:y+3),controlPoint1:NSPoint(x:x+2,y:y),controlPoint2:NSPoint(x:x+4,y:y+1))
            bird.curve(to:NSPoint(x:x+11,y:y),controlPoint1:NSPoint(x:x+7,y:y+1),controlPoint2:NSPoint(x:x+9,y:y))
            bird.stroke()
        }
    }
}

/// The collector suppresses placeholder resetAt values on unused windows.
/// Only shorten a countdown it actually supplied. Keep the full text for AX.
struct QuotaReset {
    let full: String
    let short: String

    init?(_ metric: QuotaMetric) {
        guard metric.kind == "percent", (metric.usedPercent ?? 100 - (metric.remainingPercent ?? 100)) > 0,
              let text = metric.detail?.trimmingCharacters(in:.whitespacesAndNewlines) else { return nil }
        let value = text.replacingOccurrences(of:"已达上限 · ",with:"")
        full = value
        if value == "即将重置" { short = "即将重置"; return }
        guard value.hasSuffix("后重置") else { return nil }
        let parts = value.dropLast(3).split(separator:" ")
        guard parts.count == 2 || parts.count == 4 else { return nil }
        let units = ["天":"d", "小时":"h", "分钟":"m"]
        var result: [String] = []
        for i in stride(from:0,to:parts.count,by:2) {
            guard let n = Int(parts[i]), (0...99).contains(n),
                  let unit = units[String(parts[i+1])],
                  unit != "m" || n < 60, unit != "h" || n < 24 else { return nil }
            if i == 2 && !((parts[1] == "天" && unit == "h") || (parts[1] == "小时" && unit == "m")) { return nil }
            result.append(String(n) + unit)
        }
        short = result.joined(separator:" ")
    }
}

struct QuotaReadout {
    let provider: ProviderStatus
    let windows: [QuotaMetric]
    let inkPeriods: [InkPeriodLayout]
    var inkHeight: CGFloat { inkPeriods.reduce(0) { $0 + $1.height } }
    let name: String
    let note: String
    let value: String
    var periodic: Bool { !windows.isEmpty }
    var unit: String { provider.unitSuffix ?? "" }

    init(_ p: ProviderStatus) {
        provider = p
        name = ProviderRegistry.provider(withID:p.id)?.shortName ?? p.name
        windows = p.primaryMetric?.kind == "credit" ? [] : p.metrics.filter { $0.kind == "percent" }.sorted {
            UsageHistoryEntry.periodRank($0.label) < UsageHistoryEntry.periodRank($1.label)
        }
        inkPeriods = Theme.design == .ink ? windows.map { InkPeriodLayout($0.label) } : []
        if !p.isUsable { note = p.connection.title }
        else if p.cached == true { note = "缓存" }
        else if let status = p.serviceStatus, status != "ok" { note = status == "outage" ? "服务故障" : "服务降级" }
        else if windows.isEmpty, let risk = p.lowestWindow, p.riskTier <= 2 { note = risk.label + " " + p.valueText(risk) }
        else { note = "" }
        value = !p.isUsable ? "—" : p.displayPrimaryValue.isEmpty ? "未知" : p.displayPrimaryValue
    }

    func changesReading(from previous: QuotaReadout) -> Bool {
        guard provider.isUsable, previous.provider.isUsable, provider.cached != true,
              provider.identity == previous.provider.identity else { return false }
        if !periodic { return value != previous.value }
        return zip(windows, previous.windows).contains {
            $0.remainingPercent.map(quotaPercentText) != $1.remainingPercent.map(quotaPercentText)
        }
    }

    var summary: String {
        var parts = [name, note, provider.cacheDescription ?? "", provider.serviceStatusDescription ?? ""]
        for m in provider.metrics {
            let v = provider.valueText(m)
            parts.append(m.label + " " + (v.isEmpty ? "未知" : v))
        }
        return parts.filter { !$0.isEmpty }.joined(separator:" · ")
    }

    // Order a copy only. Menu-bar priority, stored data and identity stay unchanged.
    func ordered(for theme: DesignTheme) -> [QuotaMetric] {
        let first = theme == .claude ? provider.lowestWindow : provider.primaryMetric
        guard theme == .glass || theme == .claude, let first, let i = windows.firstIndex(of:first) else { return windows }
        var result = windows
        result.insert(result.remove(at:i), at:0)
        return result
    }
}

// A countdown shares its progress track's slot. No other row needs to move
// when a single provider starts or stops reporting a reset.
struct InkPeriodLayout {
    static let trackWidth: CGFloat = 82
    private static let labelWidth: CGFloat = 134
    private static let font = NSFont.systemFont(ofSize:12)
    private let wrappedHeight: CGFloat
    let stacked: Bool

    init(_ label: String) {
        let attributes: [NSAttributedString.Key:Any] = [.font:Self.font]
        let width = ceil((label as NSString).size(withAttributes:attributes).width)
        stacked = width > 38
        if width > Self.labelWidth {
            let size = NSSize(width:Self.labelWidth,height:.greatestFiniteMagnitude)
            wrappedHeight = ceil((label as NSString).boundingRect(with:size,options:.usesLineFragmentOrigin,attributes:attributes).height)
        } else { wrappedHeight = 0 }
    }

    var height: CGFloat { stacked ? 38 + max(0,wrappedHeight-15) : 32 }
    var textY: CGFloat { stacked ? 10 : 16 }
    var clock: NSPoint { stacked ? NSPoint(x:219,y:height-11) : NSPoint(x:263,y:11) }
    func bar(timed: Bool) -> NSPoint {
        if stacked { return NSPoint(x:timed ? 360-Self.trackWidth : 222,y:height-11) }
        return NSPoint(x:222,y:timed ? 24 : 16)
    }

    func draw(_ label: String, top: CGFloat) {
        if wrappedHeight == 0 {
            line(label,178,top+textY,Self.labelWidth,12,Theme.secondary)
        } else {
            let rect = NSRect(x:178,y:top+2,width:Self.labelWidth,height:wrappedHeight)
            (label as NSString).draw(with:rect,options:.usesLineFragmentOrigin,attributes:[.font:Self.font,.foregroundColor:Theme.secondary])
        }
    }
}

final class QuotaTile: NSButton {
    private(set) var item: QuotaReadout
    private(set) var windows: [QuotaMetric]
    private(set) var resets: [QuotaReset?]
    let usesSharedHeader: Bool
    private let design = Theme.design
    private let logo: NSImage?
    private let logoSize: CGFloat
    override var isFlipped: Bool { true }
    var reorder: ((NSPoint, Bool) -> Void)?
    var targeted = false { didSet { needsDisplay = true } }

    init(item: QuotaReadout, frame: NSRect, usesSharedHeader: Bool) {
        self.item = item
        self.usesSharedHeader = usesSharedHeader
        windows = item.ordered(for: Theme.design)
        resets = windows.map(QuotaReset.init)
        logoSize = item.provider.id == "opencode" ? 34 : 28
        let tint = design == .glass || design == .claude ? Theme.text : Theme.accent
        logo = ProviderLogo.image(for:item.provider.id, size:logoSize, color:tint.resolvedForAppearance())
        super.init(frame: frame)
        title = ""
        isBordered = false
        identifier = .init("quota-" + item.provider.id)
    }
    required init?(coder:NSCoder) { fatalError() }

    func replaceReading(_ next: QuotaReadout) {
        item = next
        windows = next.ordered(for: design)
        resets = windows.map(QuotaReset.init)
        needsDisplay = true
    }

    // A disclosure only contains information missing from the original tile.
    private(set) var extraLines: [String] = []
    private(set) var captions: [String] = []
    private var captionWidth: CGFloat {
        if design == .ink { return item.periodic ? 111 : 130 }
        if design == .claude { return bounds.width-65 }
        if design == .glass { return item.periodic ? 101 : 134 }
        return item.periodic ? 94 : 130
    }
    private var titleY: CGFloat {
        let center = design == .claude ? (item.periodic ? 30 : 25) : (bounds.height-overflowHeight)/2
        return center - (captions.count == 2 ? 16 : 8)
    }

    private var subscriptionRows: [(key:String, value:String)] = []

    // A shorter terracotta column can use space already required by its
    // neighbour. Disclosure starts at the end of this column's own content.
    private var clayHeight: CGFloat { 148 + CGFloat(windows.count - 1 + subscriptionRows.count)*24 }
    var detailTop: CGFloat {
        guard design == .claude && item.periodic else { return frame.maxY }
        return min(frame.maxY, frame.minY + clayHeight)
    }

    fileprivate var statusLink: NSButton?
    fileprivate var expanded = false {
        didSet {
            guard expanded != oldValue else { return }
            setAccessibilityExpanded(expanded)
            updateHint()
            needsDisplay = true
        }
    }

    fileprivate func configureDetails(cost: String?, spent: Double?) {
        let p = item.provider
        var lines: [String] = []
        subscriptionRows.removeAll(keepingCapacity:true)
        captions.removeAll(keepingCapacity:true)
        func fits(_ text: String) -> Bool {
            !text.contains(where: \.isNewline) &&
            ceil((text as NSString).size(withAttributes:[.font:Theme.metadataFont(size:11)]).width) <= captionWidth
        }
        func subscription(_ key: String, _ value: String?, fallback: String? = nil) {
            guard let value, !value.isEmpty else { return }
            if design == .claude, item.periodic, clayHeight+24 <= frame.height,
               (value as NSString).size(withAttributes:[.font:NSFont.systemFont(ofSize:12,weight:.medium)]).width <= frame.width-92 {
                subscriptionRows.append((key,value))
            } else if design == .ink && key == "套餐" &&
                        (value as NSString).size(withAttributes:[.font:NSFont.systemFont(ofSize:11,weight:.medium,width:.condensed)]).width > captionWidth {
                append("套餐 · " + value)
            } else if item.periodic {
                captions.append(key == "到期" ? value+" 到期" : value)
            } else { append(fallback ?? value) }
        }
        func append(_ value: String?) {
            guard let text = value?.trimmingCharacters(in:.whitespacesAndNewlines),
                  !text.isEmpty, text != item.value, text != item.note, !lines.contains(text) else { return }
            lines.append(text)
        }
        if p.isUsable {
            for (i,metric) in windows.enumerated() where resets[i] == nil {
                guard let text = metric.detail?.trimmingCharacters(in:.whitespacesAndNewlines),
                      !text.isEmpty, text != p.valueText(metric), text != metric.label,
                      !(metric.remainingPercent == 100 && text.hasSuffix("重置")) else { continue }
                append(windows.count == 1 ? text : metric.label + " · " + text)
            }
            for m in p.metrics where !windows.contains(m) && (m.kind != "credit" || m != p.primaryMetric) {
                let value = p.valueText(m)
                if m.kind == "percent" || !value.isEmpty {
                    append(m.label + " · " + (value.isEmpty ? "未知" : value))
                }
                if m.kind == "percent" { append(m.detail) }
            }
            if p.cached == true { append(p.cacheDescription) }
            subscription("套餐",p.displayPlan)
            if let date = p.subscriptionDateText {
                subscription("到期",date,fallback:"订阅 · \(date) 到期")
            }
            append(ProviderRowView.valueCaption(p,todaySpent:spent))
            if !["trae","workbuddy"].contains(p.id) {
                append(ProviderRowView.compactDetail(p.creditMetric?.detail ?? p.metrics.first { $0.kind == "text" }?.detail))
            }
            append(cost)
            // Use the service subtitle for terms and short balance breakdowns.
            // Reserve the full expiry date, even when the plan needs its own line.
            if captions.count == 2 {
                let pair = captions.joined(separator:"\u{2009}·\u{2009}")
                if fits(pair) { captions = [pair] }
            } else if captions.isEmpty, !item.periodic, item.note.isEmpty,
                      lines.count == 1, let caption = lines.first, fits(caption) {
                captions = [caption]
                lines.removeAll()
            }
        } else if p.status == "error" || p.status == "unconfigured" {
            append(p.status == "error" ? ProviderRowView.errorHint(for:p) : p.error ?? p.detail ?? "请先完成接入")
        }
        extraLines = lines
        setAccessibilityRole(lines.isEmpty ? .staticText : .button)
        if !lines.isEmpty { setAccessibilityExpanded(expanded) }
        updateHint()
        needsDisplay = true
    }

    private func updateHint() {
        let reminders = windows.indices.compactMap { i in resets[i].map { windows[i].label + " " + $0.full } }
        let terms = subscriptionRows.map { $0.key + " " + $0.value }
        let summary = ([item.summary] + reminders + terms + captions).joined(separator:" · ")
        let canExpand = !extraLines.isEmpty
        setAccessibilityLabel(summary)
        // NSButton exposes AXPress even on a static reading.
        setAccessibilityElement(canExpand)
        if canExpand {
            setAccessibilityChildren(nil)
        } else {
            let reading = NSAccessibilityElement()
            reading.setAccessibilityParent(self)
            reading.setAccessibilityRole(.staticText)
            reading.setAccessibilityFrameInParentSpace(bounds)
            reading.setAccessibilityIdentifier(identifier?.rawValue)
            reading.setAccessibilityLabel(summary)
            setAccessibilityChildren([reading])
        }
        let hint = canExpand ? (expanded ? "点按收起详情，" : "点按查看详情，") : ""
        toolTip = summary + "\n" + hint + "拖动调整顺序"
    }

    override func accessibilityPerformPress() -> Bool {
        guard let action else { return false }
        return sendAction(action,to:target)
    }

    override func mouseDown(with event: NSEvent) {
        guard let window else { return }
        let start = event.locationInWindow
        var dragging = false
        if action != nil { highlight(true) }
        defer { if isHighlighted { highlight(false) } }
        while let next = window.nextEvent(matching:[.leftMouseDragged, .leftMouseUp, .keyDown]) {
            if next.type == .keyDown {
                if next.keyCode == 53 { reorder?(.init(x:-1,y:-1),false); return }
                continue
            }
            let pt = next.locationInWindow
            dragging = dragging || hypot(pt.x-start.x,pt.y-start.y) > 4
            if dragging { reorder?(pt,next.type == .leftMouseUp) }
            if next.type == .leftMouseUp {
                if let action, !dragging && bounds.contains(convert(pt, from:nil)) { _ = sendAction(action, to:target) }
                return
            }
        }
    }

    private func mark(_ x: CGFloat, _ y: CGFloat, limit: CGFloat) {
        let box = NSRect(x:x+14-logoSize/2,y:y-logoSize/2,width:logoSize,height:logoSize)
        if let logo { logo.draw(in:box, from:.zero, operation:.sourceOver, fraction:1, respectFlipped:true, hints:nil) }
        else { line(String(item.name.prefix(1)),x,y,28,20,Theme.accent,.bold,.center) }
        let clay = design == .claude
        let stacked = !clay || item.periodic
        let dy: CGFloat = !captions.isEmpty ? y-titleY : !item.note.isEmpty && stacked ? 8 : 0
        let nameX = x+37
        let titleLimit = captions.isEmpty ? limit : statusLink.map { $0.frame.minX-frame.minX-($0.image == nil ? 3 : 0) } ?? limit
        let width = titleLimit-nameX-(extraLines.isEmpty ? 0 : 14)-(!stacked && !item.note.isEmpty ? (statusLink == nil ? 50 : 22) : 0)
        let extent = line(item.name,nameX,y-dy,width,clay ? 16 : 14.5,Theme.text,.semibold,font:Theme.providerFont(size:clay ? 16 : 14.5,weight:.semibold))
        if !extraLines.isEmpty {
            let cx = nameX + extent + 10, cy = y-dy
            let rise: CGFloat = expanded ? 1.75 : -1.75
            let path = NSBezierPath()
            path.move(to:NSPoint(x:cx-4,y:cy+rise))
            path.line(to:NSPoint(x:cx,y:cy-rise))
            path.line(to:NSPoint(x:cx+4,y:cy+rise))
            path.lineWidth = 1.5
            path.lineCapStyle = .round
            path.lineJoinStyle = .round
            Theme.accent.setStroke()
            path.stroke()
        }
        if !captions.isEmpty {
            for (i,text) in captions.enumerated() {
                let offset: CGFloat = captions.count == 1 ? 19 : CGFloat(i+1)*16
                let font = Theme.metadataFont(size:11)
                let wide = (text as NSString).size(withAttributes:[.font:font]).width > captionWidth
                line(text,nameX,titleY+offset,captionWidth,11,Theme.secondary,.medium,
                     font:wide ? .systemFont(ofSize:11,weight:.medium,width:.condensed) : font)
            }
        }
        if !item.note.isEmpty && statusLink == nil {
            let tone = design == .glass || item.provider.cached == true ? Theme.secondary : Theme.warning
            if !captions.isEmpty {
                let left = nameX+extent+(extraLines.isEmpty ? 5 : 19)
                line(item.note,left,titleY,max(0,limit-left),11,tone)
            } else if !stacked {
                let left = nameX+extent+(extraLines.isEmpty ? 5 : 19)
                line(item.note,left,y,max(0,limit-left),11,tone)
            } else {
                line(item.note,nameX,y+12,width,11,tone)
            }
        }
    }

    fileprivate func positionStatus(_ link: NSButton) {
        let start: CGFloat = design == .glass ? 48 : 57
        let font = Theme.providerFont(size:design == .claude ? 16 : 14.5,weight:.semibold)
        let span = ceil((item.name as NSString).size(withAttributes:[.font:font]).width)
        let left = start + span + (extraLines.isEmpty ? 5 : 19)
        let right = start + captionWidth + 2
        let compact = right-left < 39
        if compact {
            link.title = ""
            link.image = NSImage(systemSymbolName:"exclamationmark.triangle",accessibilityDescription:nil)
            link.imagePosition = .imageOnly
        } else {
            link.title = item.note == "服务故障" ? "故障 ↗" : "降级 ↗"
        }
        let w: CGFloat = compact ? 20 : 39
        link.frame = NSRect(x:frame.minX+min(left,right-w),y:frame.minY+titleY-11,width:w,height:22)
    }

    private func amount(_ m: QuotaMetric) -> String {
        guard item.provider.isUsable else { return "—" }
        return m.remainingPercent.map { quotaPercentText($0)+"%" } ?? "未知"
    }

    private func tone(_ m: QuotaMetric, track: Bool = false) -> NSColor {
        let level = QuotaSeverity.from(remaining:m.remainingPercent)
        if item.provider.cached == true { return Theme.secondary }
        if !QuotaStyle.hasCustomColors {
            if design == .claude && track { return Theme.hex(Theme.isDark() ? 0xE28A66 : 0xCB6C4A) }
            if design == .glass && !track && level == .tight { return Theme.text }
        }
        return !track && level == .healthy ? Theme.text : level.color
    }

    private func fraction(_ m: QuotaMetric) -> CGFloat {
        item.provider.isUsable ? min(1,max(0,(m.remainingPercent ?? 0)/100)) : 0
    }

    private func track(_ m: QuotaMetric, _ x: CGFloat, _ y: CGFloat, _ width: CGFloat) {
        guard m.remainingPercent != nil, item.provider.isUsable else { return }
        let height: CGFloat = design == .ink ? 3 : 4
        let rect = NSRect(x:x,y:y-height/2,width:width,height:height)
        paint(rect,Theme.accent.withAlphaComponent(0.15),2)
        paint(NSRect(x:x,y:rect.minY,width:width*fraction(m),height:height),tone(m,track:true),2)
    }

    fileprivate var overflowHeight: CGFloat { design == .ink || design == .claude ? 0 : CGFloat(max(0,windows.count-3))*24 }

    // Draw the clock and duration without a view or timer per period.
    private func countdown(_ index: Int, centerX: CGFloat, y: CGFloat) {
        guard let reset = resets[index] else { return }
        let font = NSFont.systemFont(ofSize:11,weight:.medium)
        let span = ceil((reset.short as NSString).size(withAttributes:[.font:font]).width)
        let left = floor(centerX - (span + 14)/2)
        let x = left + 5
        let icon = NSBezierPath(ovalIn:NSRect(x:x-4.5,y:y-4.5,width:9,height:9))
        icon.move(to:NSPoint(x:x,y:y-2.5))
        icon.line(to:NSPoint(x:x,y:y))
        icon.line(to:NSPoint(x:x+2,y:y+1))
        icon.lineWidth = 1
        icon.lineCapStyle = .round
        (item.provider.cached == true ? Theme.secondary : Theme.accent).setStroke()
        icon.stroke()
        line(reset.short,left+14,y,span+2,11,Theme.secondary,.medium)
    }

    override func draw(_ dirtyRect: NSRect) {
        if isHighlighted || targeted { paint(bounds.insetBy(dx:5,dy:2),Theme.accent.withAlphaComponent(targeted ? 0.18 : 0.08),10) }
        let x: CGFloat = design == .glass ? 11 : 20
        let mid = bounds.midY
        if !item.periodic {
            let clay = design == .claude
            mark(x,clay ? 25 : mid,limit:clay ? bounds.width-6 : 187)
            let color = item.provider.cached == true ? Theme.secondary : QuotaStyle.creditColor(for:item.provider) ?? Theme.text
            let unit = item.unit
            let size: CGFloat = item.value.count > 9 ? 14 : clay ? 19 : 17
            let unitWidth: CGFloat = unit.isEmpty ? 0 : 31
            let right = bounds.width-x
            let start: CGFloat = clay ? 57 : 190
            let y = clay ? 59 : mid
            let span = line(item.value,start,y,(clay ? bounds.width-6 : right)-start-unitWidth,size,color,.semibold,clay ? .left : .right)
            line(unit,clay ? start+span+5 : right-unitWidth+5,y+1,28,11,Theme.secondary)
            return
        }
        let extra = overflowHeight
        let center = mid-extra/2
        mark(x,design == .claude ? 30 : center,limit:design == .claude ? bounds.width-6 : design == .ink ? 173 : 149)
        switch design {
        case .original:
            if windows.count == 1 {
                let m = windows[0]
                let left: CGFloat = 156
                let width = bounds.width - left - 18
                line(m.label,left,center-6,resets[0] == nil ? width-68 : 56,13,Theme.secondary,.medium)
                countdown(0,centerX:251,y:center-6)
                line(amount(m),left+width-68,center-6,68,17,tone(m),.semibold,.right)
                track(m,left,center+13,width)
                break
            }
            let visible = windows.prefix(3)
            let width = 222 / CGFloat(visible.count)
            let timed = resets.prefix(3).contains { $0 != nil }
            for (i,m) in visible.enumerated() {
                let cx = 148 + CGFloat(i)*width
                let valueY = center - (usesSharedHeader ? (timed ? 18 : 6) : (timed ? 7 : 0))
                if !usesSharedHeader { line(m.label,cx,valueY-19,width,11,Theme.secondary,.regular,.center) }
                line(amount(m),cx,valueY,width,17,tone(m),.semibold,.center)
                track(m,cx+8,valueY+16,width-16)
                countdown(i,centerX:cx+width/2,y:valueY+32)
            }
        case .ink:
            var top = center - item.inkHeight/2
            for (i,row) in item.inkPeriods.enumerated() {
                let m = windows[i]
                row.draw(m.label,top:top)
                line(amount(m),310,top+row.textY,50,15,tone(m),.semibold,.right)
                countdown(i,centerX:row.clock.x,y:top+row.clock.y)
                let bar = row.bar(timed:resets[i] != nil)
                track(m,bar.x,top+bar.y,InkPeriodLayout.trackWidth)
                top += row.height
            }
        case .glass:
            let m = windows[0]
            let timedRing = windows.count > 1 && resets[0] != nil
            let point = NSPoint(x:197,y:center-(timedRing ? 9 : 0))
            for f in [CGFloat(1), fraction(m)] {
                if f == 0 { continue }
                let arc = NSBezierPath()
                arc.appendArc(withCenter:point,radius:29,startAngle:-90,endAngle:-90+360*f,clockwise:false)
                arc.lineWidth = 4
                arc.lineCapStyle = .round
                (f == 1 && fraction(m) < 1 ? Theme.separator : tone(m,track:true)).setStroke()
                arc.stroke()
            }
            line(amount(m),point.x-31,point.y-6,62,15,tone(m),.semibold,.center)
            line(m.label,point.x-25,point.y+10,50,10.5,Theme.secondary,.regular,.center)
            if windows.count == 1 {
                countdown(0,centerX:297,y:center)
            } else {
                countdown(0,centerX:point.x,y:point.y+42)
            }
            let pitch: CGFloat = resets.dropFirst().prefix(2).contains { $0 != nil } ? 40 : 26
            for (i,n) in windows.dropFirst().prefix(2).enumerated() {
                let y = center + (windows.count == 2 ? 0 : (CGFloat(i)-0.5)*pitch) - (resets[i+1] == nil ? 0 : 8)
                line(n.label,240,y,39,11.5,Theme.secondary)
                track(n,277,y,31)
                line(amount(n),309,y,42,12,tone(n),.semibold,.right)
                countdown(i+1,centerX:293,y:y+16)
            }
        case .claude:
            let m = windows[0]
            let width = bounds.width-40
            let primary = amount(m)
            let numberColor = QuotaSeverity.from(remaining:m.remainingPercent) == .tight && !QuotaStyle.hasCustomColors ? Theme.text : tone(m)
            let span = line(primary,20,79,90,primary.count > 4 ? 26 : 33,numberColor,.medium,font:Theme.valueFont(size:primary.count > 4 ? 26 : 33,weight:.medium))
            line(m.label + (m.remainingPercent == 0 ? "用尽" : "剩余"),25+span,82,width-span-2,11,tone(m))
            for i in 0..<25 {
                let step = width/25
                let r = NSRect(x:20+CGFloat(i)*step,y:105,width:step-2,height:11)
                paint(r,Theme.separator)
                let progress = min(1,max(0,25*fraction(m)-CGFloat(i)))
                paint(NSRect(x:r.minX,y:r.minY,width:r.width*progress,height:r.height),tone(m,track:true))
            }
            if resets[0] != nil {
                line("重置",20,130,36,11,Theme.secondary)
                countdown(0,centerX:95,y:130)
            }
            let nextY: CGFloat = resets[0] == nil ? 134 : 154
            for (i,n) in windows.dropFirst().enumerated() {
                let y = nextY+CGFloat(i)*24
                line(n.label,20,y,width-107,11.5,Theme.secondary)
                countdown(i+1,centerX:95,y:y)
                line(amount(n),20,y,width,13,tone(n),.semibold,.right)
            }
            for (i,term) in subscriptionRows.enumerated() {
                let y = nextY+CGFloat(windows.count-1+i)*24
                line(term.key,20,y,42,11.5,Theme.secondary)
                line(term.value,68,y,width-48,12,Theme.text,.medium,.right)
            }
        }
        if extra > 0 {
            for (i,m) in windows.dropFirst(3).enumerated() {
                let y = bounds.height-extra+CGFloat(i)*24+9
                line(m.label,20,y,bounds.width-147,11.5,Theme.secondary)
                countdown(i+3,centerX:bounds.width-95,y:y)
                line(amount(m),bounds.width-62,y,42,12,tone(m),.semibold,.right)
            }
        }
    }
}

// Isolate timestamp changes from the full-size overview backing store.
private final class QuotaStamp: NSView {
    override var isFlipped: Bool { true }
    var text = ""
    var stale = false

    override func draw(_ dirtyRect: NSRect) {
        line(text,0,bounds.midY,bounds.width,11.5,
             stale ? Theme.warning : Theme.design == .ink ? Theme.text : Theme.secondary,
             .medium,Theme.design == .claude ? .right : .left)
    }
}

// Keep static header, bands and footer on small independent surfaces. Moving
// them on expansion avoids repainting a Retina bitmap the size of the panel.
private final class QuotaDecoration: NSView {
    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    var paintContent: ((NSRect) -> Void)?
    override func draw(_ dirtyRect: NSRect) { paintContent?(bounds) }
}

final class QuotaOverview: NSView {
    override var isFlipped: Bool { true }
    let design = Theme.design
    let dark = Theme.isDark()
    private var groupViews: [NSView] = []
    private let checkin = NSButton()
    private var refresh: NSButton!
    private let timestamp = QuotaStamp()
    private weak var owner: QuotaPanelController?
    private(set) var tiles: [QuotaTile] = []

    // A value or reset time change should not rebuild the toolbar and every row.
    func updateReadings(_ providers: [ProviderStatus]) -> Bool {
        guard providers.count == tiles.count else { return false }
        var changes: [(QuotaTile,QuotaReadout)] = []
        for (tile, provider) in zip(tiles,providers) {
            var prior = tile.item.provider
            if prior.cached != true { prior.sampledAt = provider.sampledAt }
            guard prior != provider else { continue }
            guard prior.id == provider.id, prior.identity == provider.identity,
                  (prior.creditMetric == nil) == (provider.creditMetric == nil) else { return false }
            let next = QuotaReadout(provider)
            guard tile.item.windows.map(\.label) == next.windows.map(\.label) else { return false }
            changes.append((tile,next))
        }
        var changedIndex = 0
        for (tile,next) in changes {
            let changed = next.changesReading(from: tile.item)
            tile.replaceReading(next)
            configure(tile)
            if changed {
                QuotaMotion.reading(tile, index: changedIndex)
                changedIndex += 1
            }
        }
        return true
    }

    private var extraHeight: CGFloat = 0
    var collapsedHeight: CGFloat { frame.height - extraHeight }

    // Both columns keep their original frames. Only following rows move.
    func setDetailHeight(_ height: CGFloat?, for tile: QuotaTile, animated: Bool) {
        let row = tile.frame
        let added = max(0,(height ?? 0) - (row.maxY - tile.detailTop))
        let previousBottom = row.maxY + extraHeight
        let delta = added - extraHeight
        extraHeight = added
        tile.expanded = height != nil
        guard delta != 0 else { return }
        for child in subviews {
            if child.frame.minY >= previousBottom-1 {
                child.frame.origin.y += delta
                if animated { QuotaMotion.shift(child,by:-delta,duration:height == nil ? QuotaMotion.feedback : QuotaMotion.standard) }
            } else if groupViews.contains(child) && child.frame.maxY >= previousBottom {
                child.frame.size.height += delta
            } else if child is QuotaDecoration, child.frame.width == 1, child.frame.minY == row.minY+12 {
                child.frame.size.height += delta
            }
        }
        setFrameSize(NSSize(width:bounds.width,height:bounds.height+delta))
    }

    init?(providers: [ProviderStatus], height: CGFloat, owner: QuotaPanelController) {
        self.owner = owner
        super.init(frame:.zero)
        let clay = design == .claude
        let glass = design == .glass
        let ink = design == .ink
        var y: CGFloat = clay ? 66 : 62
        let inset: CGFloat = glass ? 9 : 0
        var plans: [(QuotaReadout, NSRect, Bool)] = []
        var bands: [(NSRect,String,[String])] = []
        var groups: [NSRect] = []
        var rules: [NSRect] = []
        let rows = providers.map(QuotaReadout.init)
        var index = 0
        // Group adjacent services only, keeping the user's drag order.
        while index < rows.count {
            let periodic = rows[index].periodic
            let end = rows[index...].firstIndex { $0.periodic != periodic } ?? rows.count
            let section = rows[index..<end]
            var columns: [String] = []
            // A section header is meaningful only when every row has the same periods in order.
            if design == .original && periodic {
                let labels = rows[index].windows.map(\.label)
                if (2...3).contains(labels.count), Set(labels).count == labels.count,
                   section.dropFirst().allSatisfy({ $0.windows.map(\.label) == labels }) {
                    columns = labels
                }
            }
            if glass && index > 0 { y += 10 }
            let top = y
            if ink ? index == 0 : !clay || !periodic {
                let h: CGFloat = 36
                let heading = section.contains { $0.provider.creditMetric == nil } ? "服务与余额" : "积分与余额"
                bands.append((NSRect(x:0,y:y,width:380,height:h), periodic ? "周期剩余" : heading,columns))
                y += h
            }
            let stride = clay ? 2 : 1
            while index < end {
                let last = min(index+stride,end)
                let extras = section[index..<last].map { max(0,$0.windows.count-3) }.max() ?? 0
                let base: CGFloat
                if periodic {
                    if ink { base = max(58,rows[index].inkHeight+12) }
                    else if clay {
                        let periods = rows[index..<last].map { $0.windows.count }.max() ?? 1
                        base = 148 + CGFloat(periods-1)*24
                    } else { base = (glass ? 92 : 80) + CGFloat(extras)*24 }
                } else { base = clay ? 92 : ink ? 53 : glass ? 50 : 52 }
                let w: CGFloat = last-index == 2 ? 190 : 380-inset*2
                for i in index..<last {
                    plans.append((rows[i],NSRect(x:inset+CGFloat(i-index)*w,y:y,width:w,height:base),!columns.isEmpty))
                }
                if last-index == 2 { rules.append(NSRect(x:190,y:y+12,width:1,height:base-24)) }
                index = last
                y += base
                if ink ? index < rows.count : index < end && (!clay || periodic) {
                    let x: CGFloat = ink || clay ? 20 : 58
                    rules.append(NSRect(x:x,y:y-1,width:360-x,height:1))
                }
            }
            if glass { groups.append(NSRect(x:inset,y:top,width:380-2*inset,height:y-top)) }
        }
        let total = y + (ink ? 75 : clay ? 60 : 45)
        guard total <= height, !rows.isEmpty else { return nil }
        setFrameSize(NSSize(width:380,height:total))
        wantsLayer = true
        layer?.backgroundColor = Theme.background.resolvedCGColor()
        for rect in groups {
            let group = ThemedSurfaceView(frame:rect)
            group.wantsLayer = true
            group.layer?.cornerRadius = 17
            group.surfaceColor = Theme.surface
            groupViews.append(group)
            addSubview(group)
        }
        if clay {
            for top in [65,total-60] { rules.append(NSRect(x:20,y:top,width:340,height:1)) }
        }
        for rect in rules { decorate(rect) { paint($0,Theme.separator) } }
        decorate(NSRect(x:0,y:0,width:380,height:62)) { rect in
            if glass {
                NSGradient(starting:Theme.accent.withAlphaComponent(0), ending:Theme.accent.withAlphaComponent(0.12))?
                    .draw(in:rect,angle:0)
            }
            line(ink ? "额度账簿" : "额度概览",20,32,148,ink || clay ? 21 : 18,Theme.text,.bold,
                 font:Theme.headingFont(size:ink || clay ? 21 : 18,weight:.bold))
            if ink {
                paint(NSRect(x:114,y:22,width:20,height:20),Theme.hex(0xB3422F),4)
                line("余",114,32,20,14,.white,.medium,.center,font:Theme.headingFont(size:14,weight:.medium))
            }
        }
        if ink {
            decorate(NSRect(x:0,y:total-75,width:380,height:75)) { [dark] rect in
                QuotaLandscape.draw(in:rect,dark:dark,accent:Theme.accent,paper:Theme.background)
            }
        }
        for (band,heading,columns) in bands {
            decorate(band) { [design] r in
                if design == .original || ink { paint(r,Theme.accent.withAlphaComponent(0.065)) }
                if clay { paint(NSRect(x:98,y:r.midY,width:262,height:1),Theme.separator) }
                if ink {
                    line("服务",20,r.midY,100,12,Theme.secondary,.semibold)
                    line("剩余额度",260,r.midY,100,12,Theme.secondary,.semibold,.right)
                } else {
                    line(heading,20,r.midY,110,12,Theme.secondary,.semibold)
                    for (i,label) in columns.enumerated() {
                        let w = 222 / CGFloat(columns.count)
                        line(label,148+CGFloat(i)*w,r.midY,w,12,Theme.secondary,.semibold,.center)
                    }
                }
            }
        }
        for (item,r,usesSharedHeader) in plans {
            let tile = QuotaTile(item:item, frame:r, usesSharedHeader:usesSharedHeader)
            tile.reorder = { [weak self] point, commit in self?.drag(item.provider.id,to:point,commit:commit) }
            tiles.append(tile)
            addSubview(tile)
            configure(tile)
        }
        let tools = ThemedSurfaceView(frame:NSRect(x:226,y:11,width:140,height:40))
        if glass {
            tools.wantsLayer = true
            tools.layer?.cornerRadius = 20
            tools.isNavigationSurface = true
            tools.surfaceColor = Theme.surface
            addSubview(tools)
        }
        let actions: [(String,String,Selector)] = [
            ("calendar","用量历史",#selector(historyTapped)),
            (dark ? "sun.max" : "moon","切换明暗",#selector(themeTapped)),
            ("arrow.clockwise","立即刷新",#selector(refreshTapped)),
            ("gearshape","设置",#selector(settingsTapped))
        ]
        for (i,action) in actions.enumerated() {
            let button = NSButton(title:"",target:self,action:action.2)
            button.image = NSImage(systemSymbolName:action.0,accessibilityDescription:action.1)?
                .withSymbolConfiguration(.init(pointSize:15, weight:.medium))
            button.isBordered = false
            button.imagePosition = .imageOnly
            button.toolTip = action.1
            button.setAccessibilityLabel(action.1)
            button.contentTintColor = glass || (clay && i != 2) ? Theme.text : Theme.accent
            let x: CGFloat = clay ? [246,284,328,322][i] : (glass ? 2 : 232) + CGFloat(i)*34
            let top: CGFloat = clay ? (i == 2 ? 16 : total-47) : glass ? 3 : 14
            button.frame = NSRect(x:x,y:top,width:34,height:34)
            if i == 2 { refresh = button }
            if glass { tools.addSubview(button) } else { addSubview(button) }
        }
        checkin.frame = NSRect(x:clay ? 20 : 189, y:total-(clay ? 46 : 38), width:171, height:32)
        checkin.isBordered = false
        checkin.alignment = clay ? .left : .right
        checkin.target = self
        checkin.action = #selector(checkinTapped)
        checkin.identifier = .init("quota-checkin")
        addSubview(checkin)
        timestamp.frame = NSRect(x:clay ? 168 : 20,y:clay ? 20 : total-35,width:155,height:26)
        timestamp.setAccessibilityElement(false)
        addSubview(timestamp)
    }

    required init?(coder:NSCoder) { fatalError() }
    @objc private func historyTapped() { owner?.compact.onHistory?() }
    @objc private func settingsTapped() { owner?.compact.onOpenSettings?() }
    @objc private func themeTapped() { owner?.compact.onToggleAppearance?() }
    private var refreshDelay: DispatchWorkItem?
    private var progress: NSProgressIndicator?
    @objc private func refreshTapped() {
        guard refresh.isEnabled, let action = owner?.compact.onRefresh else { return }
        let delay = DispatchWorkItem { [weak self] in
            guard let self, self.window?.isVisible == true, !self.refresh.isEnabled,
                  !QuotaMotion.reducesMotion else { return }
            let spinner = NSProgressIndicator(frame: self.refresh.bounds.insetBy(dx: 9, dy: 9))
            spinner.style = .spinning
            spinner.controlSize = .small
            spinner.setAccessibilityElement(false)
            self.refresh.imagePosition = .noImage
            self.refresh.addSubview(spinner)
            self.progress = spinner
            spinner.startAnimation(nil)
        }
        refreshDelay?.cancel()
        refreshDelay = delay
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: delay)
        action()
    }

    private func stopProgress() {
        refreshDelay?.cancel()
        refreshDelay = nil
        progress?.stopAnimation(nil)
        progress?.removeFromSuperview()
        progress = nil
        refresh.imagePosition = .imageOnly
    }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil, refreshDelay != nil { stopProgress() }
        super.viewWillMove(toWindow: newWindow)
    }
    @objc private func checkinTapped() { owner?.compact.onCheckin?() }
    func configure(_ tile: QuotaTile) {
        if let owner {
            let p = tile.item.provider
            let spent = ["trae","workbuddy","deepseek"].contains(p.id)
                ? UsageTracker.shared.todaySpent(for:p.id,identity:p.identity) : nil
            tile.configureDetails(cost:owner.overviewCost(for:p),spent:spent)
            tile.statusLink?.removeFromSuperview()
            tile.statusLink = nil
            if ["服务降级","服务故障"].contains(tile.item.note),
               QuotaPopoverViewController.serviceStatusURL(p.id) != nil {
                let link = NSButton(title:design == .claude && !tile.item.periodic ? "↗" : tile.item.note+" ↗",target:self,action:#selector(openStatus(_:)))
                link.isBordered = false
                link.font = .systemFont(ofSize:11)
                link.contentTintColor = Theme.warning
                link.alignment = .left
                if !tile.captions.isEmpty {
                    tile.positionStatus(link)
                } else if design == .claude {
                    link.frame = tile.item.periodic
                        ? NSRect(x:tile.frame.minX+56,y:tile.frame.minY+31,width:68,height:22)
                        : NSRect(x:tile.frame.maxX-27,y:tile.frame.minY+14,width:20,height:22)
                } else {
                    link.frame = NSRect(x:56,y:tile.frame.midY+1-tile.overflowHeight/2,width:68,height:22)
                }
                link.toolTip = p.serviceStatusDescription
                link.setAccessibilityLabel(tile.item.note + "，查看 " + tile.item.name + " 官方服务状态")
                tile.statusLink = link
                addSubview(link)
            }
        }
        let enabled = !tile.extraLines.isEmpty
        tile.target = enabled ? self : nil
        tile.action = enabled ? #selector(inspect(_:)) : nil
    }

    @objc private func openStatus(_ sender: NSButton) {
        if let tile = tiles.first(where:{ $0.statusLink === sender }) {
            owner?.compact.openServiceStatus(tile.item.provider.id)
        }
    }

    @objc private func inspect(_ sender:QuotaTile) {
        if sender.expanded { owner?.closeDetails() }
        else { owner?.showDetails(sender.item.provider.id) }
    }

    private func drag(_ id: String, to point:NSPoint, commit:Bool) {
        let p = convert(point, from:nil)
        let destination = tiles.firstIndex { $0.frame.contains(p) }
        for (i,tile) in tiles.enumerated() { tile.targeted = !commit && i == destination && tile.item.provider.id != id }
        guard commit, let destination, let source = tiles.firstIndex(where: { $0.item.provider.id == id }),
              destination != source else { return }
        var order = tiles.map { $0.item.provider.id }
        order.insert(order.remove(at:source),at:destination)
        owner?.compact.onReorder?(order)
    }

    func updateCheckin(_ text:String, detail:String, enabled:Bool) {
        guard checkin.isEnabled != enabled || checkin.toolTip != detail || checkin.attributedTitle.string != text else { return }
        checkin.isEnabled = enabled
        checkin.toolTip = detail
        checkin.setAccessibilityLabel(text)
        let style = NSMutableParagraphStyle()
        style.alignment = checkin.alignment
        let color = design == .glass && !enabled ? Theme.secondary : Theme.accent
        checkin.attributedTitle = NSAttributedString(string:text,attributes:[
            .font:NSFont.systemFont(ofSize:12,weight:.medium),.foregroundColor:color,.paragraphStyle:style
        ])
    }

    func updateStamp(_ date: Date?, offline: Bool, error: String?, refreshing: Bool) {
        if !refreshing, refreshDelay != nil { stopProgress() }
        if refresh.isEnabled == refreshing {
            refresh.isEnabled = !refreshing
            let title = refreshing ? "正在刷新…" : "立即刷新"
            refresh.setAccessibilityLabel(title)
            refresh.toolTip = title
        }
        let stale = offline || error != nil
        let stamp: String
        if offline { stamp = "离线 · 上次数据" }
        else if refreshing { stamp = "正在刷新…" }
        else if error != nil { stamp = "刷新失败 · 上次数据" }
        else if let date {
            let c = Calendar.current.dateComponents([.hour,.minute,.second],from:date)
            stamp = String(format:"更新于 %02d:%02d:%02d",c.hour ?? 0,c.minute ?? 0,c.second ?? 0)
        } else { stamp = "更新时间未知" }
        guard stamp != timestamp.text || stale != timestamp.stale else { return }
        timestamp.text = stamp
        timestamp.stale = stale
        timestamp.needsDisplay = true
        setAccessibilityLabel("额度概览，"+stamp)
    }

    private func decorate(_ frame: NSRect, draw: @escaping (NSRect) -> Void) {
        let decoration = QuotaDecoration(frame:frame)
        decoration.paintContent = draw
        decoration.setAccessibilityElement(false)
        addSubview(decoration)
    }
}
