import Foundation

/// 每日自动签到：只处理 Trae + WorkBuddy。豆包只做额度监控，不参与签到。
/// 由 App 启动时和每 15 分钟的定时器触发；同一天成功后不再重复。
final class CheckinService {
    private let service: QuotaService
    private var running = false
    var onUpdate: (() -> Void)?
    var onRequestRefresh: (() -> Void)?

    init(service: QuotaService) {
        self.service = service
        migrateLegacyDoubaoState()
    }

    /// 豆包签到已移除；清掉旧结果，避免设置页残留“豆包失败/无签到”。
    private func migrateLegacyDoubaoState() {
        var changed = false
        if !config.string("checkin.results.doubao").isEmpty {
            config.set("checkin.results.doubao", "")
            changed = true
        }
        let summary = config.string("checkin.lastSummary")
        if summary.contains("豆包") {
            let parts = summary.components(separatedBy: " · ").filter { !$0.contains("豆包") }
            config.set("checkin.lastSummary", parts.joined(separator: " · "))
            changed = true
        }
        let detail = config.string("checkin.lastDetail")
        if detail.contains("豆包") {
            let parts = detail.components(separatedBy: " · ").filter { !$0.contains("豆包") }
            config.set("checkin.lastDetail", parts.joined(separator: " · "))
            changed = true
        }
        if changed { try? config.save() }
    }

    private var config: ConfigStore { service.config }

    var isAutoEnabled: Bool {
        config.bool("checkin.auto", default: true)
    }

    var scheduledHour: Int {
        min(23, max(0, config.int("checkin.hour", default: 9)))
    }

    /// Keep the existing retry cadence, skipping ticks that cannot check in.
    static func nextCheck(at now: Date, hour: Int, completed: Bool, calendar: Calendar = .current) -> Date {
        let retry = now.addingTimeInterval(15 * 60)
        guard (0...23).contains(hour), completed || calendar.component(.hour, from: now) < hour,
              let day = calendar.date(byAdding: .day, value: completed ? 1 : 0, to: calendar.startOfDay(for: now)),
              let due = calendar.date(bySettingHour: hour, minute: 0, second: 0, of: day) else { return retry }
        // The hourly LaunchAgent gets the first chance at the scheduled hour.
        return max(retry, due.addingTimeInterval(60))
    }

    var hasCheckedInToday: Bool {
        guard config.string("checkin.lastDate") == Self.todayKey else { return false }
        // 同一天可能先成功、后手动重试失败；失败摘要不能算“已完成”。
        guard !config.string("checkin.lastSummary").contains("失败") else { return false }
        return true
    }

    static func result(for id: String, in config: ConfigStore) -> String {
        guard config.string("checkin.resultDate") == todayKey else { return "待签到" }
        switch config.string("checkin.results.\(id)") {
        case "ok", "already": return "已签到"
        case "inactive": return "无签到"
        case "failed": return "签到失败"
        default: return "待签到"
        }
    }

    var isRunning: Bool { running }

    var statusText: String {
        if running { return "签到中…" }
        let rawSummary = config.string("checkin.lastSummary")
        let summary = rawSummary.contains("\n") || rawSummary.count > 180
            ? "签到失败，请重试"
            : rawSummary
        if hasCheckedInToday {
            return summary.isEmpty ? "未返回签到结果" : summary
        }
        if summary.contains("失败") {
            return summary
        }
        return "今日待签到"
    }

    var detailText: String {
        guard isAutoEnabled else { return "自动签到已关闭" }
        if hasCheckedInToday { return "明天自动继续" }
        return "每日 \(String(format: "%02d:00", scheduledHour)) 自动签到"
    }

    /// 后台 LaunchAgent 也会签到并写配置；定时判断前先把磁盘状态读回来。
    func refreshFromDisk() {
        config.reload()
    }

    func runIfNeeded() {
        guard LaunchAgentInstaller.ownsBackgroundTasks else { return }
        config.reload()
        guard isAutoEnabled, !running, !hasCheckedInToday else { return }
        let hour = Calendar.current.component(.hour, from: Date())
        guard hour >= scheduledHour else { return }
        if let last = FlexibleDateParser.date(from: config.string("checkin.lastAttempt")),
           Date().timeIntervalSince(last) < 30 * 60 {
            return
        }
        runNow(manual: false)
    }

    func runNow(manual: Bool, completion: ((CheckinReport) -> Void)? = nil) {
        guard !running else { return }
        running = true
        onUpdate?()
        config.set("checkin.lastAttempt", Self.iso.string(from: Date()))
        try? config.save()

        service.runCheckin { [weak self] result in
            guard let self else { return }
            self.running = false
            switch result {
            case .success(let report):
                let parts = report.results.map { item -> String in
                    let name = item.provider == "trae" ? "Trae" : "WorkBuddy"
                    switch item.status {
                    case "ok":
                        let points = item.points.map { " +\(Int($0))" } ?? ""
                        return "\(name)\(points)"
                    case "already":
                        return "\(name) 已签"
                    default:
                        return "\(name) 失败"
                    }
                }
                let summary = parts.joined(separator: " · ")

                if let workbuddy = report.results.first(where: { $0.provider == "workbuddy" }),
                   let streak = workbuddy.streak {
                    self.config.set("checkin.workbuddyStreak", streak)
                }
                let results = Dictionary(report.results.map { ($0.provider, $0.status) }, uniquingKeysWith: { _, new in new })
                let detail = report.results.map { item in
                    let name = item.provider == "trae" ? "Trae" : "WorkBuddy"
                    return name + "：" + item.message
                }.joined(separator: " · ")
                self.config.set("checkin.lastDetail", detail)
                self.config.set("checkin.results", results)
                self.config.set("checkin.resultDate", Self.todayKey)
                let incomplete = report.results.isEmpty || report.results.contains { !["ok", "already"].contains($0.status) }
                if !incomplete {
                    self.config.set("checkin.lastDate", Self.todayKey)
                }
                self.config.set("checkin.lastSummary", summary.isEmpty ? "未返回签到结果" : summary)
                try? self.config.save()
                self.onUpdate?()
                if !incomplete || manual {
                    if let onRequestRefresh = self.onRequestRefresh {
                        onRequestRefresh()
                    } else {
                        self.service.refresh()
                    }
                }
                completion?(report)
            case .failure(let error):
                let firstLine = error.localizedDescription
                    .split(separator: "\n")
                    .first { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
                    .map(String.init) ?? "未知错误"
                let message = String(firstLine.prefix(160))
                self.config.set("checkin.lastSummary", "签到失败：\(message)")
                self.config.set("checkin.lastDetail", "签到失败：" + message)
                try? self.config.save()
                self.onUpdate?()
                completion?(CheckinReport(results: []))
            }
        }
    }

    private static var todayKey: String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"
        return formatter.string(from: Date())
    }

    private static let iso: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        return formatter
    }()
}
