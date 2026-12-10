import Foundation

/// Local token/cost totals for Codex and OpenCode. This is deliberately a
/// read-only scanner: it never writes into either tool's data directory.
struct LocalUsageSummary {
    var tokens: Int = 0
    var inputTokens: Int = 0
    var outputTokens: Int = 0
    var cachedTokens: Int = 0
    var costUSD: Double = 0
    var hasCost = false
    var models: Set<String> = []

    var isEmpty: Bool { tokens == 0 && !hasCost }
}

final class LocalUsageStore {
    static let shared = LocalUsageStore()

    private let home: URL
    private let queue = DispatchQueue(label: "AgentQuotaBar.local-usage", qos: .utility)
    private var cache: [String: LocalUsageSummary] = [:]

    init(home: URL = FileManager.default.homeDirectoryForCurrentUser) {
        self.home = home
    }

    func summary(for day: String, providers: Set<String> = ["codex", "opencode"], completion: @escaping (LocalUsageSummary) -> Void) {
        let key = day + "|" + providers.sorted().joined(separator: ",")
        if let cached = cache[key] { completion(cached); return }
        queue.async { [weak self] in
            guard let self else { return }
            let result = self.scan(day: day, providers: providers)
            DispatchQueue.main.async {
                self.cache[key] = result
                completion(result)
            }
        }
    }

    func invalidate() { queue.async { [weak self] in self?.cache.removeAll() } }

    func summarySync(for day: String, providers: Set<String> = ["codex", "opencode"]) -> LocalUsageSummary {
        scan(day: day, providers: providers)
    }

    private func scan(day: String, providers: Set<String>) -> LocalUsageSummary {
        var result = LocalUsageSummary()
        if providers.contains("codex") { scanCodex(day: day, into: &result) }
        if providers.contains("opencode") { scanOpenCode(day: day, into: &result) }
        return result
    }

    /// Codex writes one `token_count` event per completed request, with the
    /// request's own usage in `last_token_usage`. Summing those avoids the
    /// repeated cumulative counters and deduplicates no events.
    private func scanCodex(day: String, into result: inout LocalUsageSummary) {
        let pieces = day.split(separator: "-")
        guard pieces.count == 3 else { return }
        let root = home.appendingPathComponent(".codex/sessions/\(pieces[0])/\(pieces[1])/\(pieces[2])")
        guard let files = try? FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil) else { return }
        for file in files where file.pathExtension == "jsonl" {
            guard let data = try? Data(contentsOf: file) else { continue }
            for line in data.split(separator: 0x0A) where line.contains(Data("token_count".utf8)) || line.contains(Data("thread_settings_applied".utf8)) {
                guard let object = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                      let payload = object["payload"] as? [String: Any] else { continue }
                if object["type"] as? String == "thread_settings_applied",
                   let settings = payload["thread_settings"] as? [String: Any],
                   let model = settings["model"] as? String {
                    result.models.insert(model)
                }
                guard payload["type"] as? String == "token_count",
                      let info = payload["info"] as? [String: Any],
                      let usage = info["last_token_usage"] as? [String: Any] else { continue }
                let total = (usage["total_tokens"] as? NSNumber)?.intValue ?? 0
                guard total > 0 else { continue }
                result.tokens += total
                result.inputTokens += (usage["input_tokens"] as? NSNumber)?.intValue ?? 0
                result.outputTokens += (usage["output_tokens"] as? NSNumber)?.intValue ?? 0
                result.cachedTokens += (usage["cached_input_tokens"] as? NSNumber)?.intValue ?? 0
            }
        }
    }

    private func scanOpenCode(day: String, into result: inout LocalUsageSummary) {
        let db = home.appendingPathComponent(".local/share/opencode/opencode.db")
        guard FileManager.default.fileExists(atPath: db.path),
              let start = Self.startOfDay(day), let end = Calendar.current.date(byAdding: .day, value: 1, to: start) else { return }
        let startMS = Int(start.timeIntervalSince1970 * 1000)
        let endMS = Int(end.timeIntervalSince1970 * 1000)
        let sql = "select coalesce(sum(cost),0) as cost, coalesce(sum(tokens_input),0) as input, coalesce(sum(tokens_output),0) as output, coalesce(sum(tokens_cache_read),0) as cached, coalesce(group_concat(distinct model),'') as models from session_v2 where time_created >= \(startMS) and time_created < \(endMS);"
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        process.arguments = ["-readonly", "-json", db.path, sql]
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch { return }
        process.waitUntilExit()
        guard process.terminationStatus == 0,
              let data = try? pipe.fileHandleForReading.readDataToEndOfFile(),
              let rows = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]],
              let row = rows.first else { return }
        let input = (row["input"] as? NSNumber)?.intValue ?? 0
        let output = (row["output"] as? NSNumber)?.intValue ?? 0
        let cached = (row["cached"] as? NSNumber)?.intValue ?? 0
        let cost = (row["cost"] as? NSNumber)?.doubleValue ?? 0
        if input + output + cached > 0 { result.tokens += input + output }
        result.inputTokens += input
        result.outputTokens += output
        result.cachedTokens += cached
        if cost > 0 { result.costUSD += cost; result.hasCost = true }
        if let models = row["models"] as? String, !models.isEmpty {
            result.models.formUnion(models.split(separator: ",").map(String.init))
        }
    }

    private static func startOfDay(_ day: String) -> Date? {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.dateFormat = "yyyy-MM-dd"
        return formatter.date(from: day)
    }

    static func tokenText(_ value: Int) -> String {
        if value >= 1_000_000 { return String(format: "%.1fM", Double(value) / 1_000_000) }
        if value >= 1_000 { return String(format: "%.1fk", Double(value) / 1_000) }
        return String(value)
    }
}
