import Foundation

/// 只在下次采集到期时唤醒。DeepSeek 的余额差值采样不推迟其他服务的全量更新。
struct RefreshSchedule {
    private(set) var full = Date.distantPast
    private(set) var balance = Date.distantPast

    var next: Date { min(full, balance) }

    mutating func record(at now: Date, fullRefresh: Bool, seconds: Int, balanceEnabled: Bool) {
        let interval = TimeInterval(max(30, seconds))
        if fullRefresh { full = now.addingTimeInterval(interval) }
        balance = balanceEnabled ? now.addingTimeInterval(min(60, interval)) : .distantFuture
    }
}

final class RefreshScheduler {
    private let service: QuotaService
    private var timer: Timer?
    private var schedule = RefreshSchedule()
    private var offline = false

    init(service: QuotaService) {
        self.service = service
    }

    deinit { timer?.invalidate() }

    func start() {
        if timer == nil { refreshNow() }
    }

    func refreshNow() { refresh(full: true) }
    func refreshOnOpen() {
        // Opening and closing a panel repeatedly should not restart all collectors.
        guard !service.fullRefreshInFlight, !offline,
              schedule.full <= Date() || service.snapshot == nil || service.errorMessage != nil else { return }
        refreshNow()
    }

    func intervalsChanged() { refreshNow() }

    func setOffline(_ value: Bool) {
        guard value != offline else { return }
        offline = value
        arm()
    }

    private func arm() {
        timer?.invalidate()
        let next = offline ? Date().addingTimeInterval(30) : schedule.next
        let timer = Timer(fire: next, interval: 0, repeats: false) { [weak self] _ in
            guard let self else { return }
            self.refresh(full: self.offline || self.schedule.full <= Date())
        }
        timer.tolerance = 1
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    private func refresh(full: Bool) {
        let enabled = service.config.bool("providers.deepseek.enabled", default: true)
        schedule.record(at: Date(), fullRefresh: full, seconds: service.config.refreshSeconds, balanceEnabled: enabled)
        arm()
        // QuotaService coalesces overlapping work and gives a queued full refresh priority.
        if full || enabled { service.refresh(only: full ? nil : "deepseek") }
    }
}
