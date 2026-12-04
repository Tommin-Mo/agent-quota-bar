import AppKit
import Foundation

/// 最近使用的来源之一：前台 App。
/// CodexBar 这类工具就是用 `NSWorkspace.frontmostApplication` 做 provider 切换，
/// 比单纯看额度变化可靠得多。
final class FrontmostProviderMonitor {
    static var bundleMap: [String: String] {
        Dictionary(uniqueKeysWithValues: ProviderRegistry.all.flatMap { provider in
            provider.nativeAppBundleIDs.map { ($0, provider.id) }
        })
    }

    private var observers: [NSObjectProtocol] = []
    private(set) var currentProvider: String?
    var onChange: ((String?) -> Void)?

    func start() {
        guard observers.isEmpty else { return }
        let center = NSWorkspace.shared.notificationCenter
        for name in [NSWorkspace.didActivateApplicationNotification, NSWorkspace.didTerminateApplicationNotification] {
            observers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                self?.refresh()
            })
        }
        refresh()
    }

    func refresh() {
        let bundleID = NSWorkspace.shared.frontmostApplication?.bundleIdentifier
        let provider = bundleID.flatMap { Self.bundleMap[$0] }
        guard provider != currentProvider else { return }
        currentProvider = provider
        onChange?(provider)
    }
}

/// 读取 OpenCode 本地的真实会话时间。
/// 不用 db mtime：OpenCode 后台服务、模型目录同步都会持续写文件；
/// `session_v2.time_updated` / `session_message.time_created` 才是真正的会话活动。
enum OpenCodeActivity {
    static func latestSessionDate() -> Date? {
        let home = FileManager.default.homeDirectoryForCurrentUser
        let dataHome = ProcessInfo.processInfo.environment["XDG_DATA_HOME"]
            .map { URL(fileURLWithPath: $0) }
            ?? home.appendingPathComponent(".local/share", isDirectory: true)
        let database = dataHome
            .appendingPathComponent("opencode", isDirectory: true)
            .appendingPathComponent("opencode.db")
        guard FileManager.default.fileExists(atPath: database.path) else {
            return recentLogDate(home: home)
        }

        let sql = """
        SELECT COALESCE(MAX(ts), 0) FROM (
          SELECT MAX(time_updated) AS ts FROM session_v2
          UNION ALL
          SELECT MAX(time_created) FROM session_message
        );
        """
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        process.arguments = ["-readonly", database.path, sql]
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            guard process.terminationStatus == 0,
                  let raw = String(data: data, encoding: .utf8)?
                    .trimmingCharacters(in: .whitespacesAndNewlines),
                  let value = Double(raw), value > 0 else { return recentLogDate(home: home) }
            // OpenCode 当前使用毫秒时间戳；兼容未来/旧版本的秒级值。
            let seconds = value > 1_000_000_000_000 ? value / 1000 : value
            return Date(timeIntervalSince1970: seconds)
        } catch {
            return recentLogDate(home: home)
        }
    }

    /// Older/misconfigured OpenCode CLI builds may not populate session_v2.
    /// A recent activity log is a weaker but useful fallback; only accept it
    /// for 30 minutes so a background log touch cannot steal the menu bar.
    private static func recentLogDate(home: URL) -> Date? {
        let candidates = [
            home.appendingPathComponent(".local/share/opencode/log/opencode.log"),
            home.appendingPathComponent("Library/Logs/OpenCode/main.log")
        ]
        for url in candidates {
            guard let values = try? url.resourceValues(forKeys: [.contentModificationDateKey]),
                  let date = values.contentModificationDate,
                  Date().timeIntervalSince(date) < 30 * 60 else { continue }
            return date
        }
        return interactiveCLIDate()
    }

    private static var processCheckedAt = Date.distantPast
    private static var processActiveDate: Date?

    /// Last-resort signal for CLI-only OpenCode builds: an interactive process
    /// whose parent chain reaches a terminal app. Background OpenCode helpers
    /// (the desktop app) are excluded.
    private static func interactiveCLIDate() -> Date? {
        let now = Date()
        if now.timeIntervalSince(processCheckedAt) < 15 { return processActiveDate }
        processCheckedAt = now
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/ps")
        process.arguments = ["-axo", "pid=,ppid=,command="]
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return nil }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard let text = String(data: data, encoding: .utf8) else { return nil }
        var commands: [Int: String] = [:]
        var parents: [Int: Int] = [:]
        for line in text.split(separator: "\n") {
            let parts = line.split(separator: " ", maxSplits: 2, omittingEmptySubsequences: true)
            guard parts.count == 3, let pid = Int(parts[0]), let ppid = Int(parts[1]) else { continue }
            commands[pid] = String(parts[2])
            parents[pid] = ppid
        }
        let terminals = ["Terminal", "iTerm2", "Warp", "Ghostty", "kitty", "WezTerm", "Alacritty", "Code"]
        func isTerminal(_ pid: Int) -> Bool {
            guard let command = commands[pid] else { return false }
            // Compare the executable name, not a substring: "OpenCode" must
            // not match the "Code" terminal name.
            let executable = command.split(separator: " ", maxSplits: 1).first.map(String.init) ?? command
            let name = URL(fileURLWithPath: executable).lastPathComponent
            return terminals.contains { name.caseInsensitiveCompare($0) == .orderedSame }
        }
        for (pid, command) in commands {
            guard command.localizedCaseInsensitiveContains("opencode"),
                  !command.contains("OpenCode.app") else { continue }
            var cursor = pid
            for _ in 0..<6 {
                guard let parent = parents[cursor], parent > 1 else { break }
                if isTerminal(parent) {
                    processActiveDate = now
                    return now
                }
                cursor = parent
            }
        }
        processActiveDate = nil
        return nil
    }
}

