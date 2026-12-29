import Foundation

@main
struct WidgetTests {
    static func main() {
        let now = Date(timeIntervalSince1970: 0)
        func sample(_ value: String, cached: Bool = false) -> Snapshot.Provider {
            Snapshot.Provider(id: "fixture", name: "Example", value: "50%", sampledAt: value, cached: cached)
        }
        let plain = "1970-01-01T00:00:00Z"
        let millis = sample("1970-01-01T00:00:00.123Z")
        precondition(!millis.isCached(at: now))
        precondition(!millis.isCached(at: now.addingTimeInterval(899)))
        precondition(millis.isCached(at: now.addingTimeInterval(901)))
        precondition(!sample(plain).isCached(at: now))
        precondition(sample(plain).isCached(at: now.addingTimeInterval(900)))
        precondition(sample(plain, cached: true).isCached(at: now))
        precondition(sample("").isCached(at: now))
        precondition(sample("invalid").isCached(at: now))
        precondition(sample("1970-01-01T00:01:01Z").isCached(at: now))
        precondition(!Snapshot.preview.providers.contains { $0.isCached(at: now) })
        print("Widget freshness checks passed")
    }
}
