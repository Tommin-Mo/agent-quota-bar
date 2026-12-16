import AppKit

/// Full-size overview and the existing paginated layout for short displays.
final class QuotaPanelController: NSViewController {
    let compact: QuotaPopoverViewController
    private let service: QuotaService
    private var overview: QuotaOverview?
    private var details: NSView?
    private var overflow: NSScrollView?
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
        root.wantsLayer = true
        root.layer?.cornerRadius = 18
        root.layer?.masksToBounds = true
        view = root
        preferredContentSize = view.frame.size
    }

    // Reusing an ordered-out panel caused a large graphics allocation on its second show.
    // Keep the controller (including paging state), but scope the window to one presentation.
    func makePanel() -> NSPanel {
        let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel],
                            backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        panel.animationBehavior = .none
        panel.level = .popUpMenu
        panel.isFloatingPanel = true
        panel.hidesOnDeactivate = false
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        panel.contentViewController = self
        return panel
    }

    func dismissPanel(_ panel: NSPanel) {
        if QuotaMotion.reducesMotion { panel.animationBehavior = .none }
        panel.orderOut(nil)
        setPanelVisible(false)
        panel.contentViewController = nil
        panel.close()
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
           overview.collapsedHeight <= availableHeight, overview.updateReadings(providers) {
            if details != nil { fitOverview(overview) }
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

    // Legacy snapshots have no cost field. Never run the SQLite helper on the
    // main thread or make an empty disclosure while waiting for it.
    private var displayedLines: [String] = []
    private var localCost: String?
    private var loadingCost = false
    func overviewCost(for p: ProviderStatus) -> String? {
        if p.cost != nil || compact.providerCostTextProvider != nil { return compact.resolvedCostText(for:p) }
        guard p.id == CostStore.openCodeProviderID, p.isUsable,
              service.config.bool("providers.opencode.costEnabled",default:true),
              CostStore.shared.databaseAvailable() else { return nil }
        if !loadingCost {
            loadingCost = true
            DispatchQueue.global(qos:.utility).async { [weak self] in
                let result = CostStore.shared.summaryText(for:p)
                DispatchQueue.main.async { [weak self] in
                    guard let self else { return }
                    defer { self.loadingCost = false }
                    guard result != self.localCost else { return }
                    self.localCost = result
                    guard let overview = self.overview,
                          let tile = overview.tiles.first(where:{ $0.item.provider.id == p.id }),
                          tile.item.provider.cost == nil else { return }
                    overview.configure(tile)
                    if self.inspected?.id == p.id { self.inspect(tile.item.provider) }
                }
            }
        }
        return localCost
    }

    private func showDetailsContent(_ tile: QuotaTile, in overview: QuotaOverview, updating: Bool) {
        let p = tile.item.provider
        guard !tile.extraLines.isEmpty else {
            if updating { closeDetails() }
            return
        }
        let unchanged = updating && displayedLines == tile.extraLines && inspected?.status == p.status
        inspected = p
        if unchanged { return }
        displayedLines = tile.extraLines
        let stack = NSStackView()
        stack.identifier = .init("quota-supplement")
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        stack.edgeInsets = NSEdgeInsets(top:0,left:0,bottom:12,right:0)
        let inset: CGFloat = overview.design == .claude ? 20 : overview.design == .glass ? 47 : 56
        let width = tile.frame.width-inset-(overview.design == .glass ? 11 : 20)
        for line in tile.extraLines {
            let field = wrappingLabel(line,size:12,color:Theme.secondary,width:width)
            stack.addArrangedSubview(field)
            field.widthAnchor.constraint(equalToConstant:width).isActive = true
        }
        if p.status == "error" || p.status == "unconfigured" {
            if p.id == "doubao", p.error?.contains("屏幕录制") == true {
                stack.addArrangedSubview(NSStackView(views:[
                    ClosureButton(title:"读取权限…",onTap:DoubaoQuota.openPermissions),
                    ClosureButton(title:"重启 App",onTap:DoubaoQuota.relaunch)
                ]))
            } else if let info = ProviderRegistry.provider(withID:p.id) {
                stack.addArrangedSubview(ClosureButton(title:info.supportsMultipleAccounts ? "账户管理" : "配置") { [weak self] in
                    self?.compact.onConfigure?(p.id)
                })
            }
        }
        let height = ceil(stack.fittingSize.height)
        stack.frame = NSRect(x:tile.frame.minX+inset,y:tile.detailTop,width:width,height:height)
        details?.removeFromSuperview()
        overview.setDetailHeight(height,for:tile,animated:!updating)
        overview.addSubview(stack)
        details = stack
        fitOverview(overview)
        if !updating { QuotaMotion.reveal(stack,offset:-4,initial:0) }
    }

    private func inspect(_ p:ProviderStatus) {
        guard let overview, let tile = overview.tiles.first(where: { $0.item.provider.id == p.id }) else { return }
        let updating = inspected?.id == p.id
        if !updating && tile.extraLines.isEmpty { return }
        if !updating { closeDetails() }
        showDetailsContent(tile,in:overview,updating:updating)
    }

    private func fitOverview(_ overview: QuotaOverview) {
        let size = NSSize(width:overview.frame.width,height:min(availableHeight,overview.frame.height))
        if view.frame.size != size { resize(size) }
        if overview.frame.height > size.height {
            if let overflow {
                overflow.frame = view.bounds
            } else {
                let scroll = NSScrollView(frame:view.bounds)
                scroll.drawsBackground = false
                scroll.scrollerStyle = .overlay
                scroll.hasVerticalScroller = true
                scroll.documentView = overview
                view.addSubview(scroll)
                overflow = scroll
            }
        } else if let overflow {
            overflow.documentView = nil
            overflow.removeFromSuperview()
            self.overflow = nil
            view.addSubview(overview)
        }
    }

    @discardableResult func closeDetails() -> Bool {
        guard let details else { return false }
        details.removeFromSuperview()
        self.details = nil
        displayedLines = []
        if let overview, let tile = overview.tiles.first(where:{ $0.item.provider.id == inspected?.id }) {
            overview.setDetailHeight(nil,for:tile,animated:visible)
            fitOverview(overview)
        }
        inspected = nil
        return true
    }
}
