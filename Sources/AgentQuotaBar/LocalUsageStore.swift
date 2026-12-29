import Foundation
import CryptoKit

/// Local token/cost totals for Codex and OpenCode. This is deliberately a
/// read-only scanner: it never writes into either tool's data directory.
struct LocalUsageSummary: Codable, Equatable {
    // Persist only numeric totals. In particular, never store model IDs or prompts.
    private enum CodingKeys: CodingKey {
        case tokens, openCodeTokens, inputTokens, outputTokens, cachedTokens, costUSD, hasCost, firstWeekly
        case fileVersion, fileBytes, modelLines
    }
    // A direct meter observation, never a conversion from Token counts.
    struct WeeklySample: Codable, Equatable {
        let time: Double
        let reset: Double
        let used: Double
    }
    var firstWeekly: WeeklySample?
    // Only file metadata and the location of each model event, never its content.
    var fileVersion: String?
    var fileBytes: Int?
    var modelLines: [Range<Int>]?
    var retainedSources: Set<String> = []
    var tokens: Int = 0
    var openCodeTokens: Int = 0
    var codexTokens: Int { tokens - openCodeTokens }
    var inputTokens: Int = 0
    var outputTokens: Int = 0
    var cachedTokens: Int = 0
    var costUSD: Double = 0
    var hasCost = false
    var models: Set<String> = []

    fileprivate var isValid: Bool {
        let limit = Int.max / (HistoryStore.retentionDays * 2)
        return (0...limit).contains(tokens) && (0...tokens).contains(openCodeTokens)
            && (0...limit).contains(inputTokens) && (0...limit).contains(outputTokens)
            && (0...limit).contains(cachedTokens) && costUSD.isFinite && costUSD >= 0
    }

    var isEmpty: Bool { tokens == 0 && !hasCost }

    mutating func add(_ other: LocalUsageSummary) {
        // Keep enough headroom for the seven-day chart, even with damaged files.
        guard isValid, other.isValid else { return }
        if let sample = other.firstWeekly, sample.time < (firstWeekly?.time ?? .infinity) {
            firstWeekly = sample
        }
        tokens += other.tokens
        openCodeTokens += other.openCodeTokens
        inputTokens += other.inputTokens
        outputTokens += other.outputTokens
        cachedTokens += other.cachedTokens
        costUSD += other.costUSD
        hasCost = hasCost || other.hasCost
        models.formUnion(other.models)
        retainedSources.formUnion(other.retainedSources)
    }
}

/// Reads Codex rollouts and the OpenCode database without writing to either.
///
/// Reuse a completed per-file scan only while the file identity, byte count,
/// modification and change times match. A live rollout is read up to a fixed EOF.
final class LocalUsageStore {
    static let shared = LocalUsageStore()

    private let home: URL
    /// All scanning and cache access happens on this serial queue.
    private let queue = DispatchQueue(label: "AgentQuotaBar.local-usage", qos: .utility)
    // Date → one-way rollout ID → that file's daily totals. A late event in
    // another file must not erase a previously observed, now-rotated rollout.
    private typealias Rollouts = [String: [String: LocalUsageSummary]]
    private struct Archive: Codable, Equatable {
        var timeZone = TimeZone.current.identifier
        var codex: Rollouts = [:]
        var opencode: [String: LocalUsageSummary] = [:]
    }
    let archiveURL: URL
    private var forceScan = false
    private let costStore: CostStore

