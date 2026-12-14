import AppKit

/// Full-size overview and the existing paginated layout for short displays.
final class QuotaPanelController: NSViewController {
    let compact: QuotaPopoverViewController
    private let service: QuotaService
    private var overview: QuotaOverview?
    private var details: NSView?
    private var inspected: ProviderStatus?
    private var last: QuotaSnapshot?
    private var error: String?
    private var refreshing = false
    private var offline = false
    private var visible = false
    private var checkin = (text:"一键签到",detail:"",enabled:true)
    var availableHeight: CGFloat = 720
    var onPreferredContentSizeChange: ((NSSize) -> Void)?

    init(service: QuotaService) {
        self.service = service
        compact = QuotaPopoverViewController(service:service)
        super.init(nibName:nil,bundle:nil)
        addChild(compact)
        compact.onPreferredContentSizeChange = { [weak self] size in
            guard let self, self.compact.isViewLoaded, self.compact.view.superview != nil else { return }
            self.resize(size)
        }
    }

    required init?(coder:NSCoder) { fatalError() }

    override func loadView() {
        let root = ThemedRootView(frame:NSRect(x:0,y:0,width:380,height:520))
        root.onAppearanceChange = { [weak self] in
            guard let self, let panel = self.overview, panel.dark != Theme.isDark() else { return }
            self.refreshAppearance()
        }
        view = root
        preferredContentSize = view.frame.size
    }

    private func resize(_ size:NSSize) {
        view.setFrameSize(size)
        preferredContentSize = size
        onPreferredContentSizeChange?(size)
    }

    func setPanelVisible(_ value:Bool) {
        visible = value
        if compact.isViewLoaded { compact.setPanelVisible(value && overview == nil) }
        if !value {
            closeDetails()
            overview?.removeFromSuperview()
            overview = nil
            last = nil
        }
    }

    func refreshAppearance() {
        if let last {
            update(snapshot:last,error:error,isRefreshing:refreshing,isOffline:offline,force:true)
        } else if compact.isViewLoaded { compact.refreshAppearance() }
    }

    func updateCheckin(status:String, detail:String, done:Bool, running:Bool) {
        compact.updateCheckin(status:status,detail:detail,done:done,running:running)
        let count = ["workbuddy","trae"].filter { CheckinService.result(for:$0,in:service.config) == "已签到" }.count
        let finished = count > 0 ? "✓  今日已签到 \(count) 项" : "今日签到已处理"
        let ready = status.contains("失败") ? "签到失败 · 重试" : "一键签到"
        let text = running ? "签到中…" : done ? finished : ready
        let changed = checkin.text != text
        checkin = (text,detail,!done && !running)
        overview?.updateCheckin(text,detail:detail,enabled:checkin.enabled)
        if changed, let id = inspected?.id, let p = last?.provider(withID:id) { inspect(p) }
    }

    func update(snapshot:QuotaSnapshot?, error:String?, isRefreshing:Bool, isOffline:Bool = false, force:Bool = false) {
        last = snapshot ?? (isRefreshing && !isOffline ? last : nil)
        self.error = error
        refreshing = isRefreshing
        offline = isOffline
        let providers = last.map(compact.orderedProviders) ?? []
        if !force, let overview, overview.design == Theme.design, overview.dark == Theme.isDark(),
           overview.frame.height <= availableHeight, overview.matches(providers) {
            overview.updateStamp(last?.updatedDate,offline:isOffline,error:error,refreshing:isRefreshing)
            if let id = inspected?.id, let provider = providers.first(where:{ $0.id == id }),
               inspected != provider {
                inspect(provider)
            }
            return
        }
        let selected = inspected?.id
        closeDetails()
        overview?.removeFromSuperview()
        overview = QuotaOverview(providers:providers,height:availableHeight,owner:self)
        if let overview {
            if compact.isViewLoaded {
                compact.setPanelVisible(false)
                compact.view.removeFromSuperview()
            }
            resize(overview.frame.size)
            view.addSubview(overview)
            overview.updateStamp(last?.updatedDate,offline:isOffline,error:error,refreshing:isRefreshing)
            overview.updateCheckin(checkin.text,detail:checkin.detail,enabled:checkin.enabled)
            if let p = providers.first(where:{ $0.id == selected }) { inspect(p) }
        } else {
            if compact.view.superview == nil {
                view.addSubview(compact.view)
                compact.view.autoresizingMask = [.width,.height]
            }
            compact.availableHeight = availableHeight
            compact.refreshAppearance()
            compact.update(snapshot:last,error:error,isRefreshing:isRefreshing,isOffline:isOffline)
            if visible { compact.setPanelVisible(true) }
            resize(compact.preferredContentSize)
            compact.view.frame = view.bounds
        }
    }

