import AppKit
import Darwin
import SwiftUI
import WidgetKit

@available(macOS 14.0, *)
struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Entry {
        Entry(date: Date(), snapshot: .preview)
    }

    func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) {
        completion(Entry(date: Date(), snapshot: context.isPreview ? .preview : (Snapshot.load() ?? Snapshot(providers: []))))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
        let now = Date()
        let snapshot = Snapshot.load() ?? Snapshot(providers: [])
        let reload = now.addingTimeInterval(Snapshot.lifetime)
        // Let WidgetKit age the existing values without waking the collector.
        let expiry = snapshot.providers.compactMap(\.expiresAt).filter { $0 > now && $0 <= reload }
        let entries = ([now] + Set(expiry).sorted()).map { Entry(date: $0, snapshot: snapshot) }
        completion(Timeline(entries: entries, policy: .after(reload)))
    }
}

@available(macOS 14.0, *)
struct Entry: TimelineEntry {
    let date: Date
    let snapshot: Snapshot
}

@available(macOS 14.0, *)
struct Snapshot: Decodable {
    static let lifetime: TimeInterval = 15 * 60
    let providers: [Provider]
    static let preview = Snapshot(providers: [
        Provider(id: "codex", name: "Codex", value: "—", sampledAt: "", cached: false),
        Provider(id: "opencode", name: "OpenCode", value: "—", sampledAt: "", cached: false),
    ])

    struct Provider: Decodable {
        let id: String
        let name: String
        let value: String
        let sampledAt: String
        let cached: Bool

        var expiresAt: Date? {
            guard !cached else { return nil }
            let fractional = Date.ISO8601FormatStyle(includingFractionalSeconds: true)
            let observed = (try? Date(sampledAt, strategy: fractional))
                ?? (try? Date(sampledAt, strategy: .iso8601))
            return observed?.addingTimeInterval(lifetime)
        }

        func isCached(at now: Date) -> Bool {
            if value == "—", sampledAt.isEmpty, !cached { return false }
            guard let end = expiresAt else { return true }
            let remaining = end.timeIntervalSince(now)
            return remaining <= 0 || remaining > lifetime + 60
        }
    }

    // A sandboxed extension's Foundation home URL points to its container.
    // The only file entitlement is the projection in the account's real home.
    private static func projectionURL() -> URL? {
        var record = passwd()
        var result: UnsafeMutablePointer<passwd>?
        var storage = [CChar](repeating: 0, count: 16_384)
        return storage.withUnsafeMutableBufferPointer { buffer in
            guard let bytes = buffer.baseAddress,
                  getpwuid_r(getuid(), &record, bytes, buffer.count, &result) == 0,
                  let path = result?.pointee.pw_dir else { return nil }
            return URL(fileURLWithFileSystemRepresentation: path, isDirectory: true, relativeTo: nil)
                .appendingPathComponent("Library/Application Support/AgentQuotaBar/widget-values.json")
        }
    }

    static func load() -> Snapshot? {
        guard let url = projectionURL(),
              let info = try? url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]),
              info.isRegularFile == true, info.isSymbolicLink != true,
              let size = info.fileSize, size <= 256 * 1024,
              let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(Snapshot.self, from: data)
    }
}

@available(macOS 14.0, *)
struct AgentQuotaWidgetView: View {
    let entry: Entry
    @Environment(\.widgetFamily) private var family
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let limit = family == .systemSmall ? 5 : 7
        let extra = max(entry.snapshot.providers.count - limit, 0)
        VStack(alignment: .leading, spacing: entry.snapshot.providers.count >= 6 ? 3 : 4) {
            HStack(spacing: 5) {
                if let icon = NSImage(named: "AppIcon") {
                    Image(nsImage: icon)
                        .resizable()
                        .frame(width: 16, height: 16)
                        .accessibilityHidden(true)
                }
                Text("额度概览")
                    .font(.headline)
                    .foregroundStyle(colorScheme == .dark ? Color(red: 134/255, green: 198/255, blue: 189/255) : Color(red: 11/255, green: 107/255, blue: 94/255))
                if extra > 0 {
                    Spacer(minLength: 2)
                    Text("+\(extra)").font(.caption).foregroundStyle(.secondary)
                        .accessibilityLabel("另有 \(extra) 项服务")
                }
            }
            Divider()
            if entry.snapshot.providers.isEmpty {
                Text("打开 Agent 额度以刷新").font(.caption).foregroundStyle(.secondary)
            }
            ForEach(entry.snapshot.providers.prefix(limit), id: \.id) { provider in
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(provider.name).fontWeight(.medium)
                    Spacer(minLength: 2)
                    if provider.isCached(at: entry.date) {
                        Image(systemName: "clock")
                            .accessibilityLabel("缓存")
                            .foregroundStyle(.secondary)
                    }
                    Text(provider.value)
                        .monospacedDigit()
                        .help(provider.sampledAt)
                }
                .font(.caption)
                .lineLimit(1)
                .minimumScaleFactor(0.82)
                .accessibilityElement(children: .combine)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .containerBackground(for: .widget) {
            colorScheme == .dark ? Color(red: 0.07, green: 0.10, blue: 0.09) : Color(red: 0.96, green: 0.95, blue: 0.94)
        }
    }
}

@available(macOS 14.0, *)
struct AgentQuotaWidget: Widget {
    let kind = "AgentQuotaWidget"
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: kind, provider: Provider()) { entry in
            AgentQuotaWidgetView(entry: entry)
        }
        .configurationDisplayName("Agent 额度")
        .description("查看已启用服务的剩余额度。")
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

#if !AQB_WIDGET_TEST
@available(macOS 14.0, *)
@main
struct AgentQuotaWidgetBundle: WidgetBundle {
    var body: some Widget {
        AgentQuotaWidget()
    }
}
#endif