    init(home: URL = FileManager.default.homeDirectoryForCurrentUser) {
        self.home = home
        let standard = home == FileManager.default.homeDirectoryForCurrentUser
        let folder = standard ? ConfigStore.defaultURL.deletingLastPathComponent()
                              : home.appendingPathComponent(".config/agent-quota")
        archiveURL = folder.appendingPathComponent("local-usage.json")
        costStore = standard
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
            self?.forceScan = true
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
        let codex = providers.contains("codex") ? buildCodexIndex(now: Date(), request: request) : [:]
        guard request?.isCancelled != true else { return [:] }
        let costs = providers.contains("opencode") ? costStore.daily(days: HistoryStore.retentionDays) : []
        guard request?.isCancelled != true else { return [:] }
        let now = Date(), calendar = Calendar.current
        let formatter = DayKeyFormatter(calendar: calendar)
        let keep = Set((0..<HistoryStore.retentionDays).compactMap { offset in
            calendar.date(byAdding: .day, value: -offset, to: now).map { formatter.key(for: $0) }
        })
        // Do not lock during the large rollout scan. Local snapshots are
        // replaced, never accumulated, so reopening a window is idempotent.
        let existing = FileManager.default.fileExists(atPath: archiveURL.path)
        let needsArchive = existing || !codex.isEmpty || costs.contains { $0.tokens.input > 0 || $0.tokens.output > 0 || $0.cost > 0 }
        let lock = needsArchive ? try? FileWriteLock.acquire(for: archiveURL) : nil
        defer { if let lock { close(lock) } }
        let old = readArchive()
        var saved = old
        saved.codex = saved.codex.filter { keep.contains($0.key) }
        saved.opencode = saved.opencode.filter { keep.contains($0.key) }
        var result = Dictionary(days.map { ($0, LocalUsageSummary()) }, uniquingKeysWith: { a, _ in a })
        if providers.contains("codex") {
            for (day, files) in codex where keep.contains(day) {
                for (id, var entry) in files where !entry.isEmpty && entry.isValid {
                    entry.models.removeAll()
                    saved.codex[day, default: [:]][id] = entry
                }
            }
            for day in Set(days) where keep.contains(day) {
                var summary = LocalUsageSummary()
                for (id, row) in saved.codex[day] ?? [:] where row.isValid && row.openCodeTokens == 0 {
                    if let live = codex[day]?[id], !live.isEmpty, live.isValid {
                        summary.add(live)
                    } else {
                        summary.retainedSources.insert("codex")
                        summary.add(row)
                    }
                }
                for (_, row) in codex[day] ?? [:] where row.isEmpty { summary.models.formUnion(row.models) }
                result[day] = summary
            }
        }
        if providers.contains("opencode") {
            var observed = Set<String>()
            for row in costs where keep.contains(row.date) {
                var summary = Self.openCodeSummary(row)
                guard !summary.isEmpty, summary.isValid else { continue }
                result[row.date]?.add(summary)
                observed.insert(row.date)
                summary.models.removeAll()
                saved.opencode[row.date] = summary
            }
            for (day, row) in saved.opencode where !observed.contains(day) && row.isValid && row.openCodeTokens == row.tokens {
                result[day]?.add(row)
                result[day]?.retainedSources.insert("opencode")
            }
        }
        if lock != nil, old != saved, request?.isCancelled != true, let data = try? JSONEncoder().encode(saved) {
            try? FileWriteLock.writeAtomically(data, to: archiveURL)
        }
        return result
    }

    // MARK: - Codex

    private func readArchive() -> Archive {
        guard let data = try? Data(contentsOf: archiveURL),
              let saved = try? JSONDecoder().decode(Archive.self, from: data),
              saved.timeZone == TimeZone.current.identifier else { return Archive() }
        return saved
    }

