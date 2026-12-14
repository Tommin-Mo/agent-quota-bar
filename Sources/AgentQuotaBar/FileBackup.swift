import Foundation

/// Best-effort, bounded backups for the small JSON files that carry user state.
/// Data is still written with FileWriteLock's temp + fsync + rename path; this
/// only keeps a recent copy so a bad edit can be recovered manually.
enum FileBackup {
    static let directoryName = "backups"
    static let maximumFiles = 20
    static let minimumInterval: TimeInterval = 60 * 60

    static func directory(for file: URL) -> URL {
        file.deletingLastPathComponent().appendingPathComponent(directoryName, isDirectory: true)
    }

    private static func isBackup(_ url: URL, prefix: String) -> Bool {
        let name = url.lastPathComponent
        guard name.hasPrefix(prefix + "-"),
              String(name.dropFirst(prefix.count + 1)).range(of: #"^[0-9]{8}-[0-9]{6}\.json$"#, options: .regularExpression) != nil,
              let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey]) else { return false }
        return values.isRegularFile == true && values.isSymbolicLink != true
    }

    /// Copy the current file before replacing it. Throttled per file so a
    /// once-a-minute history refresh does not churn the backup directory.
    @discardableResult
    static func backupBeforeWrite(_ file: URL, now: Date = Date()) -> URL? {
        let fm = FileManager.default
        guard let attributes = try? fm.attributesOfItem(atPath: file.path),
              (attributes[.size] as? NSNumber)?.intValue ?? 0 > 0 else { return nil }

        let directory = directory(for: file)
        try? fm.createDirectory(at: directory, withIntermediateDirectories: true)
        let prefix = file.deletingPathExtension().lastPathComponent
        let existing = (try? fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: [.contentModificationDateKey], options: [.skipsHiddenFiles])) ?? []
        let matching = existing.filter { isBackup($0, prefix: prefix) }
        if let newest = matching.compactMap({ try? $0.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate }).max(),
           now.timeIntervalSince(newest) < minimumInterval {
            return nil
        }

        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyyMMdd-HHmmss"
        let destination = directory.appendingPathComponent("\(prefix)-\(formatter.string(from: now)).json")
        guard !fm.fileExists(atPath: destination.path) else { return destination }
        do {
            try fm.copyItem(at: file, to: destination)
            try fm.setAttributes([.modificationDate: now], ofItemAtPath: destination.path)
        } catch {
            return nil
        }
        prune(directory: directory, prefix: prefix)
        return destination
    }

    private static func prune(directory: URL, prefix: String) {
        let fm = FileManager.default
        let files = ((try? fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: [.contentModificationDateKey], options: [.skipsHiddenFiles])) ?? [])
            .filter { isBackup($0, prefix: prefix) }
            .sorted {
                let a = (try? $0.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
                let b = (try? $1.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
                return a > b
            }
        for file in files.dropFirst(maximumFiles) { try? fm.removeItem(at: file) }
    }
}
