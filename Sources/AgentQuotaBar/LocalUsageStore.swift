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

    mutating func add(_ other: LocalUsageSummary) {
        tokens += other.tokens
        inputTokens += other.inputTokens
        outputTokens += other.outputTokens
        cachedTokens += other.cachedTokens
        costUSD += other.costUSD
        hasCost = hasCost || other.hasCost
        models.formUnion(other.models)
    }
}

/// Reads Codex rollouts and the OpenCode database without writing to either.
///
/// Performance model: Codex rollouts can total several GB, so they are read once
/// into a per-day index (keyed by each event's own local timestamp) and reused for
/// every calendar cell. The index is kept for a few minutes and rebuilt on demand.
/// Files whose modification time is older than the history retention window are
/// skipped; a file's modification time is never earlier than its last event.
final class LocalUsageStore {
    static let shared = LocalUsageStore()

    private static let indexLifetime: TimeInterval = 300

    private let home: URL
    /// All scanning and cache access happens on this serial queue.
    private let queue = DispatchQueue(label: "AgentQuotaBar.local-usage", qos: .utility)
    private var codexIndex: [String: LocalUsageSummary] = [:]
    private var codexIndexBuiltAt: Date?
    private var openCodeCache: [String: (summary: LocalUsageSummary, at: Date)] = [:]
    private var openCodeCacheTTL: [String: TimeInterval] = [:]

    init(home: URL = FileManager.default.homeDirectoryForCurrentUser) {
        self.home = home
    }

    // MARK: - Public API

    func summary(for day: String, providers: Set<String> = ["codex", "opencode"], completion: @escaping (LocalUsageSummary) -> Void) {
        queue.async { [weak self] in
            guard let self else { return }
            let result = self.compute(day: day, providers: providers)
            DispatchQueue.main.async { completion(result) }
        }
    }

    /// Synchronous variant for tests and one-off callers. Do not call from the main thread
    /// while a rebuild may be running; the UI always uses `summary(for:)`.
    func summarySync(for day: String, providers: Set<String> = ["codex", "opencode"]) -> LocalUsageSummary {
        queue.sync { compute(day: day, providers: providers) }
    }

    /// Forces the next request to re-read Codex rollouts and OpenCode.
    func invalidate() {
        queue.async { [weak self] in
            self?.codexIndex.removeAll()
            self?.codexIndexBuiltAt = nil
            self?.openCodeCache.removeAll()
            self?.openCodeCacheTTL.removeAll()
        }
    }

    static func tokenText(_ value: Int) -> String {
        if value >= 1_000_000 { return String(format: "%.1fM", Double(value) / 1_000_000) }
        if value >= 1_000 { return String(format: "%.1fk", Double(value) / 1_000) }
        return String(value)
    }

    // MARK: - Composition (runs on `queue`)

    private func compute(day: String, providers: Set<String>) -> LocalUsageSummary {
        var result = LocalUsageSummary()
        if providers.contains("codex") {
            result.add(codexDay(day))
        }
        if providers.contains("opencode") {
            result.add(openCodeDay(day))
        }
        return result
    }

    // MARK: - Codex

    private func codexDay(_ day: String) -> LocalUsageSummary {
        let days = codexDays()
        return days[day] ?? LocalUsageSummary()
    }

    /// Returns the per-day index, rebuilding it when stale.
    private func codexDays(now: Date = Date()) -> [String: LocalUsageSummary] {
        if let built = codexIndexBuiltAt, now.timeIntervalSince(built) < Self.indexLifetime {
            return codexIndex
        }
        let index = buildCodexIndex(now: now)
        codexIndex = index
        codexIndexBuiltAt = now
        return index
    }

