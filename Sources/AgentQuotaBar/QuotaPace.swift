import Foundation

/// 用量相对周期时间进度的节奏。算法参考 CC Switch 的 quotaPace：
/// 比较「已用百分比」与「周期已过时间百分比」，而不是只看剩余值。
enum QuotaPaceStatus: String {
    case behind
    case onPace
    case ahead
    case fast

    var title: String {
        switch self {
        case .behind: return "宽裕"
        case .onPace: return "正常"
        case .ahead: return "偏快"
        case .fast: return "极快"
        }
    }
}

struct QuotaPace {
    let status: QuotaPaceStatus
    let usedPercent: Double
    let elapsedPercent: Double

    /// 主额度窗口的节奏。缺少 resetAt / 窗口长度，或窗口已结束时返回 nil。
    static func evaluate(metric: QuotaMetric?, sampledAt: String?, now: Date = Date()) -> QuotaPace? {
        guard let metric, metric.kind == "percent",
              let resetAt = metric.resetAt, resetAt > 0,
              let window = windowSeconds(for: metric) else { return nil }

        let reset = Date(timeIntervalSince1970: resetAt / 1000)
        let queried = sampledAt.flatMap(FlexibleDateParser.date(from:)) ?? now
        let asOf = min(now, queried)
        let remaining = reset.timeIntervalSince(asOf)
        guard remaining > 0, remaining < window else { return nil }

        let used = metric.usedPercent ?? metric.remainingPercent.map { 100 - $0 } ?? 0
        let elapsed = max(0, min(100, (window - remaining) / window * 100))
        let delta = used - elapsed
        let status: QuotaPaceStatus
        if abs(delta) <= 2 {
            status = .onPace
        } else if delta >= 20 {
            status = .fast
        } else if delta > 0 {
            status = .ahead
        } else {
            status = .behind
        }
        return QuotaPace(status: status, usedPercent: used, elapsedPercent: elapsed)
    }

    private static func windowSeconds(for metric: QuotaMetric) -> TimeInterval? {
        if let seconds = metric.windowSeconds, seconds > 0 { return seconds }
        let label = metric.label
        if label.contains("5 小时") || label.contains("5小时") { return 5 * 3600 }
        if label.contains("每日") { return 24 * 3600 }
        if label.contains("本周") || label.contains("周") { return 7 * 24 * 3600 }
        if label.contains("本月") || label.contains("月") { return 30 * 24 * 3600 }
        return nil
    }
}
