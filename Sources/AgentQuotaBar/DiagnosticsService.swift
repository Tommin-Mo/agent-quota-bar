import AppKit
import Foundation

struct EndpointProbeResult {
    let id: String
    let name: String
    let url: String
    let milliseconds: Int?
    let statusCode: Int?
    let error: String?
    var reachable: Bool { milliseconds != nil }
}

struct InstallDiagnostics {
    let appPath: String
    let duplicateApps: [String]
    let configPath: String
    let backupPath: String
    let collectorPath: String
    let versions: [(String, String)]

    var summary: String {
        var parts: [String] = []
        parts.append(duplicateApps.count > 1 ? "发现 \(duplicateApps.count) 份安装" : "安装唯一")
        if versions.isEmpty {
            parts.append("未检测到 CLI")
        } else {
            parts.append(versions.map { "\($0.0) \($0.1)" }.joined(separator: " · "))
        }
        return parts.joined(separator: " · ")
    }
}

enum DiagnosticsService {
    static let endpoints: [(String, String, String)] = [
        ("claude", "Claude", "https://api.anthropic.com/api/oauth/usage"),
        ("codex", "Codex", "https://chatgpt.com/backend-api/wham/usage"),
        ("deepseek", "DeepSeek", "https://api.deepseek.com"),
        ("opencode", "OpenCode", "https://opencode.ai"),
        ("trae", "Trae", "https://www.trae.cn"),
        ("workbuddy", "WorkBuddy", "https://www.workbuddy.cn"),
        ("doubao", "豆包", "https://www.doubao.com"),
    ]

    static func probe(completion: @escaping ([EndpointProbeResult]) -> Void) {
        let group = DispatchGroup()
        let lock = NSLock()
        var results: [EndpointProbeResult] = []
        for (id, name, raw) in endpoints {
            guard let url = URL(string: raw) else { continue }
            group.enter()
            var request = URLRequest(url: url)
            request.httpMethod = "HEAD"
            request.timeoutInterval = 6
            request.cachePolicy = .reloadIgnoringLocalCacheData
            let started = Date()
            URLSession.shared.dataTask(with: request) { _, response, error in
                defer { group.leave() }
                let elapsed = Int(Date().timeIntervalSince(started) * 1000)
                let code = (response as? HTTPURLResponse)?.statusCode
                let result = EndpointProbeResult(
                    id: id, name: name, url: raw,
                    milliseconds: error == nil ? elapsed : nil,
                    statusCode: code,
                    error: error?.localizedDescription
                )
                lock.lock(); results.append(result); lock.unlock()
            }.resume()
        }
        group.notify(queue: .main) {
            let order = Dictionary(uniqueKeysWithValues: endpoints.enumerated().map { ($1.0, $0) })
            completion(results.sorted { (order[$0.id] ?? 99) < (order[$1.id] ?? 99) })
        }
    }

    static func inspectInstall(completion: @escaping (InstallDiagnostics) -> Void) {
        DispatchQueue.global(qos: .utility).async {
            let appPath = Bundle.main.bundlePath
            let bundleID = Bundle.main.bundleIdentifier ?? "com.tommin.agentquotabar"
            let duplicates = NSWorkspace.shared.urlsForApplications(withBundleIdentifier: bundleID)
                .map(\.path)
                .filter { $0 != appPath }
                .sorted()
            let config = ConfigStore.defaultURL
            let backup = FileBackup.directory(for: config)
            let collector = Bundle.main.url(forResource: "collector", withExtension: "js")?.path
                ?? URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("collector/collector.js").path
            let versions = [("codex", "codex"), ("claude", "claude"), ("opencode", "opencode")].compactMap { label, command -> (String, String)? in
                guard let value = runVersion(command) else { return nil }
                return (label, value)
            }
            DispatchQueue.main.async {
                completion(InstallDiagnostics(
                    appPath: appPath,
                    duplicateApps: duplicates,
                    configPath: config.path,
                    backupPath: backup.path,
                    collectorPath: collector,
                    versions: versions
                ))
            }
        }
    }

    private static func runVersion(_ command: String) -> String? {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/zsh")
        process.arguments = ["-lc", "command -v \(command) >/dev/null 2>&1 && \(command) --version 2>/dev/null | head -1"]
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch { return nil }
        let deadline = DispatchTime.now() + .seconds(2)
        let done = DispatchSemaphore(value: 0)
        DispatchQueue.global().async {
            process.waitUntilExit()
            done.signal()
        }
        if done.wait(timeout: deadline) != .success {
            process.terminate()
            return nil
        }
        guard process.terminationStatus == 0,
              let data = try? pipe.fileHandleForReading.readDataToEndOfFile(),
              let text = String(data: data, encoding: .utf8) else { return nil }
        let value = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return value.isEmpty ? nil : value
    }
}