    private func buildCodexIndex(now: Date) -> [String: LocalUsageSummary] {
        var days: [String: LocalUsageSummary] = [:]
        let calendar = Calendar.current
        let windowStart = calendar.date(byAdding: .day, value: -(HistoryStore.retentionDays + 1),
                                        to: calendar.startOfDay(for: now)) ?? .distantPast
        let root = home.appendingPathComponent(".codex/sessions")
        guard let walker = FileManager.default.enumerator(
            at: root,
            includingPropertiesForKeys: [.contentModificationDateKey],
            options: [.skipsHiddenFiles]
        ) else { return days }

        let formatter = DayKeyFormatter(calendar: calendar)
        for case let file as URL in walker where file.pathExtension == "jsonl" {
            let modified = (try? file.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            guard modified >= windowStart else { continue }
            scanCodexFile(file, into: &days, formatter: formatter)
        }
        return days
    }

    private func scanCodexFile(_ file: URL, into days: inout [String: LocalUsageSummary], formatter: DayKeyFormatter) {
        guard let handle = try? FileHandle(forReadingFrom: file) else { return }
        defer { try? handle.close() }
        var carry = Data()
        while true {
            let chunk = handle.readData(ofLength: 1 << 20)
            if chunk.isEmpty { break }
            var block = carry
            block.append(chunk)
            carry = Data()
            // Scan newline positions with memchr over raw bytes. Iterating Data
            // byte-by-byte through its Collection interface is an order of magnitude
            // slower, and rollouts total several GB.
            block.withUnsafeBytes { raw in
                guard let base = raw.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return }
                let count = raw.count
                var lineStart = 0
                while lineStart < count {
                    guard let hit = memchr(base + lineStart, 0x0A, count - lineStart) else {
                        carry = Data(bytes: base + lineStart, count: count - lineStart)
                        break
                    }
                    let lineEnd = base.distance(to: hit.assumingMemoryBound(to: UInt8.self))
                    Self.consumeCodexLine(base + lineStart, length: lineEnd - lineStart, into: &days, formatter: formatter)
                    lineStart = lineEnd + 1
                }
            }
        }
        if !carry.isEmpty {
            carry.withUnsafeBytes { raw in
                guard let base = raw.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return }
                Self.consumeCodexLine(base, length: raw.count, into: &days, formatter: formatter)
            }
        }
    }

    /// Cheap pre-filter. An event's type sits in the first few hundred bytes of its line
    /// (`{"timestamp":…,"type":"event_msg","payload":{"type":"token_count"…`), while rollout
    /// lines can run to megabytes of tool output. Only the head is searched; only matching
    /// lines are copied and decoded.
    private static let tokenMarker = Array("\"token_count\"".utf8)
    private static let settingsMarker = Array("\"thread_settings_applied\"".utf8)
    private static let headLength = 512

    private static func headMatches(_ base: UnsafePointer<UInt8>, length: Int, marker: [UInt8]) -> Bool {
        let head = min(headLength, length)
        guard head >= marker.count else { return false }
        return marker.withUnsafeBufferPointer { needle in
            memmem(base, head, needle.baseAddress, needle.count) != nil
        }
    }

    private static func consumeCodexLine(_ base: UnsafePointer<UInt8>, length: Int, into days: inout [String: LocalUsageSummary], formatter: DayKeyFormatter) {
        guard headMatches(base, length: length, marker: tokenMarker) || headMatches(base, length: length, marker: settingsMarker) else { return }
        let line = Data(bytes: base, count: length)
        guard let object = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
              let payload = object["payload"] as? [String: Any],
              let stamp = object["timestamp"] as? String,
              let date = parseStamp(stamp) else { return }
        let key = formatter.key(for: date)

        // Real rollouts wrap settings in `event_msg.payload`; the raw top-level
        // `thread_settings_applied` shape has never appeared in Codex output.
        if payload["type"] as? String == "thread_settings_applied",
           let settings = payload["thread_settings"] as? [String: Any],
           let model = settings["model"] as? String {
            days[key, default: LocalUsageSummary()].models.insert(model)
        }
        guard payload["type"] as? String == "token_count",
              let info = payload["info"] as? [String: Any],
              let usage = info["last_token_usage"] as? [String: Any] else { return }
        let total = (usage["total_tokens"] as? NSNumber)?.intValue ?? 0
        guard total > 0 else { return }
        var entry = days[key] ?? LocalUsageSummary()
        entry.tokens += total
        entry.inputTokens += (usage["input_tokens"] as? NSNumber)?.intValue ?? 0
        entry.outputTokens += (usage["output_tokens"] as? NSNumber)?.intValue ?? 0
        entry.cachedTokens += (usage["cached_input_tokens"] as? NSNumber)?.intValue ?? 0
        days[key] = entry
    }

    private static func parseStamp(_ text: String) -> Date? {
        if let date = fractionalStamp.date(from: text) { return date }
        return plainStamp.date(from: text)
    }

    private static let fractionalStamp: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()

    private static let plainStamp = ISO8601DateFormatter()

    // MARK: - OpenCode

    private func openCodeDay(_ day: String) -> LocalUsageSummary {
        let now = Date()
        if let cached = openCodeCache[day],
           now.timeIntervalSince(cached.at) < (openCodeCacheTTL[day] ?? Self.indexLifetime) {
            return cached.summary
        }
        let result = scanOpenCode(day: day)
        // Empty means either a real no-usage day or a transient sqlite failure.
        // Do not cache an empty result for the full index lifetime; a single
        // SQLITE_BUSY used to freeze that day at zero for the whole app session.
        let ttl = result.isEmpty ? 60.0 : Self.indexLifetime
        openCodeCache[day] = (result, now)
        // A short empty TTL is implemented by checking elapsed against the stored
        // timestamp plus the per-entry TTL below.
        openCodeCacheTTL[day] = ttl
        return result
    }

    private func scanOpenCode(day: String) -> LocalUsageSummary {
        var result = LocalUsageSummary()
        let db = home.appendingPathComponent(".local/share/opencode/opencode.db")
        guard FileManager.default.fileExists(atPath: db.path),
              let start = Self.startOfDay(day),
              let end = Calendar.current.date(byAdding: .day, value: 1, to: start) else { return result }
        let startMS = Int(start.timeIntervalSince1970 * 1000)
        let endMS = Int(end.timeIntervalSince1970 * 1000)
        let sql = "select coalesce(sum(cost),0) as cost, coalesce(sum(tokens_input),0) as input, coalesce(sum(tokens_output),0) as output, coalesce(sum(tokens_cache_read),0) as cached, coalesce(group_concat(distinct model),'') as models from session_v2 where time_created >= \(startMS) and time_created < \(endMS);"
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        process.arguments = ["-readonly", "-json", db.path, sql]
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch { return result }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard process.terminationStatus == 0,
              let rows = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]],
              let row = rows.first else { return result }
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
        return result
    }

    private static func startOfDay(_ day: String) -> Date? {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.dateFormat = "yyyy-MM-dd"
        return formatter.date(from: day)
    }
}

/// Reusable local-day key formatter (`yyyy-MM-dd`). Created once per index build,
/// because constructing a DateFormatter per event would dominate the scan.
private final class DayKeyFormatter {
    private let formatter: DateFormatter

    init(calendar: Calendar) {
        formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.calendar = calendar
        formatter.timeZone = calendar.timeZone
        formatter.dateFormat = "yyyy-MM-dd"
    }

    func key(for date: Date) -> String { formatter.string(from: date) }
}