    private func buildCodexIndex(now: Date, request: Progress?) -> Rollouts {
        var days: Rollouts = [:]
        let calendar = Calendar.current
        let windowStart = calendar.date(byAdding: .day, value: -(HistoryStore.retentionDays + 1),
                                        to: calendar.startOfDay(for: now)) ?? .distantPast
        let root = home.appendingPathComponent(".codex/sessions")
        guard let walker = FileManager.default.enumerator(
            at: root,
            includingPropertiesForKeys: [.contentModificationDateKey],
            options: [.skipsHiddenFiles]
        ) else { return days }

        let prior = forceScan ? [:] : readArchive().codex
        let formatter = DayKeyFormatter(calendar: calendar)
        let earliest = formatter.key(for: calendar.date(byAdding: .day, value: 1 - HistoryStore.retentionDays, to: now) ?? now)
        let latest = formatter.key(for: now)
        let buffer = UnsafeMutableBufferPointer<UInt8>.allocate(capacity: 256 * 1024)
        defer { buffer.deallocate() }
        for case let file as URL in walker where file.pathExtension == "jsonl" {
            if request?.isCancelled == true { return [:] }
            let modified = (try? file.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            guard modified >= windowStart else { continue }
            let suffix = file.deletingPathExtension().lastPathComponent.suffix(36)
            let identity = UUID(uuidString: String(suffix))?.uuidString ?? String(file.path.dropFirst(root.path.count))
            let id = Data(SHA256.hash(data: Data(identity.utf8))).base64EncodedString()
            let cached = prior.compactMapValues { $0[id] }
            guard let rows = scanCodexFile(file, buffer: buffer, cached: cached, formatter: formatter, request: request) else { continue }
            for (day, row) in rows where day >= earliest && day <= latest {
                if (days[day]?[id]?.tokens ?? -1) < row.tokens { days[day, default: [:]][id] = row }
            }
        }
        if request?.isCancelled != true { forceScan = false }
        return days
    }

    private func scanCodexFile(_ file: URL, buffer: UnsafeMutableBufferPointer<UInt8>, cached: [String: LocalUsageSummary], formatter: DayKeyFormatter, request: Progress?) -> [String: LocalUsageSummary]? {
        guard let handle = try? FileHandle(forReadingFrom: file), let base = buffer.baseAddress else { return nil }
        defer { try? handle.close() }
        let fd = handle.fileDescriptor
        var info = stat()
        guard fstat(fd, &info) == 0 else { return nil }
        let size = Int(info.st_size)
        let signature = "\(info.st_dev):\(info.st_ino):\(info.st_mtimespec):\(info.st_ctimespec)"
        let version = Data(SHA256.hash(data: Data(signature.utf8))).base64EncodedString()
        var days: [String: LocalUsageSummary] = [:]
        if !cached.isEmpty && cached.values.allSatisfy({ $0.fileVersion == version && $0.fileBytes == size && $0.isValid }) {
            days = cached
            // Resolve names from the original source only. Never copy prompts into the archive.
            for (day, entry) in cached {
                for line in entry.modelLines ?? [] where line.lowerBound >= 0 && line.upperBound <= size && line.count <= buffer.count {
                    guard pread(fd, base, line.count, off_t(line.lowerBound)) == line.count,
                          let object = try? JSONSerialization.jsonObject(with: Data(bytes: base, count: line.count)) as? [String: Any],
                          let payload = object["payload"] as? [String: Any],
                          payload["type"] as? String == "thread_settings_applied",
                          let settings = payload["thread_settings"] as? [String: Any],
                          let model = settings["model"] as? String else { continue }
                    days[day]?.models.insert(model)
                }
            }
            return days
        }
        var previous: (cumulative: Int, usage: NSDictionary)?
        var row = 0
        var offset = 0
        var matched = false
        // An attachment can occupy tens of MiB on a single line. Scan fixed
        // blocks, retaining only the file offset and a possible marker match.
        let overlap = max(Self.tokenMarker.count, Self.settingsMarker.count) - 1
        while offset < size {
            if request?.isCancelled == true { return nil }
            let start = max(row, offset - overlap)
            let count = pread(fd, base, min(buffer.count, size - start), off_t(start))
            guard count > offset - start else { return nil }
            offset = start + count
            var i = 0
            while i < count {
                let newline = memchr(base + i, 0x0A, count - i)
                let end = newline.map { base.distance(to: $0.assumingMemoryBound(to: UInt8.self)) } ?? count
                // Large base64 blocks contain no JSON keys. memchr avoids two
                // expensive substring searches through each such block.
                if !matched, memchr(base + i, 0x22, end - i) != nil {
                    matched = Self.containsMarker(base + i, length: end - i, marker: Self.tokenMarker)
                        || Self.containsMarker(base + i, length: end - i, marker: Self.settingsMarker)
                }
                guard newline != nil || offset == size else { break }
                if matched {
                    let complete = autoreleasepool { () -> Bool in
                        let length = start + end - row
                        let data: Data
                        if row >= start {
                            data = Data(bytes: base + i, count: length)
                        } else {
                            // Re-read only matching split events, even when the
                            // marker is the last field in a multi-block object.
                            var split = Data(count: length)
                            let n = split.withUnsafeMutableBytes { pread(fd, $0.baseAddress, length, off_t(row)) }
                            guard n == length else { return false }
                            data = split
                        }
                        Self.consumeCodexLine(data, offset: row, into: &days, formatter: formatter, previous: &previous)
                        return true
                    }
                    guard complete else { return nil }
                }
                i = end + 1
                row = start + i
                matched = false
            }
        }
        for day in days.keys {
            days[day]?.fileBytes = size
            if days[day]?.modelLines?.contains(where: { $0.count > buffer.count }) != true {
                days[day]?.fileVersion = version
            }
        }
        return days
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

    private static func consumeCodexLine(_ line: Data, offset: Int, into days: inout [String: LocalUsageSummary], formatter: DayKeyFormatter, previous: inout (cumulative: Int, usage: NSDictionary)?) {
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
            if days[key, default: LocalUsageSummary()].models.insert(model).inserted {
                if days[key]?.modelLines == nil { days[key]?.modelLines = [] }
                days[key]?.modelLines?.append(offset..<(offset + line.count))
            }
        }
        guard payload["type"] as? String == "token_count",
              let info = payload["info"] as? [String: Any],
              let usage = info["last_token_usage"] as? [String: Any] else { return }
        guard let total = usage["total_tokens"] as? Int, total > 0 else { return }
        if let limits = payload["rate_limits"] as? [String: Any], limits["limit_id"] as? String == "codex",
           let meter = limits["primary"] as? [String: Any], meter["window_minutes"] as? Int == 10080,
           let reset = meter["resets_at"] as? Double, reset > date.timeIntervalSince1970,
           let used = meter["used_percent"] as? Double, (0...100).contains(used),
           date.timeIntervalSince1970 < (days[key]?.firstWeekly?.time ?? .infinity) {
            days[key, default: LocalUsageSummary()].firstWeekly = .init(time: date.timeIntervalSince1970,
                                                                       reset: reset, used: used)
        }
        // A rate-limit refresh can replay the preceding usage within the same rollout.
        let cumulative = (info["total_token_usage"] as? [String: Any])?["total_tokens"] as? Int
        if let cumulative, cumulative > 0 {
            if previous?.cumulative == cumulative, previous?.usage.isEqual(to: usage) == true { return }
            previous = (cumulative, usage as NSDictionary)
        } else {
            previous = nil
        }
        var entry = days[key] ?? LocalUsageSummary()
        let event = LocalUsageSummary(tokens: total,
            inputTokens: usage["input_tokens"] as? Int ?? 0,
            outputTokens: usage["output_tokens"] as? Int ?? 0,
            cachedTokens: usage["cached_input_tokens"] as? Int ?? 0)
        guard event.isValid else { return }
        entry.add(event)
        guard entry.isValid else { return }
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
        let (total, overflow) = tokens.input.addingReportingOverflow(tokens.output)
        guard !overflow else { return LocalUsageSummary() }
        return LocalUsageSummary(tokens: total, openCodeTokens: total,
                                 inputTokens: tokens.input,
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
