import Foundation

/// 按同一天、同一身份的有效读数估算消费：
/// - DeepSeek：相邻两次余额的下降额累加，覆盖外部调用；充值/赠金上涨不计。
/// - Trae / WorkBuddy：只累计消费计数器的正向增量，计数器归零时重新建立基线。
///
/// App 的 60s 轮询与 LaunchAgent 的 5 分钟采样会并发运行，采集结果可能乱序到达。
/// 每份 provider 状态都记录快照的 `updatedAt`，只接受比已记录更新的快照，
/// 避免旧快照把余额“倒回去”再算一次，造成重复计费。
final class UsageTracker {
    static let shared = UsageTracker()

    private struct DeepSeekState: Codable {
        var lastBalance: Double
        var spent: Double
        var identity: String?
        var updatedAt: String?
    }

    private struct ConsumedState: Codable {
        var baseline: Double
        var spent: Double
        var identity: String?
        var updatedAt: String?
    }

    private struct State: Codable {
        var day: String
        var deepseek: DeepSeekState?
        var trae: ConsumedState?
        var workbuddy: ConsumedState?
        var spentByIdentity: [String: Double]? = nil
        var readingByIdentity: [String: Double]? = nil
    }

    private let fileURL: URL
    private var state: State

    private init() {
        let directory: URL
        if let custom = ProcessInfo.processInfo.environment["AGENT_QUOTA_CONFIG"] {
            // 与 ConfigStore 使用同一个目录，便于应用/LaunchAgent/测试共用同一份状态。
            directory = URL(fileURLWithPath: (custom as NSString).expandingTildeInPath)
                .deletingLastPathComponent()
        } else {
            directory = FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent(".config/agent-quota", isDirectory: true)
        }
        fileURL = directory.appendingPathComponent("usage.json")
        if let data = try? Data(contentsOf: fileURL),
           let loaded = try? JSONDecoder().decode(State.self, from: data),
           loaded.day == Self.dayKey {
            state = loaded
        } else {
            state = State(day: Self.dayKey, deepseek: nil, trae: nil, workbuddy: nil)
        }
    }

    func record(snapshot: QuotaSnapshot, only: Set<String>? = nil) {
        guard let fd = try? FileWriteLock.acquire(for: fileURL) else { return }
        defer { close(fd) }
        reloadState()

        if state.day != Self.dayKey {
            // 跨天：清空基线重新开始。
            state = State(day: Self.dayKey, deepseek: nil, trae: nil, workbuddy: nil)
        }

        // Keep one baseline per account, including the active account from older state files.
        if state.readingByIdentity == nil {
            state.readingByIdentity = [:]
            if let row = state.deepseek, let id = row.identity { state.readingByIdentity?["deepseek:" + id] = row.lastBalance }
            if let row = state.trae, let id = row.identity { state.readingByIdentity?["trae:" + id] = row.baseline }
            if let row = state.workbuddy, let id = row.identity { state.readingByIdentity?["workbuddy:" + id] = row.baseline }
        }
        func freshStamp(for provider: ProviderStatus, after stored: String?) -> String? {
            let stamp = provider.sampledAt ?? snapshot.sampledAt ?? snapshot.updatedAt
            guard let incoming = FlexibleDateParser.date(from: stamp), Calendar.current.isDateInToday(incoming),
                  stored.flatMap(FlexibleDateParser.date(from:)).map({ incoming > $0 }) ?? true else { return nil }
            return stamp
        }
        if (only == nil || only!.contains("deepseek")),
           let deepseek = snapshot.providers.first(where: { $0.id == "deepseek" }),
           deepseek.isUsable, deepseek.cached != true, let balance = deepseek.balance,
           let stamp = freshStamp(for: deepseek, after: state.deepseek?.updatedAt) {
            let key = "deepseek:" + deepseek.identity
            let delta = max(0, (state.readingByIdentity?[key] ?? balance) - balance)
            let previous = state.deepseek?.identity == deepseek.identity ? state.deepseek?.spent : state.spentByIdentity?[key]
            state.deepseek = DeepSeekState(lastBalance: balance, spent: (previous ?? 0) + delta, identity: deepseek.identity, updatedAt: stamp)
            state.readingByIdentity?[key] = balance
            if state.spentByIdentity == nil { state.spentByIdentity = [:] }
            let spent = state.deepseek?.spent
            state.spentByIdentity?["deepseek:" + deepseek.identity] = spent
        }

        for id in ["trae", "workbuddy"] {
            guard only == nil || only!.contains(id),
                  let provider = snapshot.providers.first(where: { $0.id == id }),
                  provider.isUsable, provider.cached != true, let consumed = provider.consumed else { continue }
            let keyPath = id == "trae" ? \State.trae : \State.workbuddy
            guard let stamp = freshStamp(for: provider, after: state[keyPath: keyPath]?.updatedAt) else { continue }
            let key = id + ":" + provider.identity
            let delta = max(0, consumed - (state.readingByIdentity?[key] ?? consumed))
            let previous = state[keyPath: keyPath]?.identity == provider.identity ? state[keyPath: keyPath]?.spent : state.spentByIdentity?[key]
            state[keyPath: keyPath] = ConsumedState(baseline: consumed, spent: (previous ?? 0) + delta, identity: provider.identity, updatedAt: stamp)
            state.readingByIdentity?[key] = consumed
            if state.spentByIdentity == nil { state.spentByIdentity = [:] }
            let spent = state[keyPath: keyPath]?.spent
            state.spentByIdentity?[id + ":" + provider.identity] = spent
        }

        save()
    }

    // One consistent disk snapshot for a whole render. The next render still
    // observes usage written by the background sampler or an account change.
    struct Spending {
        fileprivate let amounts: [String: Double]
        subscript(_ provider: ProviderStatus) -> Double? {
            amounts[provider.id + ":" + provider.identity]
        }
    }

    func spending(for providers: [ProviderStatus]) -> Spending {
        guard providers.contains(where: { ["trae", "workbuddy", "deepseek"].contains($0.id) }) else { return Spending(amounts: [:]) }
        reloadState()
        return Spending(amounts: state.day == Self.dayKey ? (state.spentByIdentity ?? [:]) : [:])
    }

    func todaySpent(for providerID: String, identity: String? = nil) -> Double? {
        reloadState()
        guard state.day == Self.dayKey else { return nil }
        if let identity { return state.spentByIdentity?[providerID + ":" + identity] }
        switch providerID {
        case "deepseek": return state.deepseek?.spent
        case "trae": return state.trae?.spent
        case "workbuddy": return state.workbuddy?.spent
        default: return nil
        }
    }

    private func reloadState() {
        guard let data = try? Data(contentsOf: fileURL),
              let loaded = try? JSONDecoder().decode(State.self, from: data)
        else { return }
        if loaded.day == Self.dayKey {
            state = loaded
        }
    }

    private func save() {
        guard let data = try? JSONEncoder().encode(state) else { return }
        try? FileManager.default.createDirectory(
            at: fileURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        try? data.write(to: fileURL, options: .atomic)
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: fileURL.path)
    }

    private static var dayKey: String {
        localQuotaDay()
    }
}
