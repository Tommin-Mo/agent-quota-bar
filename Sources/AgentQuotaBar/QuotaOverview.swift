import AppKit

// Display coordinates are in points, measured from the top of the panel.
private func paint(_ rect: NSRect, _ color: NSColor, _ radius: CGFloat = 0) {
    color.setFill()
    NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
}

@discardableResult
private func line(_ value: String, _ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ size: CGFloat,
                  _ color: NSColor = Theme.text, _ weight: NSFont.Weight = .regular,
                  _ alignment: NSTextAlignment = .left, face: String? = nil) -> CGFloat {
    let font = face.flatMap { NSFont(name: $0, size: size) } ?? NSFont.systemFont(ofSize: size, weight: weight)
    let style = NSMutableParagraphStyle()
    style.alignment = alignment
    style.lineBreakMode = .byTruncatingTail
    let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color, .paragraphStyle: style]
    let extent = (value as NSString).size(withAttributes: attributes)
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

struct QuotaReadout {
    let provider: ProviderStatus
    let windows: [QuotaMetric]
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
        if !p.isUsable { note = p.connection.title }
        else if p.cached == true { note = "缓存" }
        else if let status = p.serviceStatus, status != "ok" { note = status == "outage" ? "服务故障" : "服务降级" }
        else if windows.isEmpty, let risk = p.lowestWindow, p.riskTier <= 2 { note = risk.label + " " + p.valueText(risk) }
        else { note = "" }
        value = !p.isUsable ? "—" : p.displayPrimaryValue.isEmpty ? "未知" : p.displayPrimaryValue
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

final class QuotaTile: NSButton {
    let item: QuotaReadout
    let windows: [QuotaMetric]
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
        logoSize = item.provider.id == "opencode" ? 34 : 28
        let tint = design == .glass || design == .claude ? Theme.text : Theme.accent
        logo = ProviderLogo.image(for:item.provider.id, size:logoSize, color:tint.resolvedForAppearance())
        super.init(frame: frame)
        title = ""
        isBordered = false
        identifier = .init("quota-" + item.provider.id)
        setAccessibilityLabel(item.summary)
        toolTip = item.summary + "\n点按查看详情，拖动调整顺序"
    }
    required init?(coder:NSCoder) { fatalError() }

    override func mouseDown(with event: NSEvent) {
        guard let window else { return }
        let start = event.locationInWindow
        var dragging = false
        highlight(true)
        defer { highlight(false) }
        while let next = window.nextEvent(matching:[.leftMouseDragged, .leftMouseUp, .keyDown]) {
            if next.type == .keyDown {
                if next.keyCode == 53 { reorder?(.init(x:-1,y:-1),false); return }
                continue
            }
            let pt = next.locationInWindow
            dragging = dragging || hypot(pt.x-start.x,pt.y-start.y) > 4
            if dragging { reorder?(pt,next.type == .leftMouseUp) }
            if next.type == .leftMouseUp {
                if !dragging && bounds.contains(convert(pt, from:nil)) { _ = sendAction(action, to:target) }
                return
            }
        }
    }