    func expandForSnapshot(_ id:String) { showDetails(id) }

    func showDetails(_ id:String) {
        if overview == nil { compact.expandForSnapshot(id) }
        else if let provider = last?.provider(withID:id) { inspect(provider) }
    }

    func inspect(_ p:ProviderStatus) {
        guard let overview else { return }
        closeDetails()
        inspected = p
        let backdrop = NSButton(title:"",target:self,action:#selector(dismissInspector))
        backdrop.frame = view.bounds
        backdrop.isBordered = false
        backdrop.wantsLayer = true
        backdrop.layer?.backgroundColor = NSColor.black.withAlphaComponent(0.24).cgColor
        backdrop.setAccessibilityLabel("关闭详情")
        let row = ProviderRowView(provider:p,expanded:true,inspecting:true,onToggle:{ [weak self] in self?.dismissInspector() },
            todaySpent:UsageTracker.shared.todaySpent(for:p.id,identity:p.identity),
            checkinDone:CheckinService.result(for:p.id,in:service.config) == "已签到",
            checkinStreak:service.config.int("checkin.workbuddyStreak",default:0),
            costText:compact.resolvedCostText(for:p),
            onConfigure:{ [weak self] in self?.compact.onConfigure?(p.id) },
            onCheckin:{ [weak self] in self?.compact.onCheckin?() },
            onStatus:{ [weak self] in self?.compact.openServiceStatus(p.id) })
        row.showsSeparator = false
        let content = NSView()
        content.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo:content.leadingAnchor,constant:10),
            row.topAnchor.constraint(equalTo:content.topAnchor,constant:6),
            row.widthAnchor.constraint(equalToConstant:344),
            row.bottomAnchor.constraint(equalTo:content.bottomAnchor,constant:-6)
        ])
        let height = ceil(content.fittingSize.height)
        content.setFrameSize(NSSize(width:364,height:height))
        let surface = ThemedSurfaceView(frame:NSRect(x:8,y:8,width:364,height:min(view.bounds.height-16,height)))
        surface.wantsLayer = true
        surface.layer?.cornerRadius = 14
        surface.layer?.masksToBounds = true
        surface.surfaceColor = Theme.surface
        if height > surface.bounds.height {
            let scroll = NSScrollView(frame:surface.bounds)
            scroll.drawsBackground = false
            scroll.hasVerticalScroller = true
            scroll.scrollerStyle = .overlay
            scroll.documentView = content
            surface.addSubview(scroll)
            content.scroll(NSPoint(x:0,y:height-scroll.contentSize.height))
        } else { surface.addSubview(content) }
        let layer = NSView(frame:view.bounds)
        layer.addSubview(backdrop)
        layer.addSubview(surface)
        view.addSubview(layer)
        overview.setAccessibilityHidden(true)
        details = layer
        view.window?.makeFirstResponder(row.toggleButton)
        QuotaMotion.reveal(surface,duration:QuotaMotion.standard,offset:6)
    }

    @objc private func dismissInspector() { closeDetails() }

    @discardableResult func closeDetails() -> Bool {
        guard let details else { return false }
        details.removeFromSuperview()
        self.details = nil
        overview?.setAccessibilityHidden(false)
        if let tile = overview?.tiles.first(where:{ $0.item.provider.id == inspected?.id }) {
            view.window?.makeFirstResponder(tile)
        }
        inspected = nil
        return true
    }
}
