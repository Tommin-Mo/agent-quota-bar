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
    private let costStore: CostStore

    init(home: URL = FileManager.default.homeDirectoryForCurrentUser) {
        self.home = home
        costStore = home == FileManager.default.homeDirectoryForCurrentUser
            ? .shared : CostStore(database: home.appendingPathComponent(".local/share/opencode/opencode.db"))
    }

    // MARK: - Public API

    /// One cancellable read for the entire grid. A superseded scan must never
    /// publish a partial index, even to the next calendar window.
    func summaries(for days: [String], providers: Set<String>,
                   completion: @escaping ([String: LocalUsageSummary]) -> Void) -> Progress {
        let request = Progress(totalUnitCount: 1)
        queue.async { [self] in
            let result = compute(days: days, providers: providers, request: request)
            guard !request.isCancelled else { return }
            DispatchQueue.main.async {
                guard !request.isCancelled else { return }
                completion(result)
            }
        }
        return request
    }

    /// Synchronous variant for tests and one-off callers.
    func summarySync(for day: String, providers: Set<String> = ["codex", "opencode"]) -> LocalUsageSummary {
        queue.sync { compute(days: [day], providers: providers)[day] ?? LocalUsageSummary() }
    }

    /// Forces the next request to re-read Codex rollouts and OpenCode.
    func invalidate() {
        queue.async { [weak self] in
            self?.codexIndex.removeAll()
            self?.codexIndexBuiltAt = nil
            self?.costStore.invalidate()
        }
    }

    static func tokenText(_ value: Int) -> String {
        if value >= 1_000_000 { return String(format: "%.1fM", Double(value) / 1_000_000) }
        if value >= 1_000 { return String(format: "%.1fk", Double(value) / 1_000) }
        return String(value)
    }

    // MARK: - Composition (runs on `queue`)

    private func compute(days: [String], providers: Set<String>, request: Progress? = nil) -> [String: LocalUsageSummary] {
        guard !days.isEmpty, request?.isCancelled != true else { return [:] }
        let codex = providers.contains("codex") ? codexDays(request: request) : [:]
        guard request?.isCancelled != true else { return [:] }
        let costs = providers.contains("opencode") ? costStore.daily(days: HistoryStore.retentionDays) : []
        var result: [String: LocalUsageSummary] = [:]
        for day in days {
            var summary = codex[day] ?? LocalUsageSummary()
            if let row = costs.first(where: { $0.date == day }) {
                summary.add(Self.openCodeSummary(row))
            }
            result[day] = summary
        }
        return result
    }

    // MARK: - Codex

    /// Returns the per-day index, rebuilding it when stale.
    private func codexDays(request: Progress?, now: Date = Date()) -> [String: LocalUsageSummary] {
        if let built = codexIndexBuiltAt, Calendar.current.isDate(now, inSameDayAs: built),
           (0..<Self.indexLifetime).contains(now.timeIntervalSince(built)) {
            return codexIndex
        }
        let index = buildCodexIndex(now: now, request: request)
        guard request?.isCancelled != true else { return [:] }
        codexIndex = index
        codexIndexBuiltAt = now
        return index
    }

    private func buildCodexIndex(now: Date, request: Progress?) -> [String: LocalUsageSummary] {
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
        let buffer = UnsafeMutableBufferPointer<UInt8>.allocate(capacity: 256 * 1024)
        defer { buffer.deallocate() }
        for case let file as URL in walker where file.pathExtension == "jsonl" {
            if request?.isCancelled == true { return [:] }
            let modified = (try? file.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            guard modified >= windowStart else { continue }
            scanCodexFile(file, buffer: buffer, into: &days, formatter: formatter, request: request)
        }
        return days
    }

    private func scanCodexFile(_ file: URL, buffer: UnsafeMutableBufferPointer<UInt8>, into days: inout [String: LocalUsageSummary], formatter: DayKeyFormatter, request: Progress?) {
        guard let handle = try? FileHandle(forReadingFrom: file), let base = buffer.baseAddress else { return }
        defer { try? handle.close() }
        let fd = handle.fileDescriptor
        var statInfo = stat()
        guard fstat(fd, &statInfo) == 0 else { return }
        let size = Int(statInfo.st_size)
        var previous: (cumulative: Int, usage: NSDictionary)?
        var row = 0
        var offset = 0
        var matched = false
        // An attachment can occupy tens of MiB on a single line. Scan fixed
        // blocks, retaining only the file offset and a possible marker match.
        let overlap = max(Self.tokenMarker.count, Self.settingsMarker.count) - 1
        while offset < size {
            if request?.isCancelled == true { return }
            let start = max(row, offset - overlap)
            let count = pread(fd, base, min(buffer.count, size - start), off_t(start))
            guard count > offset - start else { return }
            offset = start + count
            var i = 0
            while i < count {
                let newline = memchr(base + i, 0x0A, count - i)
                let end = newline.map { base.distance(to: $0.assumingMemoryBound(to: UInt8.self)) } ?? count
                matched = matched || Self.containsMarker(base + i, length: end - i, marker: Self.tokenMarker)
                    || Self.containsMarker(base + i, length: end - i, marker: Self.settingsMarker)
                guard newline != nil || offset == size else { break }
                if matched {
                    autoreleasepool {
                        let length = start + end - row
                        let data: Data
                        if row >= start {
                            data = Data(bytes: base + i, count: length)
                        } else {
                            // Re-read only matching split events, even when the
                            // marker is the last field in a multi-block object.
                            var split = Data(count: length)
                            let n = split.withUnsafeMutableBytes { pread(fd, $0.baseAddress, length, off_t(row)) }
                            guard n == length else { return }
                            data = split
                        }
                        Self.consumeCodexLine(data, into: &days, formatter: formatter, previous: &previous)
                    }
                }
                i = end + 1
                row = start + i
                matched = false
            }
        }
    }

    /// Search the raw line before decoding. JSON object order is not guaranteed.
    private static let tokenMarker = Array("\"token_count\"".utf8)
    private static let settingsMarker = Array("\"thread_settings_applied\"".utf8)
    private static func containsMarker(_ base: UnsafePointer<UInt8>, length: Int, marker: [UInt8]) -> Bool {
        guard length >= marker.count else { return false }
        return marker.withUnsafeBufferPointer { needle in
            memmem(base, length, needle.baseAddress, needle.count) != nil
        }
    }

    private static func consumeCodexLine(_ line: Data, into days: inout [String: LocalUsageSummary], formatter: DayKeyFormatter, previous: inout (cumulative: Int, usage: NSDictionary)?) {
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
        // A rate-limit refresh can replay the preceding usage within the same rollout.
        let cumulative = (info["total_token_usage"] as? [String: Any])?["total_tokens"] as? Int
        if let cumulative, cumulative > 0 {
            if previous?.cumulative == cumulative, previous?.usage.isEqual(to: usage) == true { return }
            previous = (cumulative, usage as NSDictionary)
        } else {
            previous = nil
        }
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

    private static func openCodeSummary(_ row: DailyCost) -> LocalUsageSummary {
        let tokens = row.tokens
        return LocalUsageSummary(tokens: tokens.input + tokens.output, inputTokens: tokens.input,
                                 outputTokens: tokens.output, cachedTokens: tokens.cacheRead,
                                 costUSD: row.cost, hasCost: row.cost > 0, models: row.models ?? [])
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