    private func mark(_ x: CGFloat, _ y: CGFloat, limit: CGFloat) {
        let box = NSRect(x:x+14-logoSize/2,y:y-logoSize/2,width:logoSize,height:logoSize)
        if let logo { logo.draw(in:box, from:.zero, operation:.sourceOver, fraction:1, respectFlipped:true, hints:nil) }
        else { line(String(item.name.prefix(1)),x,y,28,20,Theme.accent,.bold,.center) }
        let clay = design == .claude
        let dy: CGFloat = !item.note.isEmpty && !clay ? 8 : 0
        let nameX = x+37
        let width = limit-nameX-(clay && !item.note.isEmpty ? (item.note == "服务降级" ? 19 : 50) : 0)
        let extent = line(item.name,nameX,y-dy,width,clay ? 16 : 14.5,Theme.text,.semibold,face:clay ? "Georgia" : nil)
        if !item.note.isEmpty {
            let tone = design == .glass || item.provider.cached == true ? Theme.secondary : Theme.warning
            if clay {
                let label = item.note == "服务降级" ? "ⓘ" : item.note
                line(label,nameX+extent+5,y,max(0,limit-nameX-extent-5),11,tone)
            } else {
                line(item.note,nameX,y+12,width,11,tone)
            }
        }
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

    override func draw(_ dirtyRect: NSRect) {
        if isHighlighted || targeted { paint(bounds.insetBy(dx:5,dy:2),Theme.accent.withAlphaComponent(targeted ? 0.18 : 0.08),10) }
        let x: CGFloat = design == .glass ? 11 : 20
        let mid = bounds.midY
        if !item.periodic {
            let clay = design == .claude
            mark(x,clay ? 25 : mid,limit:clay ? bounds.width-6 : design == .ink ? 160 : 187)
            let color = item.provider.cached == true ? Theme.secondary : QuotaStyle.creditColor(for:item.provider) ?? Theme.text
            if design == .ink {
                let code = item.provider.creditMetric?.currency ?? ""
                line(code.isEmpty ? item.unit : code == "CNY" ? "人民币" : code,163,mid,65,12,Theme.secondary)
            }
            let unit = design == .ink ? "" : item.unit
            let size: CGFloat = item.value.count > 9 ? 14 : clay ? 19 : 17
            let unitWidth: CGFloat = unit.isEmpty ? 0 : 31
            let right = bounds.width-x
            let start: CGFloat = clay ? 57 : design == .ink ? 225 : 190
            let y = clay ? 59 : mid
            let span = line(item.value,start,y,(clay ? bounds.width-6 : right)-start-unitWidth,size,color,.semibold,clay ? .left : .right)
            line(unit,clay ? start+span+5 : right-unitWidth+5,y+1,28,11,Theme.secondary)
            return
        }
        let extra: CGFloat = windows.count > 3 && design != .ink ? 18 : 0
        let center = mid-extra/2
        mark(x,design == .claude ? 30 : center,limit:design == .claude ? bounds.width-6 : 149)
        switch design {
        case .original:
            if windows.count == 1 {
                let m = windows[0]
                let left: CGFloat = 156
                let width = bounds.width - left - 18
                line(m.label,left,center-6,width-68,13,Theme.secondary,.medium)
                line(amount(m),left+width-68,center-6,68,17,tone(m),.semibold,.right)
                track(m,left,center+13,width)
                break
            }
            let visible = windows.prefix(3)
            let width = 222 / CGFloat(visible.count)
            for (i,m) in visible.enumerated() {
                let cx = 148 + CGFloat(i)*width
                if !usesSharedHeader { line(m.label,cx,center-20,width,11,Theme.secondary,.regular,.center) }
                line(amount(m),cx,center+(usesSharedHeader ? -6 : 0),width,17,tone(m),.semibold,.center)
                track(m,cx+8,center+(usesSharedHeader ? 13 : 17),width-16)
            }
        case .ink:
            for (i,m) in windows.enumerated() {
                let y = center+(CGFloat(i)-CGFloat(windows.count-1)/2)*22
                line(m.label,163,y,53,12,Theme.secondary)
                track(m,217,y,81)
                line(amount(m),300,y,60,15,tone(m),.semibold,.right)
            }
        case .glass:
            let m = windows[0], point = NSPoint(x:201,y:center)
            for f in [CGFloat(1), fraction(m)] {
                if f == 0 { continue }
                let arc = NSBezierPath()
                arc.appendArc(withCenter:point,radius:29,startAngle:-90,endAngle:-90+360*f,clockwise:false)
                arc.lineWidth = 4
                arc.lineCapStyle = .round
                (f == 1 && fraction(m) < 1 ? Theme.separator : tone(m,track:true)).setStroke()
                arc.stroke()
            }
            line(amount(m),170,center-6,62,15,tone(m),.semibold,.center)
            line(m.label,176,center+10,50,10.5,Theme.secondary,.regular,.center)
            if windows.count == 1 {
                line(m.detail ?? item.provider.quotaSubtitle,241,center,109,11,Theme.secondary,.medium,.right)
            }
            for (i,n) in windows.dropFirst().prefix(2).enumerated() {
                let y = center + (windows.count == 2 ? 0 : CGFloat(i)*24-12)
                line(n.label,240,y,39,11.5,Theme.secondary)
                track(n,279,y,32)
                line(amount(n),312,y,39,12,tone(n),.semibold,.right)
            }
        case .claude:
            let m = windows[0]
            let width = bounds.width-40
            let primary = amount(m)
            let numberColor = QuotaSeverity.from(remaining:m.remainingPercent) == .tight && !QuotaStyle.hasCustomColors ? Theme.text : tone(m)
            let span = line(primary,20,84,90,primary.count > 4 ? 26 : 33,numberColor,.medium,face:"Georgia")
            line(m.label + (m.remainingPercent == 0 ? "用尽" : "剩余"),25+span,87,width-span-2,11,tone(m))
            for i in 0..<25 {
                let step = width/25
                let r = NSRect(x:20+CGFloat(i)*step,y:111,width:step-2,height:12)
                paint(r,Theme.separator)
                let progress = min(1,max(0,25*fraction(m)-CGFloat(i)))
                paint(NSRect(x:r.minX,y:r.minY,width:r.width*progress,height:r.height),tone(m,track:true))
            }
            if windows.count == 1 { line(m.detail ?? item.provider.quotaSubtitle,20,149,width,11.5,Theme.secondary) }
            for (i,n) in windows.dropFirst().prefix(2).enumerated() {
                let y = 148+CGFloat(i)*26
                line(n.label+"剩余",20,y,width-55,11.5,Theme.secondary)
                line(amount(n),20,y,width,13,tone(n),.semibold,.right)
            }
        }
        if extra > 0 {
            let other = windows.dropFirst(3).map { $0.label+" "+amount($0) }.joined(separator:" · ")
            line(other,20,bounds.height-13,bounds.width-40,11,Theme.secondary,.medium,.right)
        }
    }
}

final class QuotaOverview: NSView {
    override var isFlipped: Bool { true }
    let design = Theme.design
    let dark = Theme.isDark()
    private var bands: [(NSRect,String,[String])] = []
    private var groups: [NSRect] = []
    private var rules: [NSRect] = []
    private let checkin = NSButton()
    private var refresh: NSButton!
    private var stamp = ""
    private var stale = false
    private weak var owner: QuotaPanelController?
    private(set) var tiles: [QuotaTile] = []