/// Codex CLI / app writes one JSONL per session. Its modification date is the
/// closest local equivalent of OpenCode's session timestamp, and unlike quota
/// percentages it changes even when the window reset masks usage.
enum CodexActivity {
    static func latestSessionDate() -> Date? {
        let root = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".codex/sessions", isDirectory: true)
        guard let enumerator = FileManager.default.enumerator(
            at: root,
            includingPropertiesForKeys: [.contentModificationDateKey, .isRegularFileKey],
            options: [.skipsHiddenFiles]
        ) else { return nil }
        var latest: Date?
        for case let url as URL in enumerator {
            guard url.pathExtension == "jsonl",
                  isCurrentOrRecentDay(url),
                  let values = try? url.resourceValues(forKeys: [.contentModificationDateKey, .isRegularFileKey]),
                  values.isRegularFile == true else { continue }
            // Use the event timestamp inside the file, not mtime. A sync or
            // indexer can touch an old JSONL without any Codex activity.
            let date = lastEventDate(url) ?? values.contentModificationDate
            if let date, latest == nil || date > latest! { latest = date }
        }
        return latest
    }

    private static func lastEventDate(_ url: URL) -> Date? {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? handle.close() }
        let size = (try? handle.seekToEnd()) ?? 0
        let window: UInt64 = 256 * 1024
        let start = size > window ? size - window : 0
        do {
            try handle.seek(toOffset: start)
            guard let data = try handle.readToEnd(),
                  let text = String(data: data, encoding: .utf8) else { return nil }
            for line in text.split(separator: "\n").reversed().prefix(6) {
                guard let lineData = line.data(using: .utf8),
                      let object = try? JSONSerialization.jsonObject(with: lineData) as? [String: Any],
                      let raw = object["timestamp"] as? String,
                      let date = FlexibleDateParser.date(from: raw) else { continue }
                return date
            }
        } catch {
            return nil
        }
        return nil
    }

    /// Ignore an old JSONL that some indexing/sync process just touched.
    private static func isCurrentOrRecentDay(_ url: URL) -> Bool {
        let parts = url.pathComponents
        guard let sessionIndex = parts.firstIndex(of: "sessions"),
              parts.count > sessionIndex + 3,
              let year = Int(parts[sessionIndex + 1]),
              let month = Int(parts[sessionIndex + 2]),
              let day = Int(parts[sessionIndex + 3]) else { return true }
        var components = DateComponents()
        components.year = year; components.month = month; components.day = day
        guard let date = Calendar.current.date(from: components) else { return true }
        return Date().timeIntervalSince(date) < 3 * 86400
    }
}