    func matches(_ providers: [ProviderStatus]) -> Bool {
        guard providers.count == tiles.count else { return false }
        return zip(tiles,providers).allSatisfy { tile, provider in
            var prior = tile.item.provider
            if prior.cached != true { prior.sampledAt = provider.sampledAt }
            return prior == provider
        }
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
                let h: CGFloat = clay ? 46 : 36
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
                    if ink { base = max(58,CGFloat(rows[index].windows.count)*22+14) }
                    else { base = (clay ? 199 : 80) + (extras > 0 ? 18 : 0) }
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
        for (item,r,usesSharedHeader) in plans {
            let tile = QuotaTile(item:item, frame:r, usesSharedHeader:usesSharedHeader)
            tile.target = self
            tile.action = #selector(inspect(_:))
            tile.reorder = { [weak self] point, commit in self?.drag(item.provider.id,to:point,commit:commit) }
            tiles.append(tile)
            addSubview(tile)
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
    }

    required init?(coder:NSCoder) { fatalError() }
    @objc private func historyTapped() { owner?.compact.onHistory?() }
    @objc private func settingsTapped() { owner?.compact.onOpenSettings?() }
    @objc private func themeTapped() { owner?.compact.onToggleAppearance?() }
    @objc private func refreshTapped() { owner?.compact.onRefresh?() }
    @objc private func checkinTapped() { owner?.compact.onCheckin?() }
    @objc private func inspect(_ sender:QuotaTile) { owner?.showDetails(sender.item.provider.id) }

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
        refresh.isEnabled = !refreshing
        stale = offline || error != nil
        if offline { stamp = "离线 · 上次数据" }
        else if refreshing { stamp = "正在刷新…" }
        else if error != nil { stamp = "刷新失败 · 上次数据" }
        else if let date {
            let c = Calendar.current.dateComponents([.hour,.minute,.second],from:date)
            stamp = String(format:"更新于 %02d:%02d:%02d",c.hour ?? 0,c.minute ?? 0,c.second ?? 0)
        } else { stamp = "更新时间未知" }
        setAccessibilityLabel("额度概览，"+stamp)
        needsDisplay = true
    }

    override func draw(_ dirtyRect:NSRect) {
        paint(bounds,Theme.background)
        let clay = design == .claude, ink = design == .ink
        let bottom = bounds.height
        if design == .glass {
            NSGradient(starting:Theme.accent.withAlphaComponent(0), ending:Theme.accent.withAlphaComponent(0.12))?
                .draw(in:NSRect(x:0,y:0,width:380,height:62),angle:0)
        }
        line(ink ? "额度账簿" : "额度概览",20,32,148,ink || clay ? 21 : 18,Theme.text,.bold,
             face:ink || clay ? "Songti SC Bold" : nil)
        if ink {
            paint(NSRect(x:114,y:22,width:20,height:20),Theme.hex(0xB3422F),4)
            line("余",114,32,20,14,.white,.medium,.center,face:"Songti SC")
            QuotaLandscape.draw(in:NSRect(x:0,y:bottom-75,width:380,height:75),dark:dark,accent:Theme.accent,paper:Theme.background)
        }
        if clay {
            for y in [65,bottom-60] { paint(NSRect(x:20,y:y,width:340,height:1),Theme.separator) }
        }
        for rect in groups { paint(rect,Theme.surface,17) }
        for rect in rules { paint(rect,Theme.separator) }
        for (r,heading,columns) in bands {
            if design == .original || ink { paint(r,Theme.accent.withAlphaComponent(0.065)) }
            if clay { paint(NSRect(x:98,y:r.midY,width:262,height:1),Theme.separator) }
            if ink {
                line("服务",20,r.midY,100,12,Theme.secondary,.semibold)
                line("周期 / 单位",163,r.midY,102,12,Theme.secondary,.semibold)
                line("剩余",306,r.midY,54,12,Theme.secondary,.semibold,.right)
            } else {
                line(heading,20,r.midY,110,12,Theme.secondary,.semibold)
                for (i,label) in columns.enumerated() {
                    let w = 222 / CGFloat(columns.count)
                    line(label,148+CGFloat(i)*w,r.midY,w,12,Theme.secondary,.semibold,.center)
                }
            }
        }
        line(stamp,clay ? 168 : 20,clay ? 33 : bottom-22,155,11.5,stale ? Theme.warning : ink ? Theme.text : Theme.secondary,
             .medium,clay ? .right : .left)
    }
}
