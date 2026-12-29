import AppKit
import UserNotifications

// All disk-backed stores below are confined to the disposable test configuration.
guard let fixture = ProcessInfo.processInfo.environment["AGENT_QUOTA_CONFIG"],
      URL(fileURLWithPath: fixture).lastPathComponent == "regression-config.json" else { fatalError("test configuration required") }
let service = QuotaService(publishWidgets: false)
QuotaStyle.apply(service.config)
var failures = 0
func check(_ condition: @autoclosure () -> Bool, _ name: String) {
    if condition() { print("PASS \(name)") } else { failures += 1; print("FAIL \(name)") }
}
func window(_ name: String, _ remaining: Double) -> [String: Any] {
    ["label": name, "kind": "percent", "remainingPercent": remaining, "usedPercent": 100 - remaining]
}
func credit(_ value: String, _ currency: String = "") -> [String: Any] {
    ["label": currency.isEmpty ? "积分" : "余额", "kind": "credit", "headlineValue": value, "currency": currency]
}
func provider(_ id: String, _ metrics: [[String: Any]], _ extra: [String: Any] = [:]) -> ProviderStatus {
    var object: [String: Any] = ["id": id, "name": id, "status": "ok", "metrics": metrics]
    object.merge(extra) { _, value in value }
    return try! JSONDecoder().decode(ProviderStatus.self, from: JSONSerialization.data(withJSONObject: object))
}
let start = Calendar.current.startOfDay(for: Date()).addingTimeInterval(10)
func snap(_ providers: [ProviderStatus], _ offset: Double = 0) -> QuotaSnapshot {
    let stamp = ISO8601DateFormatter.flexible.string(from: start.addingTimeInterval(offset))
    return QuotaSnapshot(schema: 1, updatedAt: stamp, sampledAt: stamp, providers: providers)
}
let codex = provider("codex", [window("5 小时", 85), window("本周", 100)])
let planSamples = [
    ("prolite", "Pro 100"), ("pro", "Pro 200"), ("promax", "Pro 500"),
    ("plus", "Plus"), ("team", "Business"), ("business", "Enterprise"),
]
check(planSamples.allSatisfy { provider("codex", [window("本周", 50)], ["plan": $0.0]).displayPlan == $0.1 },
      "Codex plan labels follow the current ChatGPT plan names")

let paceNow = Date(timeIntervalSince1970: 1_800_000_000)
func paceMetric(used: Double) -> QuotaMetric? {
    var raw = window("本周", 100 - used)
    raw["resetAt"] = (paceNow.timeIntervalSince1970 + 5 * 86400) * 1000
    raw["windowSeconds"] = 7 * 86400
    return provider("codex", [raw]).primaryMetric
}
check(QuotaPace.evaluate(metric: paceMetric(used: 10), sampledAt: nil, now: paceNow)?.status == .behind,
      "pace is behind when 10 percent is used after 28 percent of the week")
check(QuotaPace.evaluate(metric: paceMetric(used: 80), sampledAt: nil, now: paceNow)?.status == .fast,
      "pace is fast when 80 percent is used after 28 percent of the week")

let usageHome = URL(fileURLWithPath: fixture).deletingLastPathComponent().appendingPathComponent("usage-home")
let usageDay = HistoryStore.dayKey(start)
let usageDir = usageHome.appendingPathComponent(".codex/sessions/" + usageDay.replacingOccurrences(of: "-", with: "/"))
try! FileManager.default.createDirectory(at: usageDir, withIntermediateDirectories: true)
let usageStamp = ISO8601DateFormatter.flexible.string(from: start)
let usageLines = [
    #"{"timestamp":"\#(usageStamp)","type":"event_msg","payload":{"type":"thread_settings_applied","thread_settings":{"model":"gpt-test"}}}"#,
    #"{"timestamp":"\#(usageStamp)","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":1000,"cached_input_tokens":200,"output_tokens":100,"total_tokens":1100}}}}"#,
    #"{"timestamp":"\#(usageStamp)","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":500,"output_tokens":50,"total_tokens":550}}}}"#,
]
try! (usageLines.joined(separator: "\n") + "\n").write(to: usageDir.appendingPathComponent("session.jsonl"), atomically: true, encoding: .utf8)
let localUsage = LocalUsageStore(home: usageHome).summarySync(for: usageDay, providers: ["codex"])
check(localUsage.tokens == 1650 && localUsage.inputTokens == 1500 && localUsage.outputTokens == 150 && localUsage.cachedTokens == 200 && localUsage.models.contains("gpt-test"),
      "local Codex token usage is summed from per-request token events")

let repeatedDir = usageHome.deletingLastPathComponent().appendingPathComponent("repeated/.codex/sessions")
try! FileManager.default.createDirectory(at: repeatedDir, withIntermediateDirectories:true)
func usageEvent(_ cumulative: Int, _ last: Int) -> String {
    #"{"timestamp":"\#(usageStamp)","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":\#(cumulative)},"last_token_usage":{"total_tokens":\#(last)}}}}"#
}
try! [usageEvent(100,100), usageEvent(100,100), usageEvent(200,100), usageEvent(200,30), usageEvent(0,40), usageEvent(0,40)].joined(separator:"\n").write(to:repeatedDir.appendingPathComponent("rollout.jsonl"), atomically:true, encoding:.utf8)
let replayUsage = LocalUsageStore(home:repeatedDir.deletingLastPathComponent().deletingLastPathComponent()).summarySync(for:usageDay,providers:["codex"])
check(replayUsage.tokens == 310, "ignore only identical consecutive counters and usage in a rollout")

// Match either event at every possible cut through its marker. A growing
// rollout can also replace earlier data, so never trust the new tail alone.
do {
    let home = usageHome.deletingLastPathComponent().appendingPathComponent("marker-cuts")
    let dir = home.appendingPathComponent(".codex/sessions")
    try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let file = dir.appendingPathComponent("rollout.jsonl")
    let store = LocalUsageStore(home: home)
    func read() -> LocalUsageSummary { store.summarySync(for: usageDay, providers: ["codex"]) }
    let block = 256 * 1024
    var bytes = Data()
    var models = Set<String>()
    for marker in ["\"thread_settings_applied\"", "\"token_count\""] {
        for cut in 1..<marker.utf8.count {
            let model = "test-\(cut)"
            let line: String
            if marker.contains("settings") {
                models.insert(model)
                line = usageLines[0].replacingOccurrences(of: "gpt-test", with: model)
            } else { line = usageEvent(0, 1) }
            let prefix = line[..<line.range(of: marker)!.lowerBound].utf8.count
            let pad = block - bytes.count % block - prefix - cut
            bytes.append(Data(repeating: 0x20, count: pad))
            bytes.append(contentsOf: (line + "\n").utf8)
        }
    }
    bytes.append(contentsOf: "\"t\n\"thread_settings_applied_extra\"\n\"token_coun".utf8)
    try! bytes.write(to: file)
    let summary = read()
    check(summary.tokens == "\"token_count\"".utf8.count - 1 && summary.models == models,
          "both event markers survive every block split and ignore truncated or near matches")
    let first = usageEvent(0, 41) + "\n"
    try! Data(first.utf8).write(to: file)
    check(read().tokens == 41, "a truncated rollout replaces the same day's prior reading")
    let revised = usageEvent(0, 52) + "\n" + usageEvent(0, 23)
    try! Data(revised.utf8).write(to: file)
    check(read().tokens == 75, "a growing rollout rechecks edits to earlier bytes")
}

do {
    let store = LocalUsageStore(home: usageHome)
    let dates = [usageDay, "1900-01-01", "invalid"]
    let preview = store.archivedSummaries(for: dates, providers: ["codex"])
    check(preview.count == 1 && preview[usageDay]?.tokens == 1650 &&
          preview[usageDay]?.models.isEmpty == true && preview[usageDay]?.retainedSources == ["codex"],
          "first paint reuses only valid cached days, without retaining model names")
    check(store.archivedSummaries(for: dates, providers: ["opencode"]).isEmpty &&
          store.archivedSummaries(for: dates, providers: []).isEmpty, "disabled and missing sources stay absent in preview")
}

// A rollout that crosses midnight must split by each event's own timestamp.
let previousDay = HistoryStore.dayKey(Calendar.current.date(byAdding: .day, value: -1, to: start)!)
let spillDir = usageHome.appendingPathComponent(".codex/sessions/" + previousDay.replacingOccurrences(of: "-", with: "/"))
try! FileManager.default.createDirectory(at: spillDir, withIntermediateDirectories: true)
let lateStamp = ISO8601DateFormatter.flexible.string(from: start.addingTimeInterval(-600))
let nextStamp = ISO8601DateFormatter.flexible.string(from: start.addingTimeInterval(600))
let spillLines = [
    #"{"timestamp":"\#(lateStamp)","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}}}"#,
    #"{"timestamp":"\#(nextStamp)","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}}}}"#,
]
try! (spillLines.joined(separator: "\n") + "\n").write(to: spillDir.appendingPathComponent("spill.jsonl"), atomically: true, encoding: .utf8)
let spillStore = LocalUsageStore(home: usageHome)
let spillBefore = spillStore.summarySync(for: previousDay, providers: ["codex"])
let spillToday = spillStore.summarySync(for: usageDay, providers: ["codex"])
check(spillBefore.tokens == 15 && spillToday.tokens == 1650 + 120,
      "midnight-spanning rollout splits by event timestamp")

// A missing rollout must not erase a whole day, or be added twice on recovery.
do {
    let home = usageHome.appendingPathComponent("rotation")
    let root = home.appendingPathComponent(".codex/sessions")
    try! FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    let unique = UUID().uuidString
    let a = root.appendingPathComponent("rollout-private-" + unique + ".jsonl")
    let b = root.appendingPathComponent("second.jsonl")
    let store = LocalUsageStore(home: home)
    func read() -> LocalUsageSummary {
        LocalUsageStore(home: home).summarySync(for: usageDay, providers: ["codex"])
    }
    try! usageLines.joined(separator: "\n").write(to: a, atomically: true, encoding: .utf8)
    try! usageEvent(60, 60).write(to: b, atomically: true, encoding: .utf8)
    let copied = root.appendingPathComponent("copy-" + unique + ".jsonl")
    try! FileManager.default.copyItem(at: a, to: copied)
    check(read().tokens == 1710 && read().tokens == 1710, "matching rollout UUID and repeat scans cannot double count")
    let cached = read()
    check(cached.models == ["gpt-test"] && cached.tokens == 1710, "unchanged files restore model metadata directly from source")
    let data = try! String(contentsOf: store.archiveURL, encoding: .utf8)
    let mode = try! FileManager.default.attributesOfItem(atPath: store.archiveURL.path)[.posixPermissions] as? NSNumber
    check(![unique, "private", "gpt-test", "second.jsonl", "payload"].contains(where: { data.contains($0) }) &&
        mode?.intValue == 0o600, "local totals persist privately without model names, paths or session text")
    let oldTime = try! b.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate!
    try! usageEvent(70, 70).write(to:b, atomically:true, encoding:.utf8)
    try! FileManager.default.setAttributes([.modificationDate:oldTime], ofItemAtPath:b.path)
    check(read().tokens == 1720, "a same-size file replacement invalidates matching modification time")
    try! usageEvent(60, 60).write(to:b, atomically:true, encoding:.utf8)
    check(read().tokens == 1710, "correction can lower a total without pinning the cache")
    try! FileManager.default.moveItem(at: a, to: home.appendingPathComponent("rotated"))
    try! FileManager.default.removeItem(at: copied)
    let missing = read()
    check(missing.tokens == 1710 && missing.retainedSources == ["codex"] && missing.models.isEmpty,
          "partial rotation restores only the missing rollout and indicates retained usage")
    try! [usageEvent(60, 60), usageEvent(80, 20), usageEvent(81, -1)].joined(separator: "\n")
        .write(to: b, atomically: true, encoding: .utf8)
    check(read().tokens == 1730, "late counters replace instead of adding a previous daily total")
    try! usageLines.joined(separator: "\n").write(to: a, atomically: true, encoding: .utf8)
    check(read().tokens == 1730 && read().retainedSources.isEmpty, "a recovered rollout replaces its own fallback")
    try! FileManager.default.moveItem(at: root, to: home.appendingPathComponent("other"))
    check(read().tokens == 1730 && store.summarySync(for: usageDay, providers: []).isEmpty,
          "rotated totals survive relaunch but disabled sources stay hidden")
    let oldest = Calendar.current.date(byAdding: .day, value: -HistoryStore.retentionDays, to: start)!
    let stale = HistoryStore.dayKey(oldest)
    try! data.replacingOccurrences(of: usageDay, with: stale).write(to: store.archiveURL, atomically: true, encoding: .utf8)
    check(read().isEmpty && !(try! String(contentsOf: store.archiveURL, encoding: .utf8)).contains(stale),
          "local archive prunes expired days even after rotation")
    try! data.write(to: store.archiveURL, atomically: true, encoding: .utf8)
    try! FileManager.default.removeItem(at: store.archiveURL)
    check(read().isEmpty, "explicitly cleared history cannot return from a missing rollout")
    try! Data("not-json".utf8).write(to: store.archiveURL)
    check(read().isEmpty, "a malformed archive cannot create usage")
}

let backupFile = usageHome.appendingPathComponent("state.json")
try! #"{"a":1}"#.write(to: backupFile, atomically: true, encoding: .utf8)
let firstBackup = FileBackup.backupBeforeWrite(backupFile)
let secondBackup = FileBackup.backupBeforeWrite(backupFile)
check(firstBackup != nil && FileManager.default.fileExists(atPath: firstBackup!.path) && secondBackup == nil,
      "writes create one throttled backup copy")
check(codex.displayPrimaryValue == "85%" && snap([provider("codex", [window("5 小时", 85), window("本周", 100)])]).menuBarItem(for: "codex")?.value == "85", "Codex uses the smallest window")
check(DoubaoQuota.amount(in: "3,020入") == 3020 && DoubaoQuota.amount(in: "0 ↗") == 0, "Doubao sidebar quota handles grouped values and real zero")
for invalid in ["", "3,02", "1.001", "12%", "3,020 次", "-2", "3 020", "2.50"] {
    check(DoubaoQuota.amount(in: invalid) == nil, "Doubao rejects non-quota token " + invalid)
}
let doubao = provider("doubao", [["label": "可用额度", "kind": "credit", "value": 3020, "headlineValue": "3020"]])
check(doubao.unitSuffix == "额度" && doubao.displayPrimaryValue == "3,020", "Doubao has its native unit and grouped value")
var doubaoDay = UsageHistoryEntry(date: "2026-11-21", provider: "doubao")
doubaoDay.dailyTotals = ["额度": 302]
doubaoDay.balanceUnit = "额度"
doubaoDay.openingBalances = ["account": 3020]
check(doubaoDay.consumptionPercent == 10 && HistoryWindowController.consumptionLines(doubaoDay) == ["302 额度"], "Doubao wallet consumption drives calendar heat and details")
let feedAgent = provider("demo-agent", [window("本周", 83), window("5 小时", 0)], ["name": "Demo"])
service.apply(snap([doubao, feedAgent]))
check(ProviderRegistry.provider(withID: "demo-agent")?.shortName == "Demo" &&
      ProviderStyles.style(for: "demo-agent").letter == "D" && feedAgent.hasExpandableWindows,
      "external agent becomes a named multi-window service")
check(service.snapshot?.menuBarItem(for: "demo-agent")?.value == "0" &&
      service.snapshot?.menuBarItem(for: "doubao")?.value == "3,020", "dynamic and native quotas reach the menu bar")
let noSidebar = provider("doubao", [], ["status": "error", "error": "请展开豆包侧栏的可用额度"])
service.apply(snap([noSidebar], 1), only: ["doubao"])
check(service.snapshot?.provider(withID: "doubao")?.cached == true &&
      service.snapshot?.provider(withID: "doubao")?.displayPrimaryValue == "3,020", "unreadable sidebar preserves amount as cached")
service.apply(snap([], 2))
check(ProviderRegistry.provider(withID: "demo-agent") == nil, "removed feeds disappear after a full refresh")
for weekly in [10.0, 83.0] {
    let windows = [window("5 小时", 96), window("本周", weekly), window("本月", 90)]
    for metrics in [windows, Array(windows.reversed())] {
        let go = provider("opencode", metrics)
        check(go.primaryMetric?.label == "5 小时" && go.displayPrimaryValue == "96%" && snap([go]).menuBarItem(for: "opencode")?.value == "96", "OpenCode always uses 5 hours, weekly \(weekly) order \(metrics.first?["label"] ?? "")")
    }
}
let periodLedger = HistoryStore(configURL: URL(fileURLWithPath:fixture).deletingLastPathComponent().appendingPathComponent("period-probe/config.json"))
try! FileManager.default.createDirectory(at: URL(fileURLWithPath:fixture).deletingLastPathComponent().appendingPathComponent("period-probe"), withIntermediateDirectories:true)
for (i, pair) in [(100.0,100.0),(60.0,90.0),(100.0,80.0)].enumerated() {
    let sample = provider("opencode",[window("5 小时",pair.0),window("本周",pair.1)])
    periodLedger.record(snapshot:snap([sample],Double(i)),now:start.addingTimeInterval(Double(i)))
}
let ledger = periodLedger.latest(provider:"opencode")
check(ledger?.dailyTotals?["周期：5 小时"] == 40 && ledger?.dailyTotals?["周期：本周"] == 20 && ledger?.activity == 2, "independent period denominators through reset")


// A stale Codex baseline from the old max() rule must not freeze a whole day at 0%.
let repairURL = URL(fileURLWithPath: fixture).deletingLastPathComponent().appendingPathComponent("codex-repair/config.json")
let repairStore = HistoryStore(configURL: repairURL)
let repairCalendar = Calendar.current
let repairYesterday = HistoryStore.dayKey(repairCalendar.date(byAdding: .day, value: -1, to: start)!, calendar: repairCalendar)
let repairToday = HistoryStore.dayKey(start, calendar: repairCalendar)
let repairProvider = provider("codex", [window("本周", 30)])
var priorCodex = UsageHistoryEntry(date: repairYesterday, provider: "codex")
priorCodex.identity = repairProvider.identity
priorCodex.updatedAt = ISO8601DateFormatter.flexible.string(from: start.addingTimeInterval(-86400))
priorCodex.remainingPercent = 70
priorCodex.usedPercent = 30
priorCodex.windows = ["本周": 100]
priorCodex.referenceWindow = "本周"
priorCodex.dailyTotals = ["周期：本周": 0]
var pinnedCodex = UsageHistoryEntry(date: repairToday, provider: "codex")
pinnedCodex.identity = repairProvider.identity
pinnedCodex.updatedAt = ISO8601DateFormatter.flexible.string(from: start.addingTimeInterval(-3600))
pinnedCodex.remainingPercent = 29
pinnedCodex.usedPercent = 71
pinnedCodex.windows = ["本周": 100]
pinnedCodex.referenceWindow = "本周"
pinnedCodex.dailyTotals = ["周期：本周": 0]
try! FileManager.default.createDirectory(at: repairStore.fileURL.deletingLastPathComponent(), withIntermediateDirectories: true)
try! JSONEncoder().encode([priorCodex, pinnedCodex]).write(to: repairStore.fileURL)
_ = repairStore.record(snapshot: snap([repairProvider], 0), now: start)
check(repairStore.latest(provider: "codex")?.dailyTotals?["周期：本周"] == 40,
      "stale Codex baseline re-seeds from yesterday and records today's 40 percent")
check(NotificationService.quotaAlert(for:provider("opencode",[credit("$0","USD")]),percentLimit:20) != nil, "Zen exhaustion without configured credit line")
let secondaryAlert = provider("opencode", [window("5 小时",90),window("本周",10),window("本月",80)])
check(NotificationService.quotaAlert(for:secondaryAlert,percentLimit:20)?.1.contains("本周剩 10%") == true, "notification names limiting window")
let heatLedger = periodLedger
for (i, numbers) in [(1000.0, 10.0), (900.0, 8.0), (1000.0, 12.0)].enumerated() {
    let pts = provider("workbuddy", [credit(String(numbers.0))])
    let cny = provider("deepseek", [credit(String(numbers.1), "CNY")], ["balance": numbers.1])
    heatLedger.record(snapshot: snap([pts,cny], Double(i)), now: start.addingTimeInterval(Double(i)))
}
let heatRecords = ["opencode","workbuddy","deepseek"].compactMap { heatLedger.latest(provider:$0) }
var boundaryFirst = UsageHistoryEntry(date:"2026-01-01",provider:"a")
boundaryFirst.dailyTotals = ["周期：本周": 9.999999999999998]
check(UsageHistoryEntry.averageConsumption([boundaryFirst]) == 10 && HistoryWindowController.percentText(9.99) == "9.9%", "ten percent boundary resists floating-point noise and rounding across levels")
check(heatRecords.compactMap(\.consumptionPercent) == [40,10,20], "smallest positive period and opening balances survive top-ups")
check(abs((UsageHistoryEntry.averageConsumption(heatRecords) ?? -1) - 70.0/3) < 0.0001, "three providers contribute equal weight")
let resetTime = start.addingTimeInterval(4).timeIntervalSince1970 * 1000
for (offset, used, reset) in [(3.0,30.0,resetTime),(5.0,12.0,resetTime + 86400000)] {
    var cycle = window("本周",100-used)
    cycle["resetAt"] = reset
    heatLedger.record(snapshot: snap([provider("codex",[cycle])],offset), now: start.addingTimeInterval(offset))
}
check(heatLedger.latest(provider:"codex")?.consumptionPercent == 12, "post-reset use starts with the new cycle even below previous usage")
var missingBase = UsageHistoryEntry(date:"2026-01-01",provider:"deepseek")
missingBase.dailyTotals = ["CNY":2]
missingBase.balanceUnit = "CNY"
check(missingBase.consumptionPercent == nil && UsageHistoryEntry.averageConsumption(heatRecords + [missingBase]) == UsageHistoryEntry.averageConsumption(heatRecords), "missing opening amount is excluded without diluting the mean")
missingBase.openingBalances = ["fixture":0]
check(missingBase.consumptionPercent == nil,"a zero opening amount has no defined percentage")
for (id, steps) in [("sparse",1),("frequent",75)] {
    for i in 0...steps {
        let remaining = 100.0 - Double(i) * 30.0 / Double(steps)
        let sample = provider(id,[window("每日",remaining),window("本周",99)])
        heatLedger.record(snapshot:snap([sample], Double(i)), preferredWindows:[id:"每日"], now:start.addingTimeInterval(Double(i)))
    }
}
check(heatLedger.latest(provider:"frequent")?.consumptionPercent == 30 && heatLedger.latest(provider:"sparse")?.consumptionPercent == 30, "75 small changes and one large change give the same daily heat using the chosen period")
var knownZero = boundaryFirst
knownZero.dailyTotals = ["周期：本周":0]
check(UsageHistoryEntry.averageConsumption([knownZero, missingBase]) == 0 && UsageLevel.forDay([knownZero, missingBase]) == .spent, "only the comparable zero enters the mean and confirmed spending remains visible")
let zen = provider("opencode", [credit("$0.50", "USD")])
let trae = provider("trae", [window("快速",55), window("慢速",45), window("基础",40), credit("12")])
let zero = provider("deepseek", [credit("¥0","CNY")], ["balance": 0])
check(zen.category == "现金余额" && trae.displayPrimaryValue == "12" && trae.riskMetric?.kind == "credit", "Zen / mixed Trae")
let debt = provider("deepseek", [credit("¥-12.00","CNY")])
check(QuotaStyle.remainingNumber(debt) == -12 && snap([debt]).menuBarItem(for: debt.id)?.value.contains("-12") == true, "signed debt")
for list in [[codex, trae, zero], [zero, trae, codex]] {
    check(snap(list).worstProviderID() == "deepseek", "exhaustion wins")
}
check(snap([zero, provider("opencode",[window("本周",0)])]).mostUrgent.count == 2, "equal exhaustion")
func cash(_ id: String, _ balance: Double) -> ProviderStatus {
    provider("deepseek",[credit("$\(balance)","USD")],["localAccountID":id,"balance":balance])
}
service.config.set("providers.deepseek.activeAccount","A")
service.apply(snap([cash("A",100),codex]))
service.config.set("providers.deepseek.activeAccount","B")
service.apply(snap([cash("B",1)],1), only:["deepseek"])
check(UsageTracker.shared.todaySpent(for:"deepseek") == 0, "A100 to B1 no false spending")
service.apply(snap([cash("B",0.5)],2), only:["deepseek"])
check(UsageTracker.shared.todaySpent(for:"deepseek") == 0.5, "same account delta")
let fail = provider("deepseek",[],["status":"error","error":"network is unreachable","localAccountID":"B"])
service.apply(snap([fail],3), only:["deepseek"])
check(service.snapshot?.provider(withID:"deepseek")?.cached == true && service.snapshot?.provider(withID:"deepseek")?.sampledAt == snap([],2).updatedAt && service.snapshot?.worstProviderID() == "codex", "partial failure excludes stale balance")
let point = provider("workbuddy",[credit("700")],["consumed":300])
service.apply(snap([point],4))
service.apply(snap([point],5))
let entry = HistoryStore.shared.latest(provider:"workbuddy")
check(entry?.activity == 0 && entry?.dailyDelta == 0, "unchanged lifetime counter")
let legacy = UsageHistoryEntry(date:"2026-11-01", provider:"workbuddy", usedPercent:88, consumed:900)
check(!legacy.hasObservation && legacy.activity == 0, "legacy cumulative values are unknown")
check(HistoryStore.shared.latest(provider:"deepseek")?.deltaUnit == "USD", "history currency")
let small = MenuBarIcon.make(provider:"codex", value:"83", remaining:83, scale:1.43 * 1.2)
let large = MenuBarIcon.make(provider:"codex", value:"83", remaining:83, scale:1.43 * 1.5)
check(small.size.width < large.size.width, "relative scale 1.20 and 1.50")

for (amount, unit, expected) in [(2.0, "周期：本周", "本周 2%"), (0.5, "周期：本日", "本日 0.5%"), (2, "积分", "2 积分")] {
    check(HistoryWindowController.displayConsumption(amount, unit: unit) == expected, "history display " + expected)
}
check(HistoryWindowController.displayConsumption(0.00043, unit: "CNY").hasPrefix("<") &&
      HistoryWindowController.displayConsumption(0.004, unit: "积分") == "<0.01 积分" &&
      !HistoryWindowController.displayConsumption(0, unit: "CNY").hasPrefix("<"), "tiny charges remain distinct from zero")
var walletAndWindow = UsageHistoryEntry(date:"2026-11-18",provider:"trae")
walletAndWindow.dailyTotals = ["积分":4, "周期：本周":0]
check(HistoryWindowController.consumptionLines(walletAndWindow) == ["4 积分"], "zero window does not hide wallet spend")
walletAndWindow.dailyTotals = ["积分":4, "周期：本周":2]
check(HistoryWindowController.consumptionLines(walletAndWindow) == ["4 积分","本周 2%"], "wallet spend precedes independent window")
var mixedUsage = UsageHistoryEntry(date:"2026-11-18",provider:"codex")
mixedUsage.dailyTotals = ["周期：本周":3, "个百分点":6]
var multiWindowHistory = UsageHistoryEntry(date:"2026-11-24", provider:"opencode")
multiWindowHistory.dailyTotals = ["周期：5 小时":4, "周期：本周":2, "周期：本月":1]
multiWindowHistory.windowResets = ["5 小时":3]
check(HistoryWindowController.consumptionLines(multiWindowHistory) == ["5 小时 4%"], "history shows consumption, not reset count")
check(HistoryWindowController.consumptionLines(mixedUsage) == ["本周 3%"], "only the known three percent appears in history")
mixedUsage.dailyTotals = ["周期：本周":0, "周期：5 小时":0, "周期：本月":0]
check(HistoryWindowController.consumptionLines(mixedUsage) == ["0%"], "three unused windows produce one zero")
mixedUsage.dailyTotals = ["个百分点":6]
check(HistoryWindowController.consumptionLines(mixedUsage).isEmpty, "unknown units never invent a generic 已使用 row")
check(UsageLevel.forDay([mixedUsage, knownZero]) == .spent && UsageLevel.forDay([]) == .unrecorded && UsageLevel.forDay([knownZero]) == .none, "November 17: spending, no record and measured zero have distinct fills")
mixedUsage.dailyTotals = ["个百分点":6, "周期：本周":6]
mixedUsage.referenceWindow = "本周"
check(mixedUsage.consumptionPercent == 6 && HistoryWindowController.consumptionLines(mixedUsage) == ["本周 6%"], "November 18: weekly six survives an unscoped six without adding the two")
var resetUsage = UsageHistoryEntry(date: "2026-11-23", provider: "codex")
resetUsage.dailyTotals = ["周期：本周": 3]
resetUsage.windowResets = ["5 小时": 2]
check(HistoryWindowController.consumptionLines(resetUsage) == ["本周 3%"], "window resets are not consumption")
check(UsageHistoryEntry.averageConsumption([mixedUsage, knownZero, missingBase]) == 3 && UsageLevel.forDay([mixedUsage, knownZero, missingBase]) == .light, "six and a comparable zero average to three even with an unconvertible wallet")
var oldTagged = mixedUsage
oldTagged.dailyTotals = nil
oldTagged.dailyDelta = 6
oldTagged.deltaUnit = "周期：本周"
check(oldTagged.consumptionPercent == 6, "stored daily delta with a named period matches the detail ledger")
oldTagged.deltaUnit = "个百分点"
check(oldTagged.consumptionPercent == nil, "a reference window never relabels an unscoped delta")
for (amount, expected) in [(0.01,UsageLevel.light),(9.999,.light),(10,.medium),(29.99,.medium),(30,.dark)] {
    var entry = knownZero
    entry.dailyTotals = ["周期：本周":amount]
    check(UsageLevel.forDay([entry]) == expected,"calendar boundary " + String(amount))
}
mixedUsage.dailyTotals = ["周期：本周":0, "周期：5 小时":5]
mixedUsage.referenceWindow = "本周"
check(UsageLevel.forDay([mixedUsage]) == .light, "smallest positive window drives the heat level")
let menuSample = MenuBarIcon.make(provider:"codex", value:"78", remaining:78)
do {
    let next = MenuBarIcon.make(provider: "codex", value: "78", remaining: 78.2, reusing: menuSample)
    check(next.foreground === menuSample.foreground && next.progress !== menuSample.progress,
          "same displayed quota reuses template but refreshes exact percentage")
    check(MenuBarIcon.make(provider: "codex", value: "79", remaining: 79, reusing: next).foreground !== next.foreground &&
          MenuBarIcon.make(provider: "trae", value: "78", remaining: 78, reusing: next).foreground !== next.foreground &&
          MenuBarIcon.make(provider: "codex", value: "78", remaining: nil, reusing: next).foreground !== next.foreground &&
          MenuBarIcon.make(provider: "codex", value: "78", remaining: 78, scale: 1.5, reusing: next).foreground !== next.foreground,
          "menu foreground tracks provider value metric type and scale")
    let local = MenuBarIcon.make(provider: "local-fixture", value: "78", remaining: 78)
    check(MenuBarIcon.make(provider: "local-fixture", value: "78", remaining: 78, reusing: local).foreground !== local.foreground,
          "a changed local icon can be reloaded even with the same quota")
}
let walletSample = MenuBarIcon.make(provider:"deepseek", value:"¥8", remaining:nil)
check(menuSample.foreground.isTemplate && walletSample.foreground.isTemplate, "logo, percentage and plain balance use native status item tint")
check(menuSample.progress != nil && menuSample.progress?.isTemplate == false && walletSample.progress == nil, "only a quota progress line is separately colored")
let november = FlexibleDateParser.date(from: "2026-11-17")!
let dates = Set((0..<18).map { HistoryStore.dayKey(Calendar.current.date(byAdding: .day, value: -$0, to: november)!) })
check(dates.filter { $0.hasPrefix("2026-11") }.count == 17 &&
      HistoryWindowController.currentStreak(activeDates: dates, now: november) == 18, "October 31 through November 17")
let _ = NSApplication.shared
func views(_ root: NSView) -> [NSView] { [root] + root.subviews.flatMap(views) }
func labels(_ root: NSView) -> [String] { views(root).compactMap { ($0 as? NSTextField)?.stringValue } }
let settings = SettingsWindowController(service:service, checkin:CheckinService(service:service), onSaved:{}, onOpenSetup:{ _ in }, onAppearanceChanged:{}, onCheckin:{})
check(views(settings.window!.contentView!).filter { $0.identifier?.rawValue == "settings-page" }.count == 1 &&
      !views(settings.window!.contentView!).contains { $0 is AccentSwitch }, "opening general builds only the selected settings page")
settings.window?.alphaValue = 0
settings.window?.orderBack(nil)
settings.focusNavigation()
check(settings.window?.firstResponder is SettingsTabButton, "initial focus after showing settings is on navigation, never in a threshold editor")
settings.window?.orderOut(nil)
settings.updateProviderStatuses(service.snapshot)
check(!views(settings.window!.contentView!).contains { $0.identifier?.rawValue == "service-scroll" }, "poll does not construct unseen service rows")
for page in ["menubar","general","services","access","alerts"] { settings.selectPageForDebug(page) }
let settingsRoot = settings.window!.contentView!
let descendants = views(settingsRoot)
let reminder = NotificationService.reminderRequest(hour: 9)
let reminderClock = reminder?.trigger as? UNCalendarNotificationTrigger
check(reminderClock?.dateComponents.hour == 9 && reminderClock?.dateComponents.minute == 0 &&
      reminderClock?.dateComponents.timeZone?.identifier == "Asia/Shanghai" && reminderClock?.repeats == true,
      "Doubao daily reminder observes Beijing time without claiming")
check(NotificationService.reminderRequest(hour: -1) == nil && NotificationService.reminderRequest(hour: 24) == nil &&
      NotificationService.reminderRequest(hour: 0)?.identifier == NotificationService.reminderRequest(hour: 23)?.identifier,
      "Doubao reminder rejects invalid hours and replaces the same schedule")
check(descendants.contains { ($0 as? NSButton)?.title == "打开豆包" } &&
      descendants.contains { ($0 as? NSPopUpButton)?.title == "不提醒" && ($0 as? NSPopUpButton)?.numberOfItems == 25 },
      "Doubao has an explicit client action and no default reminder")
check(descendants.contains { ($0 as? AccentSwitch)?.accessibilityLabel() == "豆包工作后台自动签到"
    && ($0 as? AccentSwitch)?.isOn == false }, "automatic Doubao claim has an independent opt-in")
do {
    let isolated = QuotaService(publishWidgets: false)
    let api = CheckinService(service: isolated)
    let t = ISO8601DateFormatter.internet.date(from: "2026-12-31T16:00:00Z")!
    check(CheckinService.beijingDay(t) == "2027-01-01" && CheckinService.beijingDay(t.addingTimeInterval(-1)) == "2026-12-31",
          "Beijing check-in day rolls over independently of system time zone")
    isolated.config.set("checkin.doubao.enabled", true)
    isolated.config.set("checkin.doubao.start", "2027-01-01")
    check(api.doubaoStatus(at: t.addingTimeInterval(-1)).contains("明日起"), "first claim starts tomorrow")
    isolated.config.set("checkin.doubao.date", "2027-01-01")
    isolated.config.set("checkin.doubao.state", "pending")
    check(!api.doubaoStatus(at: t).contains("已签"), "pending is not reported as success")
    isolated.config.set("checkin.doubao.state", "confirmed")
    check(api.doubaoStatus(at: t) == "今日已签" && !api.doubaoStatus(at: t.addingTimeInterval(86400)).contains("已签"),
          "only a current server confirmation counts")
    isolated.config.set("providers.doubao.quotaRevision", "replacement")
    check(!api.doubaoEnabled && !api.doubaoStatus(at: t).contains("已签"),
          "changing Doubao credentials invalidates consent and previous account state")
}
let threshold = descendants.compactMap { $0 as? NSTextField }.first { $0.accessibilityLabel() == "DeepSeek CNY阈值" }!
for (input, expected) in [("abc",5.0), ("235000",5), ("",5), ("-1",5), ("0.5",0.5), ("0",0)] {
    threshold.stringValue = input
    _ = threshold.sendAction(threshold.action, to:threshold.target)
    check(service.config.double("style.thresholds.deepseek",default:5) == expected && Double(threshold.stringValue) == expected, "threshold '\(input)'")
}
let thresholdWidths = descendants.compactMap { $0 as? QuotaTextField }.filter { $0.accessibilityLabel()?.hasSuffix("阈值") == true }.map { $0.constraints.first { $0.firstAttribute == .width }?.constant ?? 0 }
check(thresholdWidths.count == 3 && Set(thresholdWidths) == [88], "88 pt aligned native fields")
for mode in [NSAppearance.Name.aqua, .darkAqua] {
    let previous = NSApp.appearance
    NSApp.appearance = NSAppearance(named: mode)
    let expected = mode == .aqua ? "#0B6B5E" : "#FFFFFF"
    let logos = ProviderRegistry.ids.compactMap { id -> String? in
        let mark = ProviderMarkView(provider: id, size: 24)
        guard let image = mark.subviews.first as? NSImageView, image.image != nil,
              let ink = image.contentTintColor else { return nil }
        return QuotaStyle.hex(ink.resolvedForAppearance())
    }
    check(logos.count == ProviderRegistry.ids.count && Set(logos) == [expected], "every built-in mark shares theme ink in " + mode.rawValue)
    NSApp.appearance = previous
}
var brandMasks = Set<Data>()
for descriptor in ProviderRegistry.builtins {
    let icon = ProviderLogo.image(for: descriptor.id, size: 24, color: .black)
    guard let tiff = icon?.tiffRepresentation, let bitmap = NSBitmapImageRep(data: tiff) else {
        check(false, descriptor.id + " SVG rasterizes"); continue
    }
    let mask = Data((0..<bitmap.pixelsHigh).flatMap { y in
        (0..<bitmap.pixelsWide).map { x in UInt8((bitmap.colorAt(x: x, y: y)?.alphaComponent ?? 0) > 0.5 ? 1 : 0) }
    })
    if descriptor.id == "codex" {
        func filled(_ x: Int, _ y: Int) -> Bool {
            mask[(bitmap.pixelsHigh * y / 24) * bitmap.pixelsWide + bitmap.pixelsWide * x / 24] == 1
        }
        check(filled(12, 2) && filled(12, 21) && filled(3, 12) && filled(21, 12)
            && !filled(15, 15), "Codex silhouette surrounds its transparent terminal prompt")
    }
    let fraction = Double(mask.filter { $0 == 1 }.count) / Double(mask.count)
    check(fraction > 0.03 && fraction < 0.85 && brandMasks.insert(mask).inserted,
          descriptor.shortName + " has a distinct transparent SVG silhouette")
}
do {
    let directory = service.config.url.deletingLastPathComponent().appendingPathComponent("agents")
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let url = directory.appendingPathComponent("logo-test.svg")
    try Data(contentsOf: URL(fileURLWithPath: "Resources/TheSVG/doubao.svg")).write(to: url)
    check(ProviderLogo.image(for: "logo-test", size: 24, color: .white) != nil, "external agent accepts an original theSVG asset")
    try Data("<svg/>".utf8).write(to: url)
    check(ProviderLogo.image(for: "logo-test", size: 24, color: .white) == nil, "external agent rejects an unlisted asset")
    try FileManager.default.removeItem(at: url)
} catch { check(false, "external SVG fixture setup") }
func luminance(_ color: NSColor, _ appearance: NSAppearance) -> Double {
    let rgb = color.resolvedForAppearance(appearance).usingColorSpace(.sRGB)!
    let channels = [rgb.redComponent, rgb.greenComponent, rgb.blueComponent].map {
        $0 <= 0.04045 ? $0 / 12.92 : pow(($0 + 0.055) / 1.055, 2.4)
    }
    return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2]
}
let navigation = ThemedSurfaceView()
navigation.isNavigationSurface = true
navigation.wantsLayer = true
for design in DesignTheme.allCases {
    Theme.design = design
    for mode in [NSAppearance.Name.aqua, .darkAqua] {
        let a = NSAppearance(named: mode)!
        let pairs = [Theme.text, Theme.secondary, Theme.tertiary, Theme.accent].flatMap { ink in
            [Theme.background, Theme.surface, Theme.sidebar].map { (ink, $0) }
        } + [(Theme.text, Theme.heatMedium), (Theme.mint, Theme.forest)]
        check(pairs.allSatisfy { ink, fill in
            let x = luminance(ink, a), y = luminance(fill, a)
            return (max(x, y) + 0.05) / (min(x, y) + 0.05) >= 4.5
        }, "text contrast at least 4.5:1 for " + design.title + " " + mode.rawValue)
    }
    for (reduced, contrast) in [(false, false), (true, false), (false, true), (false, false)] {
        navigation.updateMaterial(reduceTransparency: reduced, increaseContrast: contrast)
        let expected = design == .glass && !reduced && !contrast
        check(navigation.subviews.count == (expected ? 1 : 0), "material follows theme and display options")
    }
}
Theme.design = .original
let legacyStyle = ConfigStore()
legacyStyle.set("style.healthyColor", "#14B8A6")
legacyStyle.set("style.warningColor", "#F59E0B")
legacyStyle.set("style.dangerColor", "#DC2626")
QuotaStyle.apply(legacyStyle)
check(QuotaStyle.hex(QuotaStyle.healthyColor.resolvedForAppearance(NSAppearance(named: .aqua))) == "#0B6B5E" &&
      QuotaStyle.hex(QuotaStyle.warningColor.resolvedForAppearance(NSAppearance(named: .darkAqua))) == "#F5B544",
      "legacy defaults follow semantic colors without rewriting stored settings")
legacyStyle.set("style.warningColor", "#994400")
QuotaStyle.apply(legacyStyle)
check(QuotaStyle.hex(QuotaStyle.warningColor) == "#994400", "explicit user warning tint is retained")
QuotaStyle.apply(service.config)
let switches = descendants.compactMap { $0 as? AccentSwitch }
check(!switches.isEmpty && descendants.contains { $0 is NSSlider } && descendants.contains { $0 is NSPopUpButton }, "native switch / slider / popup")
final class ActionProbe: NSObject { var count = 0; @objc func change() { count += 1 } }
check(descendants.compactMap { $0 as? NSSlider }.allSatisfy { $0 is ThemeSlider }, "all sliders use the themed track")
// A stale cell can report a thumb in a previous layout's coordinate space.
// Draw into an oversized bitmap so the parent cannot hide overflowing pixels.
private final class StaleSliderCell: NSSliderCell {
    override func knobRect(flipped: Bool) -> NSRect { NSRect(x: 360, y: 0, width: 18, height: 18) }
}
func checkSliderDrawing() {
    let slider = ThemeSlider(frame: NSRect(x: 0, y: 0, width: 142, height: 24))
    slider.cell = StaleSliderCell()
    slider.minValue = 2
    slider.maxValue = 98
    for value in [2.0, 50, 98] {
        slider.doubleValue = value
        let image = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 180, pixelsHigh: 60, bitsPerSample: 8,
                                     samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                                     bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
        NSGraphicsContext.current!.cgContext.translateBy(x: 0, y: 18)
        slider.draw(slider.bounds)
        NSGraphicsContext.restoreGraphicsState()
        let x = 9 + Int((value - 2) / 96 * 124)
        check(image.colorAt(x: x, y: 22)!.alphaComponent > 0.8 &&
              image.colorAt(x: 155, y: 30)!.alphaComponent == 0 &&
              image.colorAt(x: 139, y: 4)!.alphaComponent == 0,
              "slider thumb follows value and never paints adjacent rows at \(value)")
    }
}
checkSliderDrawing()
check(descendants.compactMap { $0 as? NSPopUpButton }.allSatisfy { $0 is SettingsPopUpButton }, "all settings menus share a theme")
let probe = ActionProbe()
let toggle = AccentSwitch()
toggle.target = probe
toggle.action = #selector(ActionProbe.change)
toggle.isOn = false; toggle.isOn = true
check(probe.count == 0, "hydration sends no action")
let switchWindow = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 100, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
toggle.setAccessibilityLabel("测试开关")
switchWindow.contentView = toggle
switchWindow.orderFront(nil)
RunLoop.current.run(until: Date().addingTimeInterval(0.2))
if let control = views(toggle).compactMap({ $0 as? NSSwitch }).first {
    _ = control.accessibilityPerformPress()
    RunLoop.current.run(until: Date().addingTimeInterval(0.15))
    check(!toggle.isOn && probe.count == 1, "pressing the native switch changes state and sends exactly one action")
    _ = control.accessibilityPerformPress()
    RunLoop.current.run(until: Date().addingTimeInterval(0.15))
    check(toggle.isOn && probe.count == 2, "native switch reverses with one additional action")
} else { check(false, "tinted switch hosts a native switch") }
switchWindow.orderOut(nil)
let setup = SetupWindowController(provider:"opencode",service:service,onSaved:{})
let setupRoot = setup.window!.contentView!
if let segments = views(setupRoot).compactMap({ $0 as? NSSegmentedControl }).first {
    for index in [1, 0] {
        segments.selectedSegment = index; _ = segments.sendAction(segments.action,to:segments.target)
        let buttons = views(setupRoot).compactMap { $0 as? NSButton }.map(\.title)
        check(buttons.contains(index == 1 ? "登录并自动获取" : "打开 opencode.ai"), "OpenCode mode \(index)")
    }
} else { check(false, "OpenCode mode control") }
let proxy = descendants.compactMap { $0 as? NSTextField }.first { $0.accessibilityLabel() == "系统代理" }
check(proxy?.usesSingleLineMode == true, "single-line proxy")
service.config.set("hiddenProviders", ["trae"]); try! service.config.save()
let history = HistoryWindowController()
let historyRoot = history.window!.contentView!
historyRoot.layoutSubtreeIfNeeded()
let weekdayStrip = views(historyRoot).first { $0.identifier?.rawValue == "history-weekdays" } as! NSStackView
let firstDate = views(historyRoot).compactMap { $0 as? NSButton }.first { $0.identifier?.rawValue.hasSuffix("-01") == true }!
let historyDateFormat = DateFormatter()
historyDateFormat.locale = Locale(identifier:"en_US_POSIX")
historyDateFormat.dateFormat = "yyyy-MM-dd"
let firstWeekday = Calendar.current.component(.weekday, from:historyDateFormat.date(from:firstDate.identifier!.rawValue)!)
let weekday = weekdayStrip.arrangedSubviews[(firstWeekday + 5) % 7]
check(firstDate.bounds.width >= 40 && abs(firstDate.convert(firstDate.bounds,to:historyRoot).midX - weekday.convert(weekday.bounds,to:historyRoot).midX) < 1,"calendar dates have usable width and align with weekdays")
check(historyRoot.menu == nil && !views(historyRoot).contains { $0 is NSPopUpButton || ($0 as? NSButton)?.accessibilityLabel() == "选择历史服务" }, "history has one overall view")
check(views(historyRoot).contains { $0.accessibilityLabel()?.hasPrefix("近七天本机") == true }, "seven-day trend has an accessible summary")
check(views(historyRoot).compactMap { $0 as? NSButton }.contains { $0.toolTip?.contains("当天没有用量记录") == true && $0.action != nil }, "calendar day opens accessible detail")

let todayKey = HistoryStore.dayKey(Date())
service.config.set("checkin.resultDate", todayKey)
service.config.set("checkin.results", ["trae":"already","workbuddy":"failed"])
check(CheckinService.result(for:"trae",in:service.config) == "已签到" && CheckinService.result(for:"workbuddy",in:service.config) == "签到失败", "independent check-in results")
let accounts = AccountManagerWindowController(provider:"deepseek",service:service,onChanged:{})
accounts.beginFormForDebug()
let accountButtons = views(accounts.window!.contentView!).compactMap { $0 as? NSButton }.filter { !$0.isHiddenOrHasHiddenAncestor }.map(\.title)
check(accountButtons.contains("保存账户") && !accountButtons.contains("完成") && !accountButtons.contains("添加账户"), "account form has one submit path")
do {
    let manager = AccountManagerWindowController(provider: "claude", service: service, onChanged: {})
    let view = manager.window!.contentView!
    view.layoutSubtreeIfNeeded()
    let accountHeading = views(view).compactMap { $0 as? NSTextField }.first { $0.stringValue == "Claude 账户" }
    check(accountHeading.map { view.bounds.insetBy(dx: 0, dy: 8).contains($0.convert($0.bounds, to: view)) } == true &&
          abs(view.frame.height - manager.window!.contentLayoutRect.height) < 1, "empty account title clears window chrome")
    check(descendants.compactMap { $0 as? NSButton }.contains { $0.accessibilityLabel() == "管理 Claude 账户" }, "Claude manager remains reachable without a saved account")
    check(labels(view).contains { $0.contains("Claude Code") } && !views(view).contains { $0 is NSSecureTextField }, "automatic Claude login explained before constructing manual form")
    check(views(view).contains { $0.accessibilityLabel() == "Claude 登录与接入" }, "account list retains access to login")
    manager.beginFormForDebug()
    check(views(view).contains { $0 is NSSecureTextField && !$0.isHiddenOrHasHiddenAncestor }, "Claude manual input uses a secure field")
    check((try? AccountStore.validate(["token":"  "],for:"claude")) == nil, "empty Claude credential is rejected")
}
let fake = URL(fileURLWithPath:fixture).deletingLastPathComponent().appendingPathComponent("verify.js")
try! """
const fs = require('fs');
const candidate = JSON.parse(fs.readFileSync(0,'utf8'));
const ok = process.argv.includes('--verify-stdin') && candidate.apiKey === 'accepted-fixture';
process.stdout.write(JSON.stringify({updatedAt:new Date().toISOString(),providers:[{id:'deepseek',name:'DeepSeek',status:ok?'ok':'error',metrics:[],error:ok?null:'验证失败'}]}));
""".write(to:fake,atomically:true,encoding:.utf8)
setenv("AGENT_QUOTA_COLLECTOR", fake.path, 1)
service.config.set("providers.deepseek.apiKey","previous-fixture")
try! service.config.save()
let replacement = SetupWindowController(provider:"deepseek",service:service,onSaved:{})
let form = views(replacement.window!.contentView!)
let keyField = form.compactMap { $0 as? NSSecureTextField }.first!
let submit = form.compactMap { $0 as? NSButton }.first { $0.title == "保存并验证" }!
for (input, expected) in [("rejected-fixture","previous-fixture"), ("accepted-fixture","accepted-fixture")] {
    keyField.stringValue = input
    _ = submit.sendAction(submit.action,to:submit.target)
    let deadline = Date().addingTimeInterval(12)
    while !submit.isEnabled && Date() < deadline { RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
    let resultText = labels(replacement.window!.contentView!)
    let response = resultText.contains { $0.contains(input == "accepted-fixture" ? "已连接" : "✗") }
    check(submit.isEnabled && response && ConfigStore().string("providers.deepseek.apiKey") == expected, "candidate verification \(input == "accepted-fixture" ? "commit" : "rollback")")
}

for n in [0,1,50,99,100] {
    let bar = BarView(progress:CGFloat(n)/100, color:.systemGreen)
    check(bar.accessibilityValue() as? Int == n, "remaining bar \(n)%")
}
service.config.set("providers.deepseek.quotaRevision","")
service.config.set("providers.deepseek.activeAccount","A")
service.apply(snap([cash("A",90)],8))
// Same-day re-entry now matches the history ledger. Compare each wallet only to itself.
check(UsageTracker.shared.todaySpent(for:"deepseek") == 10, "A100 to A90 across a switch records 10")
service.config.set("providers.deepseek.activeAccount","B")
service.apply(snap([cash("B",0.25)],9))
check(UsageTracker.shared.todaySpent(for:"deepseek") == 0.75, "B1 to B0.5 to B0.25 across a switch records 0.75")
check(UsageTracker.shared.todaySpent(for:"deepseek", identity:cash("A",90).identity) == 10 &&
      UsageTracker.shared.todaySpent(for:"deepseek", identity:cash("C",80).identity) == nil,
      "an inactive wallet keeps its own spend and a new wallet never inherits it")

do {
    let a = cash("A",90), b = cash("B",0.25)
    let spending = UsageTracker.shared.spending(for: [a, b, codex])
    check(spending[a] == 10 && spending[b] == 0.75 && spending[cash("C",80)] == nil && spending[codex] == nil,
          "one rendering pass reads spending by account without cross-contamination")
    let reference = DateFormatter()
    reference.locale = Locale(identifier: "en_US_POSIX")
    reference.dateFormat = "yyyy-MM-dd"
    for name in ["America/Los_Angeles", "Asia/Shanghai", "Europe/London"] {
        let zone = TimeZone(identifier: name)!
        reference.timeZone = zone
        let timestamps = ["2024-02-29T00:00:00Z","2026-12-31T16:00:00Z","2026-03-08T10:00:00Z","2026-11-01T09:00:00Z"]
        check(timestamps.allSatisfy {
            let date = ISO8601DateFormatter.internet.date(from: $0)!
            return localQuotaDay(date, timeZone: zone) == reference.string(from: date)
        }, "spending and check-in day keys match POSIX dates in " + name)
    }
}

let partial = provider("opencode",[window("本周",0.4)])
check(partial.displayPrimaryValue != "0%" && provider("opencode",[window("本周",99.6)]).displayPrimaryValue != "100%", "fractional quota preserves endpoints")
let oldDate = ISO8601DateFormatter.flexible.string(from:Date().addingTimeInterval(-86400))
let stale = provider("codex",[window("本周",83)],["sampledAt":oldDate,"cached":true])
check(NotificationService.stalenessMessage(snapshot:QuotaSnapshot(schema:1,updatedAt:ISO8601DateFormatter.flexible.string(from:Date()),sampledAt:nil,providers:[stale]), staleHours:12) != nil,"failed refresh cannot renew old sample")
func mixed(_ remaining:Double) -> ProviderStatus {
    provider("trae",[window("快速",remaining),credit("12")],["consumed":88])
}
HistoryStore.shared.record(snapshot:snap([mixed(95)],30))
HistoryStore.shared.record(snapshot:snap([mixed(70)],31))
let mixedEntry = HistoryStore.shared.latest(provider:"trae")
check(mixedEntry?.dailyTotals?["周期：快速"] == 25 && mixedEntry?.activity == 1, "mixed counters record intervals once")
HistoryStore.shared.record(snapshot:snap([provider("opencode",[credit("$10","USD")])],32))
HistoryStore.shared.record(snapshot:snap([provider("opencode",[credit("$8","USD")])],33))
check(HistoryStore.shared.latest(provider:"opencode")?.dailyTotals?["USD"] == 2,"Zen credit records USD spend")
service.config.set("providers.deepseek.activeAccount","B")
service.apply(snap([cash("A",20)],35),only:["deepseek"])
check(service.snapshot?.provider(withID:"deepseek")?.localAccountID != "A","late account result rejected")
let accountStore = AccountStore(config:service.config)
do {
    _ = try accountStore.addAccount(for:"opencode", label:"Incomplete", credentials:["workspaceId":"fixture-id"])
    check(false,"workspace alone cannot activate")
} catch { check(true,"workspace alone cannot activate") }
service.config.set("providers.opencode.mode","zen")
_ = try! accountStore.addAccount(for:"opencode",label:"Go",credentials:["apiKey":"example-fixture"])
check(service.config.string("providers.opencode.mode") == "go","Go account restores Go mode")


check(!LaunchAgentInstaller.ownsBackgroundTasks, "fixture cannot own background tasks")
let staleFirst = snap([cash("A",10)],38)
let switchedBack: [String:Any] = ["deepseek":["activeAccount":"A","selectionRevision":"again"]]
check(staleFirst.currentAccounts(in:switchedBack).providers.isEmpty, "A to B to A rejects first selection")
check(staleFirst.currentAccounts(in:["deepseek":["activeAccount":"A","quotaRevision":"new"]]).providers.isEmpty, "credential replacement rejects previous result")
let both = provider("trae",[window("快速",60),credit("10")],["consumed":90])
HistoryStore.shared.record(snapshot:snap([both],40))
let combined = HistoryStore.shared.latest(provider:"trae")
check(combined?.activity == 2 && combined?.dailyTotals?["积分"] == 2 && combined?.dailyTotals?["周期：快速"] == 35,"two units in one interval count once")
HistoryStore.shared.record(snapshot:snap([zen],41))
HistoryStore.shared.record(snapshot:snap([provider("opencode",[credit("¥200","CNY")])],42))
check(HistoryStore.shared.latest(provider:"opencode")?.dailyTotals?["CNY"] == nil, "currency switch rebases")
let healthySet = snap([provider("codex",[window("本周",100)]),provider("opencode",[window("本周",100)])])
let emptySet = snap([provider("codex",[window("本周",0)]),provider("opencode",[window("本周",0)])])
check(healthySet.riskSummary.contains("未触发警戒") && emptySet.riskSummary == "2 家已耗尽", "summary distinguishes healthy and tied exhaustion")
let panel = QuotaPopoverViewController(service:service)
_ = panel.view
let weekly83 = window("本周", 83).merging(["detail": "周五重置"]) { _, new in new }
panel.update(snapshot:snap([provider("opencode", [window("5 小时", 96), weekly83])]),error:nil,isRefreshing:false)
func togglePanel(_ id: String) {
    let button = views(panel.view).compactMap { $0 as? NSButton }.first { $0.identifier?.rawValue == "toggle-" + id }
    button?.performClick(nil)
}
check(!labels(panel.view).contains("已用 17%"), "quota details start closed")
togglePanel("opencode")
let anchoredRow = views(panel.view).compactMap { $0 as? ProviderRowView }.first { $0.providerID == "opencode" }!
let anchoredLogo = views(anchoredRow).first { $0 is ProviderMarkView }!
togglePanel("opencode")
togglePanel("opencode")
check(views(panel.view).contains { $0 === anchoredLogo } && anchoredRow.toggleButton.accessibilityLabel() == "收起 OpenCode", "repeated disclosure keeps the same logo and live button")
panel.update(snapshot:nil,error:nil,isRefreshing:true)
check(labels(panel.view).contains("96%") && labels(panel.view).contains("正在刷新…"), "in-flight refresh preserves the last available quota")
let weeklyLabels = labels(panel.view)
check(weeklyLabels.filter { $0.contains("96%") }.count == 1 && !weeklyLabels.contains("已用 17%"), "the five-hour remaining value appears once")
check(views(panel.view).compactMap { $0 as? BarView }.contains { $0.accessibilityLabel() == "本周剩余额度" }, "expanded quota bars identify their windows")
let windows = snap([provider("opencode", [window("5 小时", 96), weekly83, window("每日", 91)])])
settings.updateProviderStatuses(windows)
check(!labels(settingsRoot).contains("主额度周期"), "panel window preference has been removed")
panel.update(snapshot:windows,error:nil,isRefreshing:false)
togglePanel("opencode")
check(labels(panel.view).contains("5 小时剩余") && labels(panel.view).contains("96%") && !labels(panel.view).contains("已用 17%"), "compact row uses the smallest window")
panel.update(snapshot:snap([provider("opencode",[weekly83])]),error:nil,isRefreshing:false)
check(labels(panel.view).contains("本周剩余") && labels(panel.view).contains("83%"), "single window still names the real period")
let oneWindow = window("本周", 82).merging(["detail":"6 天后重置"]) { _,value in value }
panel.update(snapshot:snap([provider("codex",[oneWindow, window("5 小时",62)]), provider("opencode",[weekly83,window("5 小时",96)])]),error:nil,isRefreshing:false)
panel.expandForSnapshot("opencode")
panel.view.layoutSubtreeIfNeeded()
func fieldFrame(_ value: String) -> NSRect? {
    guard let item = views(panel.view).compactMap({ $0 as? NSTextField }).first(where: { $0.stringValue == value }) else { return nil }
    return item.convert(item.bounds, to: panel.view)
}
for design in [DesignTheme.claude, .glass, .original] {
    Theme.design = design
    panel.refreshAppearance()
    panel.view.layoutSubtreeIfNeeded()
    let number = fieldFrame("96%")!, name = fieldFrame("OpenCode")!
    check(number.midX > name.midX, "primary value and name follow the theme layout: " + design.title)
    check(labels(panel.view).contains("周五重置") && labels(panel.view).contains("剩 83%"), "theme switch preserves reset and expanded windows")
}
do {
    let savedDesign = Theme.design, savedAppearance = NSApp.appearance
    defer { Theme.design = savedDesign; NSApp.appearance = savedAppearance }
    for design in [DesignTheme.original, .glass, .claude] {
        Theme.design = design
        for mode in [NSAppearance.Name.aqua, .darkAqua] {
            let look = NSAppearance(named: mode)!
            NSApp.appearance = look
            look.performAsCurrentDrawingAppearance {
                let cards = QuotaPopoverViewController(service: service)
                let cardWindow = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 380, height: 520), styleMask: [.borderless], backing: .buffered, defer: false)
                cardWindow.contentView = cards.view
                cards.availableHeight = 1000
                cards.update(snapshot: snap([provider("opencode", [weekly83, window("5 小时", 96)]),
                    provider("codex", [oneWindow], ["plan":"pro"]), doubao, cash("A", 1),
                    provider("trae", [credit("3600")]), provider("workbuddy", [credit("3903")])]),
                    error: nil, isRefreshing: false)
                cardWindow.setContentSize(cards.preferredContentSize)
                func cardSizes() -> [NSSize] {
                    cards.view.layoutSubtreeIfNeeded()
                    return views(cards.view).compactMap { ($0 as? ProviderRowView)?.frame.size }
                }
                func alignedPrimaryValues() -> Bool {
                    cards.view.layoutSubtreeIfNeeded()
                    var rightEdges: [CGFloat] = []
                    for row in views(cards.view).compactMap({ $0 as? ProviderRowView }) {
                        guard let field = views(row).first(where: { $0.identifier?.rawValue == "primary-quota" }),
                              let column = views(row).compactMap({ $0 as? NSStackView }).first(where: { stack in
                                  stack.orientation == .vertical && stack.arrangedSubviews.first.map { field.isDescendant(of: $0) } == true && stack.alignment == .trailing
                              }) else { return false }
                        let frame = field.convert(field.bounds, to: row)
                        rightEdges.append(frame.maxX)
                        guard let header = column.superview,
                              abs(column.frame.midY - header.bounds.midY) <= 0.5 else { return false }
                    }
                    return rightEdges.count == 6 && Set(rightEdges).count == 1
                }
                let sizes = cardSizes()
                check(alignedPrimaryValues(), "primary values share trailing and vertical positions " + design.title + mode.rawValue)
                check(sizes.count == 6 && sizes.allSatisfy { $0 == sizes.first }, "equal collapsed card frames " + design.title + mode.rawValue)
                if design == .glass {
                    let rows = views(cards.view).compactMap { $0 as? ProviderRowView }
                    let list = rows.first?.superview as? NSStackView
                    check(list?.spacing == 0 && rows.filter(\.showsSeparator).count == 5 &&
                          rows.allSatisfy { $0.layer?.shadowOpacity == 0 && $0.layer?.borderWidth == 0 },
                          "glass uses one continuous surface with five inset separators")
                    check((468...500).contains(cards.preferredContentSize.height) && sizes.allSatisfy { (60...66).contains($0.height) },
                          "six glass rows keep room for two lines without separate card gaps")
                }
                cards.expandForSnapshot("opencode")
                check(cardSizes().filter { $0 == sizes.first }.count == 5, "only expanded card grows")
                check(alignedPrimaryValues(), "expanded metrics keep their own header center " + design.title + mode.rawValue)
                views(cards.view).compactMap { $0 as? ProviderRowView }.first { $0.providerID == "opencode" }?.toggleButton.performClick(nil)
                check(cardSizes() == sizes, "collapse restores card frames")
                for id in ["doubao", "trae", "workbuddy"] {
                    let cached = provider(id, [credit("3020")], ["cached": true, "sampledAt": oldDate])
                    let row = ProviderRowView(provider: cached, todaySpent: nil, checkinDone: false, checkinStreak: 0, onConfigure: {}, onCheckin: {})
                    let fields = views(row).compactMap { $0 as? NSTextField }
                    let ink = fields.first { $0.stringValue == "3,020" }?.textColor
                    let dot = views(row).compactMap { $0 as? StatusDotView }.first
                    check(ink.map { QuotaStyle.hex($0) } == QuotaStyle.hex(Theme.text)
                        && !fields.contains { $0.stringValue.contains("缓存") }
                        && dot?.toolTip?.contains("缓存") == true,
                        "cached wallet row " + id + " " + design.title + " " + mode.rawValue)
                }
            }
        }
    }
}
let alignedValues = ["62%", "96%", "剩 83%"].compactMap(fieldFrame)
let rightEdges = alignedValues.map(\.maxX)
check(rightEdges.count == 3 && (rightEdges.max()! - rightEdges.min()!) < 1.1, "primary quotas and expanded window share one trailing rail")
for expandedID in ["opencode", "codex"] {
    panel.update(snapshot:snap([provider("codex",[oneWindow,window("5 小时",62)]), provider("opencode",[weekly83,window("5 小时",96)])]),error:nil,isRefreshing:false)
    panel.expandForSnapshot(expandedID)
    panel.view.layoutSubtreeIfNeeded()
    let providerRows = views(panel.view).compactMap { $0 as? ProviderRowView }
    let aligned = providerRows.compactMap { row -> (CGFloat,CGFloat,CGFloat)? in
        let children = views(row)
        guard let logo = children.first(where: { $0 is ProviderMarkView }),
              let name = children.compactMap({ $0 as? NSTextField }).first(where: { ["Codex","OpenCode"].contains($0.stringValue) }),
              let button = children.first(where: { $0.identifier?.rawValue.hasPrefix("toggle-") == true }) else { return nil }
        let mark = logo.convert(logo.bounds,to:row), title = name.convert(name.bounds,to:row), action = button.convert(button.bounds,to:row)
        // Logo and disclosure button are centered on the full header, not
        // the title's first line; they must still share one horizontal axis.
        guard abs(mark.midY - action.midY) <= 1 else { return nil }
        return (mark.minX,title.minX,action.maxX)
    }
    check(aligned.count == 2 && aligned[0].0 == aligned[1].0 && aligned[0].1 == aligned[1].1 && aligned[0].2 == aligned[1].2, "logos, names and disclosure buttons align when expanding " + expandedID)
}
do {
    let fontPanel = QuotaPopoverViewController(service: service)
    _ = fontPanel.view
    let fontSnapshot = snap([provider("codex", [window("本周", 83)])])
    let savedDesign = Theme.design
    defer { Theme.design = savedDesign }
    Theme.design = .original
    fontPanel.update(snapshot: fontSnapshot, error: nil, isRefreshing: false)
    fontPanel.view.layoutSubtreeIfNeeded()
    for theme in DesignTheme.allCases {
        Theme.design = theme
        fontPanel.refreshAppearance()
        fontPanel.view.layoutSubtreeIfNeeded()
        let labels = views(fontPanel.view).compactMap { $0 as? NSTextField }
        for field in labels where ["Codex","83%","额度概览"].contains(field.stringValue) {
            let drawn = field.attributedStringValue.attribute(.font,at:0,effectiveRange:nil) as? NSFont
            check(drawn == field.font,theme.title+" draws the assigned font for "+field.stringValue)
        }
        let name = labels.first { $0.stringValue == "Codex" }?.font
        let value = labels.first { $0.stringValue == "83%" }?.font
        let expected = theme == .claude ? "Georgia" : NSFont.systemFont(ofSize:16,weight:.semibold).familyName
        check(name?.familyName == expected && value?.familyName == expected,theme.title+" compact fonts follow their overview roles")
    }
    func resetText(_ left: Double, _ detail:String) -> String? {
        let metric = window("本月",left).merging(["detail":detail,"resetAt":1893456000000]) { _,n in n }
        return QuotaReset(provider("opencode",[metric]).metrics[0])?.short
    }
    check(resetText(33,"2 小时 29 分钟后重置") == "2h 29m" && resetText(1,"2 天后重置") == "2d" &&
          resetText(0,"已达上限 · 即将重置") == "即将重置" && resetText(34,"59 分钟后重置") == "59m",
          "compact reminders preserve the collector units")
    check(resetText(100,"") == nil && resetText(100,"1 小时后重置") == nil &&
          ["剩余 2 / 5 次","-1 分钟后重置","45 小时后重置","2 天 70 分钟后重置",""].allSatisfy { resetText(45,$0) == nil },
          "no countdown from placeholder resets, malformed times or unrelated descriptions")
}
let toolsInHeader = views(panel.view).compactMap { $0 as? HeaderIconButton }
check(toolsInHeader.filter { $0.accessibilityLabel() == "用量历史" }.count == 1, "history has a dedicated header action")
var unknownConsumption = UsageHistoryEntry(date:todayKey,provider:"codex")
check(!unknownConsumption.observedZero,"unknown history stays visible")
unknownConsumption.dailyTotals = ["个百分点":0]
check(unknownConsumption.observedZero,"observed zero is foldable")
unknownConsumption.dailyTotals = ["积分":0, "个百分点":2]
check(!unknownConsumption.observedZero,"mixed nonzero history stays visible")
let crowded = snap([provider("opencode",[window("5 小时",96),weekly83]),provider("codex",[weekly83]),provider("deepseek",[credit("0.50","CNY")]),provider("workbuddy",[credit("300")]),provider("trae",[credit("700")])])
panel.availableHeight = 270
panel.update(snapshot:crowded,error:nil,isRefreshing:false)
panel.expandForSnapshot("opencode")
panel.view.layoutSubtreeIfNeeded()
func displayedServices() -> Set<String> {
    let rows = views(panel.view).compactMap { $0 as? ProviderRowView }.filter { !$0.isHiddenOrHasHiddenAncestor }
    for row in rows {
        let frame = row.convert(row.bounds, to: panel.view)
        check(panel.view.bounds.insetBy(dx: -1, dy: -1).contains(frame), "current service fits short viewport: " + row.providerID)
    }
    return Set(rows.map(\.providerID))
}
check(!views(panel.view).contains { $0 is NSScrollView } && panel.view.frame.height <= 270, "short screen has no quota scroll view")
let nextServices = views(panel.view).compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "下一页服务" }!
let previousServices = views(panel.view).compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "上一页服务" }!
for _ in 0..<5 where previousServices.isEnabled { previousServices.performClick(nil) }
panel.view.layoutSubtreeIfNeeded()
var reached = displayedServices()
for _ in 0..<5 where nextServices.isEnabled {
    nextServices.performClick(nil)
    panel.view.layoutSubtreeIfNeeded()
    reached.formUnion(displayedServices())
}
check(reached == Set(crowded.providers.map(\.id)), "every service reachable without scrolling at 270 pt")
panel.availableHeight = 235
let manyWindows = [weekly83, window("5 小时",96), window("每日",71), window("本月",88)]
panel.update(snapshot:snap([provider("opencode",manyWindows)]),error:nil,isRefreshing:false)
if views(panel.view).compactMap({ $0 as? NSButton }).contains(where: { $0.accessibilityLabel() == "展开 OpenCode" }) {
    panel.expandForSnapshot("opencode")
}
for _ in 0..<6 where previousServices.isEnabled && !previousServices.isHiddenOrHasHiddenAncestor { previousServices.performClick(nil) }
var detailValues = Set<String>()
for _ in 0..<6 {
    panel.view.layoutSubtreeIfNeeded()
    _ = displayedServices()
    for field in views(panel.view).compactMap({ $0 as? NSTextField }) where !field.isHiddenOrHasHiddenAncestor {
        detailValues.insert(field.stringValue)
    }
    guard !nextServices.isHiddenOrHasHiddenAncestor && nextServices.isEnabled else { break }
    nextServices.performClick(nil)
}
check(["96%", "71%", "83%", "88%"].allSatisfy { detailValues.contains($0) || detailValues.contains("剩 " + $0) }, "all expanded periods reachable at 235 pt")
panel.availableHeight = 720
let fourth = provider("trae",[window("一",70),window("二",50),window("三",30),window("第四窗口",0),credit("1200")])
panel.update(snapshot:snap([fourth]),error:nil,isRefreshing:false)
check(!views(panel.view).contains { $0.identifier?.rawValue == "toggle-trae" } && labels(panel.view).contains { $0.contains("第四窗口") },"limiting fourth window has row detail")
let marks = views(panel.view).compactMap { $0 as? ProviderMarkView }
check(marks.count == 1 && marks.allSatisfy { mark in
    let hasLogo = mark.subviews.contains { ($0 as? NSImageView)?.image != nil }
    return hasLogo && (mark.layer?.backgroundColor?.alpha ?? 0) == 0 && (mark.layer?.borderWidth ?? 0) == 0
}, "panel service marks display only the logo on a transparent surface")
check(labels(panel.view).contains("额度概览") && !labels(panel.view).contains("当前最紧张"), "low quota never replaces the overview title")
panel.update(snapshot:emptySet,error:nil,isRefreshing:false)
let tiedLabels = labels(panel.view)
check(tiedLabels.contains { $0.contains("已显示 2 项服务") } && !tiedLabels.contains("并列"), "overview counts displayed services without ranking tied accounts")
panel.update(snapshot:nil,error:nil,isRefreshing:true,isOffline:true)
check(views(panel.view).compactMap { $0 as? NSTextField }.contains { !$0.isHidden && $0.stringValue == "网络未连接" }, "offline overview state remains visible without a snapshot")
panel.update(snapshot:snap([]),error:nil,isRefreshing:false)
var selectedServices = false
panel.onSelectServices = { selectedServices = true }
let choose = views(panel.view).compactMap { $0 as? NSButton }.first { $0.title == "选择显示的服务…" }
_ = choose?.sendAction(choose?.action,to:choose?.target)
check(selectedServices,"empty state opens service selection")

let cfg = service.config
cfg.set("refreshSeconds",120)
cfg.set("proxy","auto")
try! cfg.save()
var refreshRequests = 0
let settings2 = SettingsWindowController(service:service,checkin:CheckinService(service:service),onSaved:{ refreshRequests += 1 },onOpenSetup:{_ in},onAppearanceChanged:{},onCheckin:{})
for page in ["menubar","alerts","services","access","general","appearance"] { settings2.selectPageForDebug(page) }
let settingsViews = views(settings2.window!.contentView!)
let proxy2 = settingsViews.compactMap { $0 as? NSTextField }.first { $0.accessibilityLabel() == "系统代理" }!
let interval = settingsViews.compactMap { $0 as? NSPopUpButton }.first { $0.accessibilityLabel() == "刷新频率" }!
let modePicker = settingsViews.compactMap { $0 as? NSPopUpButton }.first { $0.accessibilityLabel() == "代理模式" }!
func pickProxyMode(_ index: Int) {
    modePicker.selectItem(at: index)
    _ = modePicker.sendAction(modePicker.action, to: modePicker.target)
}
check(proxy2.isHidden, "system proxy hides the address editor")
pickProxyMode(2)
check(!proxy2.isHidden && ConfigStore().string("proxy") == "auto", "choosing custom waits for a valid address")
func endProxy(_ input:String) {
    proxy2.stringValue = input
    settings2.controlTextDidEndEditing(Notification(name:NSControl.textDidEndEditingNotification,object:proxy2))
}
endProxy("bad proxy input")
check(ConfigStore().string("proxy") == "auto" && labels(settings2.window!.contentView!).contains("代理地址无效"),"invalid proxy preserves configuration and explains inline")
settings2.selectPageForDebug("alerts")
settings2.selectPageForDebug("general")
check(labels(settings2.window!.contentView!).contains("代理地址无效，已保留上次设置"), "returning to invalid proxy draft preserves its save feedback")
endProxy("http://127.0.0.1:7897")
check(ConfigStore().refreshSeconds == 120 && interval.titleOfSelectedItem == "120 秒","proxy edit preserves supported custom interval")
pickProxyMode(1)
check(proxy2.isHidden && ConfigStore().string("proxy") == "off", "off mode saves without typing a sentinel")
pickProxyMode(0)
check(ConfigStore().string("proxy") == "auto", "system proxy restores existing configuration format")
let tabs = settingsViews.compactMap { $0 as? SettingsTabButton }
settings2.window!.contentView!.layoutSubtreeIfNeeded()
let tabRects = tabs.map { $0.convert($0.bounds, to: nil) }
check(tabRects.count == 5 && zip(tabRects, tabRects.dropFirst()).allSatisfy {
    abs($0.midY - $1.midY) < 1 && $0.maxX <= $1.minX && $0.width >= 120
}, "all five settings tabs share one horizontal row without overlap")
check(tabs.map(\.keyEquivalent) == (1...5).map(String.init) && tabs.allSatisfy { $0.keyEquivalentModifierMask.contains(.command) }, "five settings pages have command-number shortcuts")
if let win = settings2.window, let serviceTab = tabs.first(where: { $0.title == "外观与菜单栏" }),
   let jump = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: .command,
                               timestamp: 0, windowNumber: win.windowNumber, context: nil,
                               characters: "1", charactersIgnoringModifiers: "1", isARepeat: false, keyCode: 18) {
    win.makeKeyAndOrderFront(nil)
    let handled = win.performKeyEquivalent(with: jump)
    check(handled && serviceTab.selected, "command-one opens the appearance page through the window")
    tabs.first(where: { $0.title == "运行与关于" })?.performClick(nil)
    check(tabs.first(where: { $0.title == "运行与关于" })?.selected == true, "clicking General restores its page")
    win.orderOut(nil)
}
let appearance = settingsViews.compactMap { $0 as? NSSegmentedControl }.first { $0.accessibilityLabel() == "明暗外观" }!
let themes = settingsViews.compactMap { $0 as? NSSegmentedControl }.first { $0.accessibilityLabel() == "界面主题" }!
if let window = settings2.window, let canvas = window.contentView {
    check(!window.styleMask.contains(.fullSizeContentView) &&
          [.closeButton, .miniaturizeButton, .zoomButton].allSatisfy { window.standardWindowButton($0)?.isEnabled == true },
          "settings reserves a native title bar with three working window controls")
    if let cards = themes as? ThemeChoicePicker {
        canvas.layoutSubtreeIfNeeded()
        cards.layoutSubtreeIfNeeded()
        cards.updatePreview()
        let frames = DesignTheme.allCases.indices.map(cards.cardFrame)
        check(frames.allSatisfy { cards.bounds.contains($0) } && frames.count == 4 && zip(frames,frames.dropFirst()).allSatisfy { !$0.0.intersects($0.1) }, "theme cards have disjoint targets inside the visible picker")
        check(cards.layer?.sublayers?.contains { $0.contents != nil && $0.frame == cards.bounds } == true, "theme previews share a rendered layer after layout")
        let initial = cards.selectedSegment
        func pressCard(_ index: Int, _ type: NSEvent.EventType) {
            let r = frames[index]
            let point = cards.convert(NSPoint(x:r.minX + 6, y:r.midY), to:nil)
            let event = NSEvent.mouseEvent(with:type,location:point,modifierFlags:[],timestamp:0,windowNumber:window.windowNumber,context:nil,eventNumber:1,clickCount:1,pressure:1)!
            if type == .leftMouseDown { cards.mouseDown(with:event) } else { cards.mouseUp(with:event) }
        }
        pressCard(0,.leftMouseDown)
        pressCard(2,.leftMouseUp)
        check(cards.selectedSegment == initial, "dragging off a theme card cancels selection")
    } else { check(false, "theme preview picker missing") }
    let savedDesign = Theme.design
    var stableBacking = true
    for design in [DesignTheme.glass, .claude, .original, .glass] {
        Theme.design = design
        Theme.refreshViews(canvas)
        stableBacking = stableBacking && !window.isOpaque && window.backgroundColor == .clear
    }
    Theme.design = savedDesign
    Theme.refreshViews(canvas)
    check(stableBacking, "hot switches preserve the window backing that hosts native controls")
    check(themes.focusRingType == .none && appearance.focusRingType == .none &&
          themes.acceptsFirstResponder && appearance.acceptsFirstResponder,
          "appearance pickers keep keyboard focus without a second native ring")
}
for (index, mode) in ["system", "light", "dark"].enumerated().reversed() {
    appearance.selectedSegment = index
    _ = appearance.sendAction(appearance.action, to: appearance.target)
    check(appearance.trackingMode == .selectOne && ConfigStore().string("appearance") == mode, "native appearance selection saves " + mode)
    for (choice, theme) in DesignTheme.allCases.enumerated() {
        themes.selectedSegment = choice
        _ = themes.sendAction(themes.action, to: themes.target)
        let restored = ConfigStore()
        check(restored.string("designTheme") == theme.rawValue && restored.string("appearance") == mode,
              "design and brightness restore independently: " + theme.title + "/" + mode)
    }
}
do {
    let live = SettingsWindowController(service: service, checkin: CheckinService(service: service),
                                        onSaved: {}, onOpenSetup: { _ in },
                                        onAppearanceChanged: {}, onCheckin: {})
    live.window?.makeKeyAndOrderFront(nil)
    RunLoop.current.run(until: Date().addingTimeInterval(0.1))
    live.showServicesPage()
    let oldList = views(live.window!.contentView!).compactMap { $0 as? NSScrollView }
        .first { $0.identifier?.rawValue == "service-scroll" }?.documentView as? NSStackView
    let oldCount = oldList?.arrangedSubviews.count ?? 0
    live.selectPageForDebug("appearance")
    let before = live.window?.contentView
    let saved = Theme.design
    Theme.design = saved == .claude ? .original : .claude
    live.reloadForAppearance()
    let rebuilt = live.window?.contentView
    check(before !== nil && rebuilt !== nil && (before !== rebuilt || !live.window!.isVisible),
          "a live theme change rebuilds the settings surface instead of leaving stale colors")
    check(oldCount > 0 && oldList?.arrangedSubviews.isEmpty == true,
          "theme rebuild releases hidden service rows")
    live.showServicesPage()
    check(oldList?.arrangedSubviews.count == oldCount, "service rows return on next visit")
    live.selectPageForDebug("appearance")
    func modeWidths() -> [NSLayoutConstraint] {
        let control = views(live.window!.contentView!).compactMap { $0 as? NSSegmentedControl }
            .first { $0.accessibilityLabel() == "菜单栏显示方式" }
        return control?.constraints.filter {
            $0.firstAttribute == .width && $0.secondItem == nil && $0.constant == 270
        } ?? []
    }
    live.window?.contentView?.layoutSubtreeIfNeeded()
    let initialCount = modeWidths().count
    for design in [DesignTheme.glass, .claude, .original] {
        Theme.design = design
        live.reloadForAppearance()
        for page in ["alerts", "access", "run", "appearance"] { live.selectPageForDebug(page) }
    }
    live.window?.contentView?.layoutSubtreeIfNeeded()
    // AppKit may also install its own sizing constraint at the same width.
    check(modeWidths().count == initialCount &&
          modeWidths().filter { $0.identifier == "settings-width" }.count == 1,
          "rebuilding themes reuses a single menu mode width constraint")
    Theme.design = saved
    live.window?.orderOut(nil)
}
check(DesignTheme(setting: "") == .original && DesignTheme(setting: "future-theme") == .original, "missing and unsupported themes use the original design")
let permissionLabel = settingsViews.compactMap { $0 as? ThemedLabel }.first { $0.accessibilityLabel() == "通知权限状态" }!
settings2.selectPageForDebug("alerts")
settings2.presentNotificationPermission(.authorized, presentation: "允许横幅")
let permissionIcon = settingsViews.compactMap { $0 as? StatusMarkView }.first { $0.state == .authorized }!
for design in DesignTheme.allCases {
    Theme.design = design
    for mode in [NSAppearance.Name.aqua, .darkAqua] {
        NSApp.appearance = NSAppearance(named: mode)
        settings2.reloadForAppearance()
        let expected = QuotaStyle.hex(Theme.accent.resolvedForAppearance())
        check(permissionLabel.stringValue == "允许横幅" && QuotaStyle.hex(permissionLabel.textColor!) == expected &&
              QuotaStyle.hex(permissionIcon.ink.resolvedForAppearance()) == expected, "permission glyph and text share accent in " + design.title + "/" + mode.rawValue)
    }
}
let colored = settingsViews.compactMap { $0 as? QuotaTextField }
let warn = colored.first { $0.accessibilityLabel() == "警戒阈值（%）" }!
let danger = colored.first { $0.accessibilityLabel() == "危险阈值（%）" }!
settings2.selectPageForDebug("alerts")
check(!warn.isHiddenOrHasHiddenAncestor && !danger.isHiddenOrHasHiddenAncestor, "notification thresholds and danger level share one page")
let initialFrame = settings2.window!.frame
var stablePages = true
var unneededScroll = false
for _ in 0..<10 {
    for tab in tabs {
        tab.performClick(nil)
        settings2.window!.contentView!.layoutSubtreeIfNeeded()
        unneededScroll = unneededScroll || views(settings2.window!.contentView!).contains {
            $0 is NSScrollView && $0.identifier?.rawValue != "service-scroll"
        }
        stablePages = stablePages && settings2.window!.frame == initialFrame && tab.selected
    }
}
check(!unneededScroll, "all five standard settings pages fit the visible height")
let viewport = settingsViews.first { $0.identifier?.rawValue == "settings-content" }!
for design in DesignTheme.allCases {
    Theme.design = design
    settings2.reloadForAppearance()
    for tab in tabs {
        tab.performClick(nil)
        settings2.window!.contentView!.layoutSubtreeIfNeeded()
        let page = views(viewport).first { $0.identifier?.rawValue == "settings-page" && !$0.isHiddenOrHasHiddenAncestor }!
        check(viewport.bounds.insetBy(dx: -1, dy: -1).contains(page.convert(page.bounds, to: viewport)),
              "all rows above footer in " + design.title + "/" + tab.title)
    }
}
check(stablePages, "50 settings transitions preserve window frame and selection")
tabs.first { $0.title == "通知与分级" }!.performClick(nil)
check(!warn.isHiddenOrHasHiddenAncestor, "advanced thresholds remain editable")
func submitNumber(_ field: NSTextField, _ input: String) {
    field.stringValue = input
    _ = field.sendAction(field.action, to: field.target)
}
settings2.selectPageForDebug("general")
settings2.window!.contentView!.layoutSubtreeIfNeeded()
let runtimeActions = settingsViews.compactMap { $0 as? NSButton }.filter {
    ["刷新频率", "代理模式"].contains($0.accessibilityLabel() ?? "") || ["测速", "检查", "在访达中显示"].contains($0.title)
}
check(runtimeActions.count == 5 && runtimeActions.allSatisfy { $0.frame.size == NSSize(width: 120, height: 32) },
      "runtime popups and actions share a 120 by 32 target")
settings2.selectPageForDebug("alerts")
let beforeThreshold = refreshRequests
submitNumber(warn, "54.945605")
check(warn.stringValue == "54.9" && ConfigStore().double("style.warningPercent", default: 0) == 54.9, "legacy precision agrees with persisted warning")
let warningScale = settingsViews.compactMap { $0 as? NSSlider }.first { $0.accessibilityLabel() == "警戒阈值滑块" }!
warningScale.doubleValue = 63.368674
_ = warningScale.sendAction(warningScale.action, to: warningScale.target)
check(warn.stringValue == "63.4" && warningScale.doubleValue == ConfigStore().double("style.warningPercent", default: 0), "slider, field and persisted threshold agree")
do {
    let host = settings2.window!
    host.alphaValue = 0
    host.orderBack(nil)
    host.contentView!.layoutSubtreeIfNeeded()
    func pointer(_ v: NSView, _ type: NSEvent.EventType, _ x: CGFloat) -> NSEvent {
        let p = v.convert(NSPoint(x: x, y: v.bounds.midY), to: nil)
        return NSEvent.mouseEvent(with: type, location: p, modifierFlags: [], timestamp: 0,
                                  windowNumber: host.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1)!
    }
    check(warn.pairedSlider === warningScale && danger.pairedSlider != nil && threshold is QuotaTextField &&
          (threshold as? QuotaTextField)?.pairedSlider == nil, "only percent editors have drag grips")
    warn.mouseDown(with: pointer(warn, .leftMouseDown, 10))
    warn.mouseDragged(with: pointer(warn, .leftMouseDragged, 30))
    check(warn.stringValue == "68.4" && ConfigStore().double("style.warningPercent", default: 0) == 63.4,
          "dragging the grip previews the edit without saving")
    warn.mouseDragged(with: pointer(warn, .leftMouseDragged, 1000))
    warn.mouseUp(with: pointer(warn, .leftMouseUp, 1000))
    check(warningScale.doubleValue == 99 && warn.stringValue == "99" && QuotaStyle.warningPercent == 99,
          "release caps the scrub at the warning maximum")
    warningScale.mouseDown(with: pointer(warningScale, .leftMouseDown, warningScale.bounds.maxX - 8))
    warningScale.mouseDragged(with: pointer(warningScale, .leftMouseDragged, -100))
    check(warn.stringValue == "2" && QuotaStyle.warningPercent == 99, "slider previews the exact minimum without persisting")
    warningScale.mouseDragged(with: pointer(warningScale, .leftMouseDragged, warningScale.bounds.midX))
    warningScale.mouseUp(with: pointer(warningScale, .leftMouseUp, warningScale.bounds.midX))
    check(warningScale.doubleValue == QuotaStyle.warningPercent && QuotaStyle.warningPercent < 99 &&
          Double(warn.stringValue) == QuotaStyle.warningPercent, "slider releases one synchronized value")
    check(host.makeFirstResponder(warn) && warn.currentEditor() != nil, "grip field keeps the native text editor")
    _ = host.makeFirstResponder(nil)
    submitNumber(warn, "63.4")
    func arrow(_ modifiers: NSEvent.ModifierFlags) {
        let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
                                    windowNumber: host.windowNumber, context: nil, characters: "\u{F703}",
                                    charactersIgnoringModifiers: "\u{F703}", isARepeat: false, keyCode: 124)!
        warningScale.keyDown(with: event)
    }
    arrow([])
    check(warn.stringValue == "64.4", "arrow adjusts the threshold by one point")
    arrow(.option)
    check(warn.stringValue == "64.5" && QuotaStyle.warningPercent == 64.5, "option-arrow moves a tenth and commits the preview")
    check(warningScale.accessibilityPerformDecrement() && warn.stringValue == "63.5", "accessible decrement follows the same step")
    submitNumber(warn, "63.4")
    let adjustable = ThemeSlider(frame: NSRect(x: 0, y: 0, width: 140, height: 18))
    adjustable.minValue = 0.5
    adjustable.maxValue = 1.5
    adjustable.doubleValue = 1
    adjustable.step = 0.01
    adjustable.target = probe
    adjustable.action = #selector(ActionProbe.change)
    let actions = probe.count
    check(adjustable.accessibilityPerformIncrement() && adjustable.doubleValue == 1.01 && probe.count == actions + 1,
          "scale step delivers one action")
    adjustable.isEnabled = false
    check(!adjustable.accessibilityPerformIncrement() && adjustable.doubleValue == 1.01 && probe.count == actions + 1,
          "disabled slider never edits or persists")
    let nav = tabs[0].superview!
    for i in 0..<12 { settings2.selectPageForDebug(i % 2 == 0 ? "menubar" : "alerts") }
    func markers() -> Int { nav.layer?.sublayers?.filter { $0.name == "aqb.selection" }.count ?? 0 }
    check(markers() == (QuotaMotion.reducesMotion ? 0 : 1) && !warn.isHiddenOrHasHiddenAncestor,
          "fast tab changes keep one marker and select the last page")
    RunLoop.current.run(until: Date().addingTimeInterval(0.4))
    check(markers() == 0 && warn.layer?.sublayers?.contains { $0.name == "aqb.accent" } != true,
          "temporary focus and navigation layers retire")
    host.orderOut(nil)
}
submitNumber(warn, "")
check(refreshRequests == beforeThreshold, "threshold edits never trigger quota collection")
check(warn.stringValue == "63.4" && ConfigStore().double("style.warningPercent", default: 0) == 63.4, "empty warning restores the saved threshold")
settings2.selectPageForDebug("appearance")
let paletteViews = views(settings2.window!.contentView!)
let wells = paletteViews.compactMap { $0 as? NSColorWell }.sorted { $0.tag < $1.tag }
let resetColors = paletteViews.compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "恢复主题额度颜色" }!
func switchPalette(_ design: DesignTheme) {
    Theme.design = design
    QuotaStyle.apply(service.config)
    settings2.reloadForAppearance()
}
service.config.set("style.healthyColor", "#14B8A6")
var palettes = Set<String>()
for design in DesignTheme.allCases {
    switchPalette(design)
    palettes.insert(QuotaStyle.hex(wells[0].color))
}
check(palettes.count == DesignTheme.allCases.count && !resetColors.isEnabled, "saved historical default follows all four designs")
wells[0].color = Theme.hex(0x14B8A6)
_ = wells[0].sendAction(wells[0].action, to: wells[0].target)
switchPalette(.glass)
check(QuotaStyle.hex(wells[0].color) == "#14B8A6" && ConfigStore().bool("style.customColors.healthyColor", default: false), "explicit historical default stays custom across designs")
resetColors.performClick(nil)
check(!resetColors.isEnabled && QuotaStyle.hex(wells[0].color) == QuotaStyle.hex(Theme.quotaHealthy.resolvedForAppearance()), "reset restores theme role immediately")
for input in ["44.5", "46", "47"] {
    submitNumber(warn, input)
    check(Double(warn.stringValue) == Double(input) && ConfigStore().double("style.warningPercent", default:0) == Double(input), "native percent field commits " + input)
}
submitNumber(warn, "1")
check(Double(warn.stringValue) == 47, "out of range percent restores saved value")
submitNumber(warn, "2")
check(QuotaStyle.warningPercent == 2 && Double(danger.stringValue) == 1, "warning and danger boundaries stay ordered")
let serviceActions = settingsViews.compactMap { $0 as? NSButton }.filter { $0.title == "配置…" || $0.title == "账户管理…" }
check(serviceActions.allSatisfy { $0.isBordered && $0.fittingSize.height >= 24 }, "service actions have a visible target at least 24 pt high")
check(serviceActions.count == ProviderRegistry.ids.count && Set(serviceActions.compactMap { $0.accessibilityLabel() }).count == ProviderRegistry.ids.count, "one primary access path per provider")
check(serviceActions.filter { $0.title == "配置…" }.map { $0.accessibilityLabel() } == ["配置 豆包"], "only the single-source service bypasses accounts")
let dateButtons = views(historyRoot).compactMap { $0 as? NSButton }.filter { $0.isEnabled && $0.identifier?.rawValue.hasPrefix(String(todayKey.prefix(7))) == true }
if dateButtons.count > 1 {
    for day in dateButtons.suffix(2) { _ = day.sendAction(day.action,to:day.target) }
    let detail = views(historyRoot).first { $0.identifier?.rawValue == "selected-history-date" } as? NSTextField
    let parts = dateButtons.last!.identifier!.rawValue.split(separator: "-").compactMap { Int($0) }
    check(history.window?.attachedSheet == nil && detail?.stringValue == "\(parts[1])月\(parts[2])日","consecutive days have in-window details")
}
history.refreshForExternalSnapshot()
let todayCell = views(historyRoot).compactMap { $0 as? NSButton }.first { $0.identifier?.rawValue == todayKey }
check(todayCell?.toolTip?.contains(" · ") == true,"day explains observed activity")

let files = URL(fileURLWithPath:fixture).deletingLastPathComponent().appendingPathComponent("import-fixture")
let target = files.appendingPathComponent("input.json")
let backup = target.appendingPathExtension("agent-quota.bak")
let previousBytes = Data("previous fixture".utf8)
let validBytes = Data("validated fixture".utf8)
try! SetupWindowController.installVerifiedLogin(previousBytes,at:target)
try! FileManager.default.createDirectory(at:backup,withIntermediateDirectories:false)
do {
    try SetupWindowController.installVerifiedLogin(validBytes,at:target)
    check(false,"backup failure blocks import")
} catch { check((try? Data(contentsOf:target)) == previousBytes,"backup failure blocks import") }
try! FileManager.default.removeItem(at:backup)
try! SetupWindowController.installVerifiedLogin(validBytes,at:target)
let permissions = try! FileManager.default.attributesOfItem(atPath:target.path)[.posixPermissions] as? Int
check((try? Data(contentsOf:backup)) == previousBytes && (try? Data(contentsOf:target)) == validBytes && permissions == 0o600,"verified import preserves original and private file mode")

try! """
const fs = require('fs');
const id = process.argv.find(x => x.startsWith('--only=')).slice(7);
const c = JSON.parse(fs.readFileSync(0, 'utf8'));
const ok = id === 'opencode' ? ((c.mode === 'zen' && c.cookie === 'fixture-cookie' && !c.workspaceId) || c.apiKey === 'fixture-good') : c.apiKey === 'fixture-first';
setTimeout(() => console.log(JSON.stringify({updatedAt:new Date().toISOString(),providers:[{id,name:id,status:ok?'ok':'error',metrics:[]}]})),70);
""".write(to:fake,atomically:true,encoding:.utf8)
func waitFor(_ predicate: () -> Bool) {
    let end = Date().addingTimeInterval(8)
    while !predicate() && Date() < end { RunLoop.current.run(until:Date().addingTimeInterval(0.03)) }
}
cfg.set("providers.opencode",["mode":"zen","cookie":"fixture-cookie","workspaceId":"old-workspace"])
try! cfg.save()
let zenSetup = SetupWindowController(provider:"opencode",service:service,onSaved:{})
let zViews = views(zenSetup.window!.contentView!)
let work = zViews.compactMap { $0 as? NSTextField }.first { $0.accessibilityLabel()?.contains("Workspace ID") == true }!
let verifyZen = zViews.compactMap { $0 as? NSButton }.first { $0.title == "保存并验证" }!
work.stringValue = ""
_ = verifyZen.sendAction(verifyZen.action,to:verifyZen.target)
waitFor { verifyZen.isEnabled }
check(ConfigStore().string("providers.opencode.workspaceId").isEmpty && labels(zenSetup.window!.contentView!).contains { $0.contains("✓ 已连接") },"blank workspace verifies and clears stored ID")
let initialKey = cfg.string("providers.deepseek.apiKey")
keyField.stringValue = "fixture-first"
_ = submit.sendAction(submit.action,to:submit.target)
keyField.stringValue = "fixture-second"
waitFor { submit.isEnabled }
check(cfg.string("providers.deepseek.apiKey") == initialKey && labels(replacement.window!.contentView!).contains { $0.contains("请重新验证") }, "changed draft cannot receive previous success")

cfg.set("providers.opencode",["mode":"go"])
try! cfg.save()
let accountForm = AccountManagerWindowController(provider:"opencode",service:service,onChanged:{})
accountForm.beginFormForDebug()
let aRoot = accountForm.window!.contentView!
let fields = views(aRoot).compactMap { $0 as? NSTextField }
func namedField(_ label:String) -> NSTextField { fields.first { $0.accessibilityLabel() == label }! }
let accountSubmit = views(aRoot).compactMap { $0 as? NSButton }.first { $0.title == "保存账户" }!
let emptyHelp = fields.first { $0.stringValue.contains("尚未添加账户") }
check(emptyHelp?.isHiddenOrHasHiddenAncestor == true,"open form hides obsolete empty state")
namedField("账户名称").stringValue = "Fixture"
let workspace = fields.first { $0.isEditable && $0.accessibilityLabel()?.contains("Workspace") == true }!
workspace.stringValue = "workspace-only"
_ = accountSubmit.sendAction(accountSubmit.action,to:accountSubmit.target)
check(cfg.string("providers.opencode.activeAccount").isEmpty && labels(aRoot).contains { $0.contains("请填写 Go") },"account form rejects auxiliary ID alone")
namedField("API Key").stringValue = "fixture-bad"
_ = accountSubmit.sendAction(accountSubmit.action,to:accountSubmit.target)
waitFor { labels(aRoot).contains { $0.contains("验证失败") } }
check(cfg.string("providers.opencode.activeAccount").isEmpty && labels(aRoot).contains { $0.contains("验证失败") }, "rejected candidate cannot activate")
namedField("API Key").stringValue = "fixture-good"
_ = accountSubmit.sendAction(accountSubmit.action,to:accountSubmit.target)
waitFor { !cfg.string("providers.opencode.activeAccount").isEmpty }
check(ConfigStore().string("providers.opencode.apiKey") == "fixture-good" && !cfg.string("providers.opencode.activeAccount").isEmpty,"verified account and mirror saved together")
check(namedField("账户管理状态").stringValue == "已保存", "saving an account replaces the pending footer")
check(namedField("API Key").stringValue.isEmpty, "saved secret is cleared from the hidden editor")
check(cfg.string("providers.opencode.workspaceId").isEmpty, "a new Go account excludes the inactive Zen draft")
do {
    let previous = cfg.dictionary("providers.claude") ?? [:]
    cfg.set("providers.claude", [:] as [String:Any])
    try! cfg.save()
    for index in 1...5 {
        _ = try! accountStore.addAccount(for:"claude",label:"Example \(index)",credentials:["token":"fixture"])
    }
    let multi = AccountManagerWindowController(provider:"claude",service:service,onChanged:{})
    let root = multi.window!.contentView!
    check(labels(root).contains("Example 5") && labels(root).contains("当前"), "account list opens on the active account after page one")
    let earlier = views(root).compactMap { $0 as? NSButton }.first { $0.title == "上一页" }
    earlier?.performClick(nil)
    check(labels(root).contains("Example 1"), "explicit pagination can leave the active account")
    cfg.set("providers.claude",previous)
    try! cfg.save()
}
let noteThreshold = cfg.double("notifications.percent",default:20)
let originalColors = cfg.dictionary("style") ?? [:]
submitNumber(warn, "60")
check(cfg.double("notifications.percent",default:20) == noteThreshold && (cfg.dictionary("style")?["healthyColor"] as? String) == originalColors["healthyColor"] as? String,"threshold change leaves unrelated colors and notifications alone")

let typed = provider("deepseek",[["label":"说明","kind":"text","value":"示例","headlineValue":"示例"],
                               ["label":"余额","kind":"credit","value":0.25,"currency":"USD","headlineValue":"$0.25"]])
check(QuotaStyle.remainingNumber(typed) == 0.25,"text and numeric metrics decode together")
do {
    try SetupWindowController.installVerifiedLogin(Data("another fixture".utf8), at:target) { throw POSIXError(.EACCES) }
    check(false,"failed import commit rolls back")
} catch { check((try? Data(contentsOf:backup)) == previousBytes && (try? Data(contentsOf:target)) == validBytes,"failed import commit rolls back") }

let recentStamp = ISO8601DateFormatter.flexible.string(from:Date())
let partlyStale = QuotaSnapshot(schema:1,updatedAt:recentStamp,sampledAt:recentStamp,providers:[stale,provider("deepseek",[credit("$5","USD")],["sampledAt":recentStamp])])
let staleNames = NotificationService.stalenessMessage(snapshot:partlyStale,staleHours:12)?.body ?? ""
check(staleNames.contains("codex") && !staleNames.contains("deepseek"), "stale notice identifies only stale provider")
let coverageDay = views(historyRoot).compactMap { $0 as? NSButton }.first { $0.identifier?.rawValue == todayKey }
check(coverageDay != nil && coverageDay?.toolTip?.contains("未注明") == false && coverageDay?.accessibilityLabel()?.contains("比例不完整") == false,"aggregate day reports observation coverage explicitly")
let fractionalBar = BarView(progress:0.004,color:.systemRed)
check(fractionalBar.accessibilityValueDescription() == "<1%" && (fractionalBar.accessibilityValue() as? NSNumber)?.doubleValue == 0.4, "fractional accessibility value agrees with visible quota")
let board = NSPasteboard.withUniqueName()
board.clearContents()
board.setData(Data([1,2,3]), forType:.png)
keyField.stringValue = "fixture-kept"
replacement.pasteCredential(from:board)
check(keyField.stringValue == "fixture-kept" && labels(replacement.window!.contentView!).contains("剪贴板中没有可粘贴的文本"), "image clipboard preserves entry and explains failure")
board.clearContents()
replacement.pasteCredential(from:board)
check(keyField.stringValue == "fixture-kept", "empty clipboard preserves entry")
board.releaseGlobally()
let accountModeControl = views(aRoot).compactMap { $0 as? NSSegmentedControl }.first { $0.accessibilityLabel() == "账户额度模式" }!
accountForm.beginFormForDebug()
for _ in 0..<30 {
    accountModeControl.selectedSegment = 1
    _ = accountModeControl.sendAction(accountModeControl.action,to:accountModeControl.target)
    precondition(namedField("API Key").isHiddenOrHasHiddenAncestor && !namedField("Console Cookie").isHiddenOrHasHiddenAncestor)
    accountModeControl.selectedSegment = 0
    _ = accountModeControl.sendAction(accountModeControl.action,to:accountModeControl.target)
}
check(!namedField("API Key").isHiddenOrHasHiddenAncestor && namedField("Console Cookie").isHiddenOrHasHiddenAncestor,"60 Go and Zen switches expose only relevant fields")
let editionForm = AccountManagerWindowController(provider:"trae",service:service,onChanged:{})
editionForm.beginFormForDebug()
let edition = views(editionForm.window!.contentView!).compactMap { $0 as? NSPopUpButton }.first { $0.accessibilityLabel() == "Trae 版本" }!
check(edition.itemArray.compactMap { $0.representedObject as? String } == ProviderRegistry.traeEditions.map { $0.0 }, "Trae account and setup use identical finite editions")
// Stress the real notification qualification and dedupe path, replacing only OS delivery.
var sent: [(String,String)] = []
var acknowledgements: [(Bool) -> Void] = []
let notices = NotificationService { title, body, reply in
    sent.append((title,body))
    acknowledgements.append(reply)
}
cfg.set("notifications.enabled",true)
cfg.set("notifications.staleHours",48)
cfg.set("notifications.percent",20)
try! cfg.save()
let tomorrow = ISO8601DateFormatter.flexible.string(from: Date().addingTimeInterval(86400))
func expiring(_ left: Double, _ account: String) -> ProviderStatus {
    provider("codex",[window("本周",left)],["localAccountID":account,"subscriptionUntil":tomorrow,"subscriptionWillRenew":false])
}
notices.check(snapshot:snap([expiring(83,"fixture-A")]),config:cfg)
for ack in acknowledgements { ack(true) }; acknowledgements.removeAll()
for _ in 0..<240 { notices.check(snapshot:snap([expiring(1,"fixture-A")]),config:cfg) }
check(sent.count == 2 && sent.last?.0.contains("额度偏低") == true, "expiry does not suppress low quota; 240 in-flight repeats coalesce")
for ack in acknowledgements { ack(true) }; acknowledgements.removeAll()
for _ in 0..<120 { notices.check(snapshot:snap([expiring(0,"fixture-B")]),config:cfg) }
for ack in acknowledgements { ack(true) }; acknowledgements.removeAll()
notices.check(snapshot:snap([expiring(1,"fixture-A")]),config:cfg)
check(sent.count == 3, "second account delivers once; switching back retains dedupe")
check(NotificationService.presentationText(alertsEnabled:true,style:.none).contains("未开启") && NotificationService.presentationText(alertsEnabled:true,style:.banner).contains("横幅") && NotificationService.presentationText(alertsEnabled:false,style:.banner).contains("未开启"),"OS alert setting and banner style are independent")
for (currency, value, alerts) in [("CNY", 2.0, true),("USD", 2.0, false),("USD",0.0,true)] {
    cfg.set("style.thresholds.deepseek",5.0)
    QuotaStyle.apply(cfg)
    let candidate = provider("deepseek",[credit(String(value),currency)],["balance":value])
    let notice = NotificationService.quotaAlert(for:candidate,percentLimit:20)
    check((notice != nil) == alerts && (notice?.1.contains(currency) ?? true),"threshold scope " + currency + " " + String(value))
}
var baselineOnly = UsageHistoryEntry(date:todayKey,provider:"opencode")
baselineOnly.cost = 0
baselineOnly.activeIntervals = 8
check(!baselineOnly.hasQuotaSpend, "refresh counts alone never create a spending day")
check(!baselineOnly.observedZero,"a free first sample has unknown quota consumption")
for offset in 3...242 {
    let phase = Double(offset % 2)
    let sample = provider("opencode",[window("5 小时", 100 - phase * 10),window("本周", 80 - Double(offset) / 10)])
    let sampleTime = start.addingTimeInterval(Double(offset))
    let batch = snap([sample],Double(offset))
    _ = periodLedger.record(snapshot:batch,now:sampleTime)
    _ = periodLedger.record(snapshot:batch,now:sampleTime)
}
let stressed = periodLedger.latest(provider:"opencode")
check(stressed?.activity == 242 && abs((stressed?.dailyTotals?["周期：5 小时"] ?? 0) - 1240) < 0.00001 && abs((stressed?.dailyTotals?["周期：本周"] ?? 0) - 44.2) < 0.00001,"480 history writes with resets and duplicates preserve each denominator")

settings2.selectPageForDebug("services")
do {
    let root = settings2.window!.contentView!
    root.layoutSubtreeIfNeeded()
    func handles() -> [ServiceOrderHandle] {
        views(root).compactMap { $0 as? ServiceOrderHandle }.sorted { $0.superview!.frame.minY < $1.superview!.frame.minY }
    }
    let rows = handles()
    let before = ProviderRegistry.displayOrder(service.config.stringArray("providerOrder"))
    check(rows.count == before.count && !views(root).contains { ($0 as? NSButton)?.title == "上移" || ($0 as? NSPopUpButton)?.accessibilityLabel() == "调整服务顺序" }, "one drag handle per service replaces the order picker")
    let heading = views(root).compactMap { $0 as? NSTextField }.first { $0.stringValue == "连接状态" }
    check(rows.allSatisfy { handle in
        guard let heading, let header = heading.superview, let row = handle.superview,
              let status = row.subviews.first(where: { $0.identifier?.rawValue == "service-status" }),
              let toggle = row.subviews.first(where: { $0 is AccentSwitch }) else { return false }
        // NSTextField's frame includes the leading text inset. Compare the alignment edge.
        let edge = header.convert(heading.alignmentRect(forFrame: heading.frame), to: row).minX
        return abs(status.frame.minX - edge) <= 1 && abs(status.frame.midY - toggle.frame.midY) <= 1
    }, "service statuses align under their heading on the same line as visibility controls")
    let handle = rows[2]
    let toggle = views(handle.superview!).compactMap { $0 as? AccentSwitch }.first!
    let moved = before[2]
    check(toggle.identifier?.rawValue == moved && !toggle.isDescendant(of:handle), "order and visibility share a row with independent hit targets")
    func event(_ type: NSEvent.EventType, _ row: ServiceOrderHandle, top: Bool = false) -> NSEvent {
        let point = row.convert(NSPoint(x: 8, y: row.bounds.midY), to: nil)
        let y = top ? point.y + 6 : point.y
        return NSEvent.mouseEvent(with: type, location: NSPoint(x: point.x, y: y), modifierFlags: [], timestamp: 0, windowNumber: settings2.window!.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1)!
    }
    let initialRequests = refreshRequests
    let original = service.config.stringArray("providerOrder")
    func dragToFirst() {
        handle.mouseDown(with: event(.leftMouseDown,handle))
        handle.mouseDragged(with: event(.leftMouseDragged,rows[0],top:true))
    }
    dragToFirst()
    handle.cancelOperation(nil)
    handle.mouseUp(with: event(.leftMouseUp,rows[0],top:true))
    check(ConfigStore().stringArray("providerOrder") == original, "cancelled drag does not write order")
    dragToFirst()
    check(service.config.stringArray("providerOrder") == original, "drag preview does not save intermediate positions")
    handle.mouseUp(with: event(.leftMouseUp,rows[0],top:true))
    let saved = ConfigStore().stringArray("providerOrder")
    check(saved.first == moved && saved.count == before.count && handles().first === handle, "drop from third to first persists once and reuses the service row")
    check(!handle.accessibilityPerformDecrement(), "cannot move beyond the first row")
    toggle.isOn = false
    _ = toggle.sendAction(toggle.action, to:toggle.target)
    check(ConfigStore().stringArray("hiddenProviders").contains(moved) && ConfigStore().stringArray("providerOrder") == saved, "hiding a service keeps its position")
    toggle.isOn = true
    _ = toggle.sendAction(toggle.action, to:toggle.target)
    check(!ConfigStore().stringArray("hiddenProviders").contains(moved) && handles().first === handle, "showing the service restores the same position")
    check(handle.accessibilityPerformIncrement() && handles()[1] === handle, "accessibility movement reorders a service")
    check(refreshRequests == initialRequests, "moving services never requests collection")
    views(root).compactMap { $0 as? NSButton }.first { $0.title == "恢复默认顺序" }!.performClick(nil)
    check(ConfigStore().stringArray("providerOrder") == ProviderRegistry.displayOrder([]), "reset matches initial provider order without changing visibility")
}
settings2.selectPageForDebug("menubar")
let systemMode = settingsViews.compactMap { $0 as? NSSegmentedControl }.first { $0.accessibilityLabel() == "菜单栏显示方式" }!
let fixtureURL = URL(fileURLWithPath:fixture)
let fixtureDir = fixtureURL.deletingLastPathComponent()
let originalPermissions = try! FileManager.default.attributesOfItem(atPath:fixtureDir.path)[.posixPermissions]!
let durableMode = systemMode.selectedSegment
try! FileManager.default.setAttributes([.posixPermissions:0o555],ofItemAtPath:fixtureDir.path)
systemMode.selectedSegment = 1
_ = systemMode.sendAction(systemMode.action,to:systemMode.target)
let rolledBack = systemMode.selectedSegment
try! FileManager.default.setAttributes([.posixPermissions:originalPermissions],ofItemAtPath:fixtureDir.path)
check(rolledBack == durableMode && labels(settings2.window!.contentView!).contains { $0.contains("保存失败") },"failed write rolls back displayed mode and reports failure")
let minSize = history.window!.contentMinSize
history.window!.setContentSize(minSize)
history.window!.contentView!.layoutSubtreeIfNeeded()
check(history.window!.styleMask.contains(.resizable) && minSize.width < 840 && todayCell?.accessibilityLabel()?.contains("\\n") == false,"narrow resizable history with compact date accessibility names")
history.window!.makeKeyAndOrderFront(nil)
let countDays: () -> Int = {
    views(historyRoot).compactMap { $0 as? NSButton }.filter { ($0.identifier?.rawValue).flatMap { historyDateFormat.date(from: $0) } != nil }.count
}
let originalDayCount = countDays()
let displayCalendar = Calendar(identifier: .gregorian)
let expectedMonthCount = displayCalendar.range(of: .day, in: .month, for: Date())!.count
let recentDays = Set(views(historyRoot).compactMap { ($0 as? NSButton)?.identifier?.rawValue })
check(originalDayCount == expectedMonthCount && (1...expectedMonthCount).allSatisfy {
    recentDays.contains(String(todayKey.prefix(8)) + String(format:"%02d", $0))
}, "the calendar contains only the selected natural month, including disabled future dates")
do {
    var gregorian = Calendar(identifier: .gregorian)
    gregorian.timeZone = TimeZone(identifier: "America/Los_Angeles")!
    func local(_ y: Int, _ m: Int, _ d: Int) -> Date {
        gregorian.date(from: DateComponents(year:y,month:m, day:d))!
    }
    for (date, count, rows) in [(local(2021,2,28),28,4), (local(2024,2,29),29,5),
                              (local(2026,3,31),31,6), (local(2026,11,30),30,6)] {
        let page = HistoryStore.month(containing: date, now:date, calendar:gregorian)
        check(page.days.compactMap { $0 }.count == count && page.rows == rows && page.next == nil &&
              page.days.enumerated().allSatisfy { index, date in
                  date.map { (gregorian.component(.weekday,from:$0)+5)%7 == index%7 } ?? true
              }, "Gregorian month aligns weekdays over DST: " + String(count))
    }
    let jan = local(2027,1,1)
    let current = HistoryStore.month(containing:jan, now:jan, calendar:gregorian)
    let prior = HistoryStore.month(containing:current.previous!, now:jan, calendar:gregorian)
    check(current.previous == local(2026,12,31) && prior.next == jan && current.keys == prior.keys &&
          current.keys.suffix(7).first == "2026-12-26" && current.lastAvailable == jan,
          "January 1 retains the previous December in the weekly totals")
    let march = local(2026,3,1)
    let oldest = HistoryStore.month(containing:local(2025,1,1),now:march,calendar:gregorian)
    check(oldest.firstAvailable == local(2026,1,26) && oldest.previous == nil &&
          oldest.next == local(2026,2,1) && oldest.keys.count == HistoryStore.retentionDays,
          "the oldest available month never fabricates expired data")
}
func shiftSelection(_ name: String) {
    views(historyRoot).compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == name }?.performClick(nil)
}
shiftSelection("上个月")
check(history.selectedDay.hasPrefix(String(HistoryStore.dayKey(displayCalendar.date(byAdding:.month, value:-1, to: Date())!).prefix(7))), "previous month selects an available date")
shiftSelection("下个月")
check(history.selectedDay == String(todayKey.prefix(8)) + "01", "next month starts on the first day")
shiftSelection("回到今天")
check(history.selectedDay == todayKey, "return to today across calendar pages")
shiftSelection("前一天")
let priorDate = Calendar.current.date(byAdding: .day, value: -1, to: start)!
check(labels(historyRoot).contains("\(Calendar.current.component(.month, from: priorDate))月\(Calendar.current.component(.day, from: priorDate))日"), "previous day moves across a month boundary when necessary")
shiftSelection("后一天")
check(views(historyRoot).compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "后一天" }?.isEnabled == false, "cannot navigate into tomorrow")
var intactGrid = true
var readableDetail = true
for i in 0..<30 {
    history.window!.setContentSize(i.isMultiple(of:2) ? minSize : NSSize(width:900,height:580))
    for _ in 0..<2 {
        history.refreshForExternalSnapshot()
        historyRoot.layoutSubtreeIfNeeded()
        if let strip = views(historyRoot).first(where: { $0.identifier?.rawValue == "history-weekdays" }) as? NSStackView {
            for cell in views(historyRoot).compactMap({ $0 as? NSButton }) {
                guard let key = cell.identifier?.rawValue, let stamp = historyDateFormat.date(from:key) else { continue }
                let column = (Calendar.current.component(.weekday,from:stamp) + 5) % 7
                let header = strip.arrangedSubviews[column]
                intactGrid = intactGrid && abs(header.convert(header.bounds,to:historyRoot).midX - cell.convert(cell.bounds,to:historyRoot).midX) < 1
            }
        }
        let viewport = views(historyRoot).compactMap { $0 as? NSScrollView }.first
        readableDetail = readableDetail && (viewport?.contentSize.height ?? 0) >= 120
        intactGrid = intactGrid && countDays() == originalDayCount && originalDayCount == expectedMonthCount
    }
}
history.window!.orderOut(nil)
check(readableDetail, "day detail keeps a usable viewport through refreshing and resizing")
check(intactGrid,"60 visible history transitions while resizing preserve every date cell")
check(["零消耗","<10%","10–<30%","≥30%","仅用量"].allSatisfy(labels(historyRoot).contains),"history shows numeric bands and distinguishes unscaled spend")
QuotaStyle.warningPercent = 45
QuotaStyle.dangerPercent = 20
let edgeCases: [(Double,QuotaSeverity)] = [(19.9,.critical),(20,.critical),(20.1,.tight),(45,.tight),(45.1,.healthy)]
check(edgeCases.allSatisfy { QuotaSeverity.from(remaining:$0.0) == $0.1 } && !views(panel.view).contains { $0.toolTip?.hasPrefix("颜色按剩余比例") == true }, "five threshold boundaries agree; timestamp has no conflicting legend")
let missingDay = views(historyRoot).compactMap { $0 as? NSButton }.first { $0.toolTip?.contains("当天没有用量记录") == true }
check(missingDay.map { cell in
    let visible = labels(cell).filter { !$0.isEmpty }
    return visible.count == 1 && Int(visible[0]) != nil
} == true, "calendar cell contains only its day number")
let baseTextFields = views(settingsRoot).compactMap { $0 as? QuotaTextField }
check(baseTextFields.filter { $0.accessibilityLabel()?.contains("阈值") == true }.count == 5, "all five numeric thresholds share one native editing control")
// Zero, unknown and missing readings must remain distinguishable in a single list.
var dayZero = UsageHistoryEntry(date: todayKey, provider: "codex")
dayZero.dailyTotals = ["周期：本周":0]
var balanceOnly = UsageHistoryEntry(date: todayKey, provider: "doubao", balance: 250)
balanceOnly.balanceUnit = "额度"
try! JSONEncoder().encode([dayZero,balanceOnly]).write(to:HistoryStore.shared.fileURL)
let overallHistory = HistoryWindowController()
let overallRoot = overallHistory.window!.contentView!
check(labels(overallRoot).contains("未见消耗") && labels(overallRoot).contains("仅余额") && labels(overallRoot).contains("250 额度"), "zero and balance-only days are visible together")
overallRoot.layoutSubtreeIfNeeded()
let ledgerRows = views(overallRoot).compactMap { $0 as? NSStackView }.filter{ $0.identifier?.rawValue == "ledger-row" }
let ledgerHeader = views(overallRoot).compactMap { $0 as? NSStackView }.first { $0.identifier?.rawValue == "ledger-header" }!
check(ledgerRows.count == 2 && ledgerRows.allSatisfy { row in
    zip(row.arrangedSubviews.dropFirst(), ledgerHeader.arrangedSubviews.dropFirst()).allSatisfy { a, b in
        let data = row.convert(a.alignmentRect(forFrame: a.frame), to: overallRoot)
        let heading = ledgerHeader.convert(b.alignmentRect(forFrame: b.frame), to: overallRoot)
        return abs(data.maxX - heading.maxX) <= 1 && abs(data.minX - heading.minX) <= 1
    }
}, "daily usage and balances align with the ledger headers")
check(ledgerRows.allSatisfy { row in
    let spent = row.arrangedSubviews[1]
    let remaining = row.arrangedSubviews[2]
    let distance = remaining.alignmentRect(forFrame: remaining.frame).minX - spent.alignmentRect(forFrame: spent.frame).minX
    return (remaining as? NSTextField)?.alignment == .left && (90...153).contains(distance)
}, "daily and remaining values stay paired and share leading alignment")
check(ledgerRows.allSatisfy { $0.arrangedSubviews.count == 3 && !$0.arrangedSubviews.contains { $0.accessibilityLabel()?.contains("近七日") == true } },
      "service rows only show identity, measured daily usage and remaining quota")
let missingTokens = TokenDay(date: "12/27", count: nil, spent: true)
check(missingTokens.quotaOnly && missingTokens.reading.contains("缺少本机 Token") &&
      !TokenDay(date: "12/28", count: 1, spent: true).quotaOnly &&
      !TokenDay(date: "12/24", count: nil, spent: false).quotaOnly, "quota spend without tokens is distinct from missing and counted days")
let tokenCard = views(overallRoot).first { $0.identifier?.rawValue == "token-card" }!
check(tokenCard.enclosingScrollView == nil && views(tokenCard).contains { $0.accessibilityLabel()?.hasPrefix("近七天本机") == true } && !labels(tokenCard).contains("Codex") && !labels(tokenCard).contains("OpenCode") && !labels(tokenCard).contains("其他"), "absent sources never leave names or placeholders in the token card")
if let trend = views(tokenCard).first(where: { $0.accessibilityLabel()?.hasPrefix("近七天本机") == true }) {
    let location = trend.convert(NSPoint(x: trend.bounds.width * 4.5 / 7, y: 60), to: nil)
    let event = NSEvent.mouseEvent(with: .leftMouseDown, location: location, modifierFlags: [], timestamp: 0,
        windowNumber: overallHistory.window!.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1)!
    trend.mouseDown(with: event)
    let expected = Calendar.current.date(byAdding: .day, value: -2, to: Date())!
    check(overallHistory.selectedDay == HistoryStore.dayKey(expected), "selecting a missing token day opens its quota details")
    let today = views(overallRoot).compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "回到今天" }!
    _ = today.sendAction(today.action, to: today.target)
    check(overallHistory.selectedDay == todayKey, "today restores the end of the token chart")
}
overallHistory.refreshForExternalSnapshot()
check(!views(overallRoot).contains { ($0 as? NSButton)?.title.contains("零消耗服务") == true }, "refresh keeps zero rows inline")
overallHistory.close()
do {
    var measured = UsageHistoryEntry(date: todayKey, provider:"codex")
    measured.dailyTotals = ["周期：本周": 14]
    measured.remainingPercent = 78
    try! JSONEncoder().encode([measured,balanceOnly]).write(to:HistoryStore.shared.fileURL)
    let view = HistoryWindowController()
    let fields = views(view.window!.contentView!)
    check(labels(view.window!.contentView!).contains("14% 周额度") &&
          !fields.contains { $0.accessibilityRole() == .levelIndicator },
          "daily amount comes first without an empty percentage track")
    measured.dailyTotals = ["周期：本周": 0.0001]
    check(HistoryWindowController.consumptionLines(measured, weeklyFloor: true) == ["本周 >0%"],
          "a tiny lower bound never becomes a conflicting greater-than and less-than label")
    measured.dailyTotals = ["周期：本周": 19.998]
    check(HistoryWindowController.consumptionLines(measured, weeklyFloor: true) == ["本周 ≥19.99%"],
          "a lower bound never rounds up")
    var used = UsageHistoryEntry(date: todayKey, provider: "workbuddy", balance: 3389)
    used.identity = "first"
    used.balanceUnit = "积分"
    used.dailyTotals = ["积分": 21.05]
    used.openingBalances = ["first": 3403]
    let previousKey = HistoryStore.dayKey(Calendar.current.date(byAdding: .day, value: -1, to: Date())!)
    var past = UsageHistoryEntry(date: previousKey, provider: used.provider)
    past.identity = used.identity
    past.balanceUnit = used.balanceUnit
    func trend() -> String? { HistoryWindowController.comparison(used, previous: past)?.caption }
    check(trend() == nil, "missing yesterday is not an increase")
    past.dailyTotals = ["积分": 0]
    check(trend() == "前一天未见消耗", "a small wallet change is readable next to an observed zero")
    try! JSONEncoder().encode([used, past]).write(to: HistoryStore.shared.fileURL)
    view.refreshForExternalSnapshot()
    let walletRoot = view.window!.contentView!
    check(labels(walletRoot).contains("21.05 积分") && labels(walletRoot).contains("前一天未见消耗"),
          "the history row shows the real wallet amount with yesterday's observed state")
    past.dailyTotals = ["积分": 21.04999]
    check(trend() == nil, "equal visible amounts do not show a trend")
    past.dailyTotals = ["积分": 25]
    check(trend() == "低于前一天", "compare point amounts directly")
    past.identity = "other"
    check(trend() == nil, "no comparison across accounts")
    past.identity = used.identity
    past.openingBalances = ["first": 20, "other": 40]
    check(trend() == nil, "mixed wallets cannot be compared")
    past.openingBalances = nil
    past.dailyTotals = ["积分": -1]
    check(trend() == nil, "invalid totals never produce trends")
    past.dailyTotals = ["周期：本周": 5]
    check(trend() == nil, "no comparison across units")
    view.close()
}
// Compare accounting paths when an old service sample arrives in a new envelope.
let faultLedger = HistoryStore(configURL: URL(fileURLWithPath: fixture).deletingLastPathComponent()
    .appendingPathComponent("fault-ledger/config.json"))
for (i, balance, observed) in [(0, 100, 0), (1, 90, 1), (2, 100, 0), (3, 90, 3), (4, 150, -86400), (5, 90, 5)] {
    let stamp = ISO8601DateFormatter.flexible.string(from: start.addingTimeInterval(Double(3600 + observed)))
    let sample = provider("deepseek", [credit(String(balance), "CNY")],
                          ["balance": balance, "account": "clock-fixture", "sampledAt": stamp])
    let batch = snap([sample], Double(3600 + i))
    UsageTracker.shared.record(snapshot: batch, only: ["deepseek"])
    check(faultLedger.record(snapshot: batch, now: start), "accept history batch " + String(i))
}
check(UsageTracker.shared.todaySpent(for: "deepseek") == 10 &&
      faultLedger.latest(provider: "deepseek")?.dailyTotals?["CNY"] == 10,
      "late, duplicate and yesterday's samples cannot re-bill today's wallet")
let savedHistory = try! Data(contentsOf: faultLedger.fileURL)
try! FileManager.default.setAttributes([.posixPermissions: 0o200], ofItemAtPath: faultLedger.fileURL.path)
let whileUnreadable = faultLedger.record(snapshot: snap([codex]), now: start)
try! FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: faultLedger.fileURL.path)
check(!whileUnreadable && (try? Data(contentsOf: faultLedger.fileURL)) == savedHistory,
      "unreadable history refuses writes and preserves original bytes")
check(faultLedger.record(snapshot: snap([codex]), now: start) &&
      faultLedger.latest(provider: "deepseek") != nil && faultLedger.latest(provider: "codex") != nil,
      "restoring permission allows appending alongside original history")
// A new store for each observation exercises the persisted restart boundary.
func replayCodex(_ name: String, _ readings: [(Int, Int, Int)]) -> Double? {
    let url = URL(fileURLWithPath: fixture).deletingLastPathComponent().appendingPathComponent(name + "/config.json")
    for (second, used, end) in readings {
        let metric = window("本周", Double(100 - used)).merging(["resetAt": start.addingTimeInterval(Double(end)).timeIntervalSince1970 * 1000]) { _, new in new }
        let store = HistoryStore(configURL: url)
        guard store.record(snapshot: snap([provider("codex", [metric])], Double(second)), now: start) else { return nil }
    }
    return HistoryStore(configURL: url).latest(provider: "codex")?.dailyTotals?["周期：本周"]
}
check(replayCodex("codex-moved", [(0,48,300000),(5,12,390000),(10,21,390001)]) == 9,
      "a moved weekly deadline rebases without charging the new starting amount")
check(replayCodex("codex-delayed", [(0,48,300000),(5,12,390000),(6,48,300000),(10,21,390000)]) == 9,
      "a late earlier weekly deadline cannot undo a rebase")
do {
    let store = HistoryStore(configURL: usageHome.appendingPathComponent("open-rolling/config.json"))
    for (t,used,end) in [(0.0,10.0,300000.0),(5,13,390000)] {
        var m = window("本周",100-used)
        m["resetAt"] = start.addingTimeInterval(end).timeIntervalSince1970 * 1000
        store.record(snapshot:snap([provider("opencode",[m])],t),now:start.addingTimeInterval(t))
    }
    check(store.latest(provider:"opencode")?.consumptionPercent == 3, "non-Codex moving expiry still counts positive use")
}
check(replayCodex("codex-shift", [(0,48,300000),(5,47,300001),(10,48,300000)]) == 0,
      "one-second deadline rounding does not rebase a weekly meter")
do {
    let root = usageHome.appendingPathComponent("meter")
    let logs = root.appendingPathComponent(".codex/sessions")
    try! FileManager.default.createDirectory(at:logs,withIntermediateDirectories:true)
    let reset = start.timeIntervalSince1970 + 604800
    let json = #"{"timestamp":"\#(usageStamp)","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":1}},"rate_limits":{"limit_id":"codex","primary":{"window_minutes":10080,"used_percent":12,"resets_at":\#(reset)}}}}"#
    try! json.write(to:logs.appendingPathComponent("meter.jsonl"),atomically:true,encoding:.utf8)
    let first = LocalUsageStore(home:root).summarySync(for:usageDay,providers:["codex"]).firstWeekly
    var entry = UsageHistoryEntry(date:usageDay, provider:"codex", usedPercent:21)
    entry.updatedAt = ISO8601DateFormatter.flexible.string(from:start.addingTimeInterval(3600))
    entry.windows = ["本周":48]
    entry.windowEnds = ["本周":reset*1000+1000]
    check(HistoryWindowController.weeklyLowerBound(entry,first:first) == 9, "matching primary weekly log supplies a lower bound")
    entry.dailyTotals = ["周期：5 小时":2]
    check(HistoryWindowController.weeklyLowerBound(entry,first:first) == nil, "a weekly floor cannot replace other periods")
    entry.dailyTotals = ["周期：本周":10]
    check(HistoryWindowController.weeklyLowerBound(entry,first:first) == nil, "local meter never sums over known spend")
    entry.dailyTotals = nil
    entry.windowEnds = ["本周":reset*1000+60000]
    check(HistoryWindowController.weeklyLowerBound(entry,first:first) == nil, "different deadlines cannot be combined")
}
let jitter = (0...101).map { ($0, 18 + $0 % 2, 1000) }
check(replayCodex("codex-jitter", jitter) == 1, "51 rebounds to 19 percent count once across restarts")
check(replayCodex("codex-reset", [(0, 90, 10), (5, 95, 10), (11, 2, 1000), (12, 3, 1000)]) == 8, "confirmed reset counts five plus two plus one")
check(replayCodex("codex-restart", [(0, 18, 1000), (1, 19, 1000), (1, 19, 1000), (2, 19, 1000)]) == 1, "restart with duplicate and unchanged samples")
for id in ["codex", "claude", "opencode"] {
    let store = HistoryStore(configURL: URL(fileURLWithPath: fixture).deletingLastPathComponent()
        .appendingPathComponent("dated-" + id + "/config.json"))
    func meter(_ used: Double, _ end: Double) -> [String: Any] {
        var m = window("本周", 100 - used)
        m["resetAt"] = start.addingTimeInterval(end).timeIntervalSince1970 * 1000
        return m
    }
    func record(_ offset: Double, _ meters: [[String: Any]]) {
        store.record(snapshot: snap([provider(id, meters)], offset), now: start.addingTimeInterval(offset))
    }
    record(-90, [meter(80, 10)])
    record(-60, [meter(78, 10)])
    record(0, [meter(80, 10)])
    record(1, [meter(79, 10)])
    record(2, [meter(80, 10)])
    check(store.latest(provider: id)?.consumptionPercent == 0, id + " same-window rebound across midnight is not spend")
    record(12, [meter(1, 5000)])
    record(14, [meter(98, 10)])
    let fresh = store.latest(provider: id)
    check(fresh?.remainingPercent == 99 && fresh?.updatedAt == snap([], 12).updatedAt,
          id + " expired reading cannot overwrite a fresh balance or sampling time")
    record(15, [meter(98, 10), window("本月", 88)])
    check(store.latest(provider: id)?.remainingPercent == 88, id + " mixed response accepts only current windows")
    record(16, [meter(2, 5000)])
    let last = store.latest(provider: id)
    check(last?.consumptionPercent == 2 && last?.windowResets?["本周"] == 1,
          id + " delayed readings and partial refreshes preserve the new baseline")
}
do {
    let log = HistoryStore(configURL: URL(fileURLWithPath: fixture).deletingLastPathComponent().appendingPathComponent("rollover/config.json"))
    func record(_ seconds: Double, _ short: Double, _ weekly: Double, _ balance: Double) {
        let data = [provider("codex", [window("5 小时", short), window("本周", weekly)]),
                    provider("deepseek", [credit(String(balance), "CNY")], ["balance": balance])]
        log.record(snapshot: snap(data, seconds), now: start.addingTimeInterval(seconds))
    }
    record(-100, 20, 90, 100)
    record(-60, 20, 90, 50)
    record(1, 20, 85, 50)
    record(5, 20, 84, 40)
    check(log.latest(provider:"codex")?.dailyTotals?["周期：本周"] == 6, "weekly baseline is independent across midnight")
    check(log.latest(provider:"deepseek")?.consumptionPercent == 20, "daily opening amount is from this day")
    for (i, sample) in [(1000,90),(900,190),(400,0),(395,5)].enumerated() {
        let data = provider("workbuddy", [credit(String(sample.0))], ["balance":sample.0, "consumed":sample.1])
        log.record(snapshot:snap([data],Double(i)), now:start.addingTimeInterval(Double(i)))
    }
    check(log.latest(provider:"workbuddy")?.dailyTotals?["积分"] == 105, "a counter reset is not wallet spending")
    var day = UsageHistoryEntry(date:todayKey, provider:"codex")
    day.dailyTotals = ["周期：5 小时":0, "周期：本周":5]
    check(HistoryWindowController.consumptionLines(day) == ["本周 5%"], "calendar heat and detail use the same positive period")
    for (offset, left, end) in [(-80.0,10.0,-10.0),(0,92,604790)] {
        let meter = window("本周",left).merging(["resetAt":start.addingTimeInterval(end).timeIntervalSince1970 * 1000]) { _,new in new }
        log.record(snapshot:snap([provider("claude",[meter])],offset),now:start.addingTimeInterval(offset))
    }
    check(log.latest(provider:"claude")?.dailyTotals?["周期：本周"] == 8, "first confirmed rollover credits the new window")
    let test = QuotaPopoverViewController(service:service)
    _ = test.view
    func sample(_ weekly:Double, offline:Bool = false) -> QuotaSnapshot {
        snap([provider("claude",[window("5 小时",82),window("本周",weekly)],["cached":offline,"plan":"pro"])])
    }
    test.update(snapshot:sample(65),error:nil,isRefreshing:false)
    test.update(snapshot:sample(65,offline:true),error:nil,isRefreshing:false,isOffline:true)
    check(labels(test.view).contains(where:{$0.contains("离线")}), "same numbers still update connectivity")
    let closed = sample(0)
    test.update(snapshot:closed,error:nil,isRefreshing:false)
    check(labels(test.view).contains("0%") && labels(test.view).contains("本周剩余"), "secondary exhaustion becomes visible after same first window")
    check(closed.menuBarItem(for:"claude")?.value == "0" && closed.providers[0].hasExpandableDetails, "menu and disclosure include Claude weekly exhaustion")
    check(closed.providers[0].displayPlan != "Pro 200", "non-Codex plans do not inherit Codex price tiers")
    test.update(snapshot:snap([provider("workbuddy",[credit("30")],["consumed":20])]),error:nil,isRefreshing:false)
    test.update(snapshot:snap([provider("workbuddy",[credit("130")],["consumed":20])]),error:nil,isRefreshing:false)
    check(labels(test.view).contains("130"), "same spend still updates balance after a top-up")
    settings.selectPageForDebug("services")
    settingsRoot.layoutSubtreeIfNeeded()
    let centers = views(settingsRoot).compactMap { $0 as? AccentSwitch }.filter { !$0.isHiddenOrHasHiddenAncestor }.map { $0.convert($0.bounds,to:settingsRoot).midX }
    check(centers.count >= 7 && (centers.max()! - centers.min()!) <= 1, "service visibility toggles share one column")
}

do {
    let db = usageHome.appendingPathComponent(".local/share/opencode/opencode.db")
    try! FileManager.default.createDirectory(at: db.deletingLastPathComponent(), withIntermediateDirectories: true)
    let sqlite = Process()
    sqlite.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
    let now = Int64(Date().timeIntervalSince1970 * 1000)
    sqlite.arguments = [db.path, """
        CREATE TABLE session_message(type TEXT, time_created INTEGER, data TEXT);
        INSERT INTO session_message VALUES
            ('assistant', \(now), '{"cost":2,"tokens":{"input":101,"output":13,"cacheRead":20}}'),
            ('user', \(now), '{"cost":9}'), ('assistant', \(now+60000), '{"cost":10}'),
            ('assistant', \(now), 'bad');
        """]
    try! sqlite.run()
    sqlite.waitUntilExit()
    let result = LocalUsageStore(home: usageHome).summarySync(for: HistoryStore.dayKey(Date()), providers: ["opencode"])
    check(sqlite.terminationStatus == 0 && result.tokens == 114 && result.costUSD == 2 && result.cachedTokens == 20, "calendar accepts OpenCode message schema, skips malformed, future and user rows")
    var combined = localUsage
    combined.add(result)
    check(combined.codexTokens == localUsage.tokens && combined.openCodeTokens == 114 &&
          combined.tokens == localUsage.tokens + 114, "local source amounts reconcile without adding cached reads twice")
    let moved = db.deletingLastPathComponent().appendingPathComponent("rotated.db")
    try! FileManager.default.moveItem(at: db, to: moved)
    let archived = LocalUsageStore(home: usageHome).summarySync(for: usageDay, providers: ["opencode"])
    check(archived.tokens == 114 && archived.codexTokens == 0 && archived.costUSD == 2 &&
          archived.retainedSources == ["opencode"], "missing OpenCode database uses its own retained daily totals")
    try! FileManager.default.moveItem(at: moved, to: db)
    let restored = LocalUsageStore(home: usageHome).summarySync(for: usageDay, providers: ["opencode"])
    check(restored.tokens == 114 && restored.retainedSources.isEmpty, "restored OpenCode totals never stack on retained values")
    let expired = provider("claude", [], ["status": "error", "error": "登录已过期"])
    check(NotificationService.credentialMessage(for: expired) != nil, "expired login text triggers credential notice")
}

do {
    let testHome = usageHome.appendingPathComponent("archive")
    let file = testHome.appendingPathComponent("config.json")
    let dir = FileBackup.directory(for: file)
    try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let note = dir.appendingPathComponent("config-notes.json")
    for url in [file, note] {
        try! Data("{}".utf8).write(to: url)
        try! FileManager.default.setAttributes([.modificationDate: Date.distantPast], ofItemAtPath: url.path)
    }
    let first = FileBackup.backupBeforeWrite(file, now: start)
    check(first != nil && FileBackup.backupBeforeWrite(file, now: start.addingTimeInterval(5)) == nil, "backup throttle uses copy time even for old files")
    for i in 1...21 { _ = FileBackup.backupBeforeWrite(file, now: start.addingTimeInterval(Double(i * 3700))) }
    check(FileManager.default.fileExists(atPath: note.path) && (try? FileManager.default.contentsOfDirectory(atPath: dir.path).count) == 21, "retention keeps twenty app copies and leaves unrelated JSON alone")
    let rollout = usageDir.appendingPathComponent("rollout-reordered.jsonl")
    let event = #"{"timestamp":"\#(usageStamp)","type":"event_msg","payload":{"padding":"\#(String(repeating:"a",count:800))","info":{"last_token_usage":{"total_tokens":100}},"type":"token_count"}}"#
    try! event.write(to: rollout, atomically: true, encoding: .utf8)
    let scanned = LocalUsageStore(home: usageHome).summarySync(for: usageDay, providers: ["codex"])
    check(scanned.tokens == spillToday.tokens + 100, "reordered Codex event beyond 512 bytes contributes once")
    let padded = event.replacingOccurrences(of: String(repeating: "a", count: 800),
                                             with: String(repeating: "b", count: (2 << 20) + 17))
    let splitEvents = String(repeating: "x", count: (1 << 20) - 1) + "\n" + padded + "\r\n" + event
    try! splitEvents.write(to: rollout, atomically: true, encoding: .utf8)
    let split = LocalUsageStore(home: usageHome).summarySync(for: usageDay, providers: ["codex"])
    check(split.tokens == spillToday.tokens + 200, "multi-megabyte Codex rows, CRLF and unterminated final row count once after invalid data")

    let block = 256 * 1024
    func acrossBoundary(_ line: String, _ marker: String) -> String {
        let prefix = line[..<line.range(of: marker)!.lowerBound].utf8.count
        return String(repeating: " ", count: block - prefix - 5) + line
    }
    let tokens = acrossBoundary(event, "token_count")
    let model = acrossBoundary(usageLines[0].replacingOccurrences(of: "gpt-test", with: "split-model"), "thread_settings_applied")
    let aligned = tokens + String(repeating: " ", count: block * 2 - tokens.utf8.count - 1) + "\n"
    let other = String(repeating: "z", count: block * 3 - 1) + "\n"
    try! (aligned + other + model).write(to: rollout, atomically: true, encoding: .utf8)
    let crossed = LocalUsageStore(home: usageHome).summarySync(for: usageDay, providers: ["codex"])
    check(crossed.tokens == spillToday.tokens + 100 && crossed.models.contains("split-model"),
          "markers split between reads survive long unrelated lines and an exact block ending")
    let early = usageLines[1] + String(repeating: " ", count: block * 2)
    try! (early + "\n" + event).write(to: rollout, atomically: true, encoding: .utf8)
    check(LocalUsageStore(home: usageHome).summarySync(for: usageDay, providers: ["codex"]).tokens == spillToday.tokens + 1200,
          "early marker survives later blocks without hiding the following event")
}

check(quotaPercentText(20.1) == "20.1" && quotaPercentText(45.1) == "45.1", "threshold rounding cannot change the displayed severity")
check(snap([provider("claude", [])]).menuBarItem(for: "claude")?.value == "–", "unavailable limit shows a dash instead of zero")
let otherLimit = snap([provider("codex",[window("5 小时",72),window("本周",6)])]).menuBarItem(for:"codex")
check(otherLimit?.value == "72" && otherLimit?.tooltip.contains("本周剩 6%") == true, "menu names secondary risk without replacing a usable short window")
settings.selectPageForDebug("appearance")
let paletteWells = views(settingsRoot).compactMap { $0 as? NSColorWell }
check(paletteWells.count == 3 && paletteWells.allSatisfy { !$0.isHiddenOrHasHiddenAncestor },
      "all three quota colors are visible without disclosure")
check(!views(settingsRoot).contains { ($0 as? NSButton)?.accessibilityLabel() == "展开或收起额度颜色" },
      "no redundant disclosure for inline colors")
do {
    let storeA = AccountStore()
    let storeB = AccountStore()
    let one = try storeA.addAccount(for: "trae", label: "Sample-A", credentials: ["edition": "cn"])
    let stale = ConfigStore()
    stale.set("providers.trae.accounts", [])
    let two = try storeB.addAccount(for: "trae", label: "Sample-B", credentials: ["edition": "sg"])
    do {
        try stale.save()
        check(false, "conflicting account array is rejected under the writer lock")
    } catch AccountStoreError.invalidFields {
        check(true, "conflicting account array is rejected under the writer lock")
    }
    let both = AccountStore().accounts(for: "trae").map(\.id)
    check(both.contains(one.id) && both.contains(two.id), "two settings instances adding accounts retain both changes")
    try storeB.removeAccount(withID: two.id, for: "trae")
    let replacement = try storeB.addAccount(for: "trae", label: "Sample-B", credentials: ["edition": "sg"])
    check(replacement.id != two.id, "recreated accounts never inherit another balance baseline")
    for (index, item) in [("A",100),("A",90),("B",60),("A",80)].enumerated() {
        let current = provider("deepseek", [credit(String(item.1), "CNY")], ["localAccountID":"sample-"+item.0, "balance":item.1])
        UsageTracker.shared.record(snapshot: snap([current], 80000 + Double(index)))
    }
    check(UsageTracker.shared.todaySpent(for: "deepseek") == 20, "spending survives a switch away and back without mixing accounts")
} catch { check(false,"isolated account edits succeed") }

// Transient presentation must never own the model, target or hit area.
do {
    let testService = QuotaService(publishWidgets: false)
    testService.config.set("providerOrder", ["codex","codex","opencode"])
    let testPanel = QuotaPopoverViewController(service: testService)
    let host = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    host.contentViewController = testPanel
    host.alphaValue = 0
    host.isReleasedWhenClosed = false
    testPanel.availableHeight = 850
    let state = snap([provider("codex", [window("5 小时", 82),window("本周",72)]),
                      provider("opencode",[window("5 小时",22),window("本周",37)])])
    func refreshRows() {
        testPanel.update(snapshot: state, error: nil, isRefreshing: false)
        host.setContentSize(testPanel.preferredContentSize)
    }
    func testRows() -> [ProviderRowView] { views(testPanel.view).compactMap { $0 as? ProviderRowView } }
    refreshRows()
    host.orderBack(nil)
    testPanel.setPanelVisible(true)
    let closed = testPanel.preferredContentSize
    check(testRows().count == 2, "duplicate provider order entries cannot duplicate visible services")
    let first = testRows().first!
    let button = first.toggleButton
    func tap() { _ = button.sendAction(button.action, to: button.target) }
    tap()
    check(testPanel.preferredContentSize.height > closed.height, "expand commits new height immediately")
    refreshRows()
    check(testRows().first === first && button.accessibilityLabel() == "收起 Codex", "unchanged poll preserves disclosure button and keyboard target")
    tap()
    check(testPanel.preferredContentSize == closed && button.accessibilityLabel() == "展开 Codex", "collapse restores original height and state without a delayed completion")
    for _ in 0..<60 { tap() }
    RunLoop.current.run(until: Date().addingTimeInterval(0.32))
    check(testPanel.preferredContentSize == closed && testRows().count == 2 &&
          button.layer?.animation(forKey:"aqb.reveal") == nil && button.alphaValue == 1,
          "60 interrupted disclosures finish closed with no stuck transition")
    testPanel.setPanelVisible(false)
    check(testRows().isEmpty, "dismissed quota panel releases rendered provider rows")
    refreshRows()
    check(testRows().count == 2, "reopening with the same snapshot restores both rows")
    host.orderOut(nil)
    let hidden = NSView()
    QuotaMotion.page(hidden, forward:true)
    check(hidden.layer?.animationKeys()?.isEmpty != false, "offscreen pages never start transitions")
    let log = HistoryWindowController()
    RunLoop.current.run(until: Date().addingTimeInterval(0.35))
    let root = log.window!.contentView!
    let previous = labels(root)
    log.refreshForExternalSnapshot()
    check(!previous.contains("正在读取…") && !labels(root).contains("正在读取…"), "history refresh retains token summary until replacement is ready")
}

do {
    weak var oldHistory: HistoryWindowController?
    weak var oldSettings: SettingsWindowController?
    let yesterday = HistoryStore.dayKey(Calendar.current.date(byAdding: .day, value: -1, to: Date())!)
    var savedDay = ""
    var page = -1
    autoreleasepool {
        var h: HistoryWindowController? = HistoryWindowController(selectedDay: yesterday)
        oldHistory = h
        h?.onClose = { savedDay = h?.selectedDay ?? ""; h = nil }
        h?.window?.close()
        var s: SettingsWindowController? = SettingsWindowController(service: service, checkin: CheckinService(service: service),
            onSaved: {}, onOpenSetup: { _ in }, onAppearanceChanged: {}, onCheckin: {}, initialPage: 3)
        oldSettings = s
        s?.onClose = { page = s?.selectedPage ?? -1; s = nil }
        s?.window?.close()
    }
    RunLoop.current.run(until: Date().addingTimeInterval(0.4))
    check(savedDay == yesterday && oldHistory == nil, "history closes without retaining its controller and preserves the day")
    check(page == 3 && oldSettings == nil, "settings closes without retaining its controller and preserves the page")
    let invalid = HistoryWindowController(selectedDay: "invalid")
    check(invalid.selectedDay == HistoryStore.dayKey(Date()), "an expired or invalid history selection falls back to today")
    let invalidPage = SettingsWindowController(service: service, checkin: CheckinService(service: service),
        onSaved: {}, onOpenSetup: { _ in }, onAppearanceChanged: {}, onCheckin: {}, initialPage: -1)
    check(invalidPage.selectedPage == 0, "invalid saved settings page falls back to general")
}

do {
    let route = ConfigStore()
    route.set("hiddenProviders", [String]())
    route.set("providers.doubao.enabled", true)
    route.set("providers.doubao.cookie", "  Cookie:  ")
    check(QuotaService.needsDoubaoReader(route), "empty header keeps slow screen reader isolated")
    route.set("providers.doubao.cookie", "fixture")
    check(!QuotaService.needsDoubaoReader(route), "ordinary Doubao API shares the main collection")
    route.set("providers.doubao.cookie", "")
    route.set("hiddenProviders", ["doubao"])
    check(!QuotaService.needsDoubaoReader(route), "hidden Doubao starts no secondary collector")
    route.set("hiddenProviders", [String]())
    route.set("providers.doubao.enabled", false)
    check(!QuotaService.needsDoubaoReader(route), "disabled Doubao starts no secondary collector")

    var plan = RefreshSchedule()
    let now = Date()
    plan.record(at: now, fullRefresh: true, seconds: 300, balanceEnabled: true)
    check(plan.next == now.addingTimeInterval(60), "balance sample scheduled directly at 60 seconds")
    for i in 1...4 {
        plan.record(at: now.addingTimeInterval(Double(i * 60)), fullRefresh: false, seconds: 300, balanceEnabled: true)
    }
    check(plan.next == plan.full && plan.full == now.addingTimeInterval(300), "balance checks never postpone full refresh")
    plan.record(at: now, fullRefresh: true, seconds: 300, balanceEnabled: false)
    check(plan.next == now.addingTimeInterval(300), "disabled balance provider adds no intervening wakeups")
    plan.record(at: now, fullRefresh: true, seconds: -1, balanceEnabled: true)
    check(plan.next == now.addingTimeInterval(30), "invalid intervals cannot produce a busy loop")
}

do {
    let store = LocalUsageStore(home: usageHome)
    let days = [usageDay, HistoryStore.dayKey(Calendar.current.date(byAdding: .day, value: -1, to: start)!)]
    var unwantedCallback = false
    let cancelled = store.summaries(for: days, providers: ["codex"]) { _ in unwantedCallback = true }
    cancelled.cancel()
    var batch = [String: LocalUsageSummary]()
    let request = store.summaries(for: days + days, providers: ["codex", "opencode"]) { batch = $0 }
    waitFor { batch.count == 2 }
    check(!unwantedCallback && !request.isCancelled, "cancelled calendar request cannot publish stale results")
    check(batch.count == 2 && days.allSatisfy { day in
        let row = batch[day]
        let expected = store.summarySync(for: day)
        return row?.tokens == expected.tokens && row?.cachedTokens == expected.cachedTokens &&
            row?.models == expected.models && row?.costUSD == expected.costUSD
    }, "duplicate dates in one calendar load match single-day totals")
    var empty = false
    _ = store.summaries(for: [], providers: []) { empty = $0.isEmpty }
    waitFor { empty }
    check(empty && store.summarySync(for: usageDay, providers: []).isEmpty, "empty grids and disabled providers report no usage")

    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(secondsFromGMT: 0)!
    let morning = calendar.date(from: DateComponents(year: 2026, month: 12, day: 31, hour: 6))!
    func due(_ hour: Int, _ completed: Bool) -> TimeInterval {
        CheckinService.nextCheck(at: morning, hour: hour, completed: completed, calendar: calendar).timeIntervalSince(morning)
    }
    check(due(9, false) == 3*3600 + 60, "no quarter-hour polling before the scheduled hour")
    check(due(9, true) == 27*3600 + 60 && due(0, true) == 18*3600 + 60, "completed check-in sleeps through year rollover")
    check(due(5, false) == 900 && due(-1, false) == 900 && due(24, false) == 900, "retry and invalid hours do not create a busy loop")

    let example = snap([provider("opencode", [weekly83,window("5 小时",96)])])
    let test = QuotaPopoverViewController(service: service)
    _ = test.view
    test.update(snapshot: example, error: nil, isRefreshing: false)
    test.expandForSnapshot("opencode")
    test.setPanelVisible(false)
    check(!views(test.view).contains { $0 is ProviderRowView }, "hidden panel releases all provider rows")
    test.availableHeight = 700
    test.update(snapshot: example, error: nil, isRefreshing: false)
    check(views(test.view).contains { ($0 as? NSButton)?.accessibilityLabel() == "收起 OpenCode" },
          "reopened quota panel preserves expansion")
}

do {
    let oldTheme = Theme.design, oldAppearance = NSApp.appearance
    let service = QuotaService(publishWidgets:false)
    QuotaStyle.apply(service.config)
    let panel = QuotaPanelController(service:service)
    do {
        let deferred = QuotaPanelController(service: service)
        deferred.updateCheckin(status:"签到中",detail:"",done:false,running:true)
        check(!deferred.compact.isViewLoaded, "status update doesn't load pagination before first display")
        let done = views(deferred.compact.view).compactMap { $0 as? HeaderIconButton }.first { $0.hintText == "一键签到 Trae / WorkBuddy" }
        check(done?.isEnabled == false && done?.isHidden == false, "running check-in is disabled on first paginated display")
        deferred.updateCheckin(status:"完成",detail:"",done:true,running:false)
        check(done?.isHidden == true, "completed check-in is hidden on paginated display")
    }
    let sample = [
        provider("opencode",[window("5 小时",100),window("本周",72),window("本月",33)],["serviceStatus":"degraded"]),
        provider("codex",[window("5 小时",64),window("本周",79),window("本月",18)],["serviceStatus":"degraded"]),
        provider("workbuddy",[credit("3302")]),provider("trae",[credit("2478.02")]),
        provider("doubao",[credit("13351")]),provider("deepseek",[credit("0.27","CNY")])
    ]
    service.config.set("providerOrder",sample.map(\.id))
    let data = snap(sample)
    let formatter = NumberFormatter()
    formatter.numberStyle = .decimal
    let integer = formatter.string(from:2478)! + formatter.decimalSeparator
    check(sample[3].displayPrimaryValue == integer+"02" && provider("trae",[credit("2478.00")]).displayPrimaryValue == integer+"00",
          "grouping preserves wallet precision")
    let host = NSWindow(contentRect:NSRect(x:0,y:0,width:380,height:550),styleMask:.borderless,backing:.buffered,defer:false)
    host.contentViewController = panel
    func tiles() -> [QuotaTile] { views(panel.view).compactMap { $0 as? QuotaTile } }
    for design in DesignTheme.allCases {
        for mode in [NSAppearance.Name.aqua, .darkAqua] {
            Theme.design = design
            NSApp.appearance = NSAppearance(named:mode)
            host.appearance = NSApp.appearance
            let key = design.title + "/" + mode.rawValue
            panel.update(snapshot:data,error:nil,isRefreshing:false)
            panel.updateCheckin(status:"今日待签到",detail:"",done:false,running:false)
            host.setContentSize(panel.preferredContentSize)
            panel.view.layoutSubtreeIfNeeded()
            let current = tiles()
            check(current.map { $0.item.provider.id } == sample.map(\.id) && panel.view.frame.width == 380, key+" services and width")
            check(current.allSatisfy { tile in
                guard let parent = tile.superview else { return false }
                return parent.bounds.contains(tile.frame) && current.allSatisfy { $0 === tile || !$0.frame.intersects(tile.frame) }
            },key+" non-overlapping targets")
            check(current.first?.windows.first?.remainingPercent == (design == .claude ? 33 : 100) &&
                  current.first?.windows.count == 3,key+" period priority")
            var resampled = sample
            resampled[0].sampledAt = "2026-12-13T00:01:00Z"
            panel.update(snapshot:snap(resampled),error:nil,isRefreshing:false)
            panel.update(snapshot:nil,error:nil,isRefreshing:true)
            check(tiles().first === current.first,key+" refresh preserves rows")
            panel.update(snapshot:data,error:nil,isRefreshing:false)
            var timed = sample
            func countdown(_ label: String, _ left: Double, _ text: String) -> [String:Any] {
                window(label,left).merging(["detail":text]) { _,value in value }
            }
            timed[0] = provider("opencode",[countdown("5 小时",76,"30 分钟后重置"),
                                             countdown("本周",47,"3 天 12 小时后重置"),
                                             countdown("本月",12,"2 小时 29 分钟后重置")])
            panel.update(snapshot:snap(timed),error:nil,isRefreshing:false)
            let hint = current.first?.accessibilityLabel() ?? ""
            check(["5 小时 30 分钟后重置","本周 3 天 12 小时后重置","本月 2 小时 29 分钟后重置"].allSatisfy(hint.contains),
                  key+" all three reset reminders stay with their periods after reordering")
            check(current[0].action == nil,key+" visible reset times never need disclosure")
            let orderedTimes = current[0].resets.map { $0?.short }
            let expectedTimes = current[0].windows.map { ["5 小时":"30m","本周":"3d 12h","本月":"2h 29m"][$0.label] }
            check(orderedTimes == expectedTimes,key+" rendered times follow the actual window order")
            panel.update(snapshot:data,error:nil,isRefreshing:false)
            check(tiles().first === current.first && !(current[0].toolTip ?? "").contains("后重置"),
                  key+" removing reset times updates the same row")
            let positions = current.map(\.frame)
            if let first = current.first {
                func extra() -> NSView? { views(panel.view).first { $0.identifier?.rawValue == "quota-supplement" } }
                func reset(_ label: String, _ remaining: Double, _ text: String) -> [String:Any] {
                    window(label,remaining).merging(["detail":text]) { _,new in new }
                }
                for tile in current {
                    panel.showDetails(tile.item.provider.id)
                    check(tile.action == nil && tile.reorder != nil && !tile.isHidden &&
                          !tile.isAccessibilityElement() && tile.accessibilityChildren()?.count == 1 &&
                          tile.toolTip?.contains("点按") != true && !panel.closeDetails(),
                          key+" complete row is drag-only "+tile.item.provider.id)
                }
                var mixed = sample
                let month = reset("本月",33,"2 小时后重置")
                mixed[0] = provider("opencode",[window("5 小时",100),window("本周",100),month],["serviceStatus":"degraded"])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                check(first.action == nil && first.accessibilityLabel()?.contains("2 小时后重置") == true,
                      key+" single reset stays on the face")
                let complete = mixed
                if design == .ink {
                    let layout = first.item.inkPeriods
                    check(layout.count == 3 && layout.allSatisfy { !$0.stacked && $0.bar(timed:false).y == $0.textY &&
                          $0.bar(timed:false).x == $0.bar(timed:true).x && $0.clock.y < $0.bar(timed:true).y },
                          key+" no countdown leaves a centered track on the same scale")
                    mixed[0] = provider("opencode",[window("5 小时",100),window("本周",100),window("本月",33)])
                    panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                    check(tiles()[0] === first && first.resets.allSatisfy { $0 == nil } &&
                          current.map(\.frame) == positions && first.toolTip?.contains("重置") != true,
                          key+" last countdown disappears without rebuilding or moving the ledger")
                    mixed[0] = provider("opencode",[window("5 小时",100),reset("本周",67,"仅限当前账号"),month],
                                        ["serviceStatus":"degraded","plan":"trial"])
                    panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                    let title = ceil(("OpenCode" as NSString).size(withAttributes:[.font:Theme.providerFont(size:14.5,weight:.semibold)]).width)
                    let link = views(panel.view).compactMap { $0 as? NSButton }.first {
                        $0.accessibilityLabel()?.contains("查看 OpenCode 官方服务状态") == true
                    }
                    check(first.action != nil && first.captions == ["Trial"] && (link?.frame.minX ?? 0) >= 57+title+14,
                          key+" status and disclosure both leave room for OpenCode")
                    mixed = complete
                }
                mixed[0] = provider("opencode",[reset("5 小时",73,"30 分钟后重置"),window("本周",100),month])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                check(first.action == nil && first.extraLines.isEmpty,key+" no duplicate countdown disclosure")
                mixed[0] = provider("opencode",[reset("5 小时",73,"30 分钟后重置"),window("本周",100),month],["plan":"trial"])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                check(first.action == nil && first.captions == ["Trial"] && first.frame == positions[0],
                      key+" plan alone fits the existing multi-period heading")
                mixed[0] = provider("opencode",[reset("5 小时",73,"30 分钟后重置"),reset("本周",100,"仅限工作区"),month],["plan":"trial"])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                check(first.action != nil && first.isAccessibilityElement() && first.accessibilityRole() == .button,key+" new information enables disclosure")
                panel.availableHeight = panel.preferredContentSize.height
                if let action = first.action { _ = first.sendAction(action,to:first.target) }
                check(tiles().first === first && !first.isHidden && positions.first == first.frame &&
                      extra()?.frame.minY == first.frame.maxY && (extra()?.frame.maxY ?? 0) <= current[design == .claude ? 2 : 1].frame.minY &&
                      !views(panel.view).contains { $0 is ProviderRowView }, key+" original header survives inline expansion")
                let text = extra().map { views($0).compactMap { ($0 as? NSTextField)?.stringValue }.joined() } ?? ""
                check(text == "本周 · 仅限工作区",
                      key+" genuine supplement omits the inline plan and reset")
                check(views(panel.view).contains { $0 is NSScrollView },key+" constrained inline expansion scrolls")
                if let action = first.action { _ = first.sendAction(action,to:first.target) }
                check(extra() == nil && current.map(\.frame) == positions && !panel.closeDetails(),key+" second press collapses")
                panel.showDetails("opencode")
                panel.update(snapshot:snap(complete),error:nil,isRefreshing:false)
                check(first.action == nil && first.accessibilityRole() == .staticText && !first.isHidden &&
                      extra() == nil && current.map(\.frame) == positions && !views(panel.view).contains { $0 is NSScrollView },
                      key+" refresh removes obsolete details and restores layout")
                panel.availableHeight = 720
                mixed = complete
                mixed[1] = provider("codex",[reset("本周",46,"5 天 19 小时后重置")],["serviceStatus":"degraded","plan":"pro","subscriptionUntil":"2027-01-09T00:00:00Z"])
                mixed[4] = provider("doubao",[credit("100").merging(["detail":"套餐 80 · 赠送 20"]) { _,new in new }])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                let weekly = tiles()[1]
                let wallet = tiles()[4]
                let weeklyFrame = weekly.frame
                check(wallet.action == nil && tiles()[0].action == nil,
                      key+" mixed rows keep short captions on their face")
                panel.showDetails("codex")
                let status = views(panel.view).compactMap { $0 as? NSButton }.first {
                    $0.accessibilityLabel()?.contains("查看 Codex 官方服务状态") == true
                }
                check(status?.action != nil && weeklyFrame.contains(status?.frame ?? .zero) &&
                      (design == .claude || weekly.captions.count == 1),key+" short subscription shares a line and status remains actionable")
                check(weekly.action == nil && weekly.extraLines.isEmpty && extra() == nil &&
                      !weekly.accessibilityPerformPress() && weekly.frame == weeklyFrame && !weekly.isHidden &&
                      weekly.accessibilityLabel()?.contains("Pro 200") == true &&
                      weekly.accessibilityLabel()?.contains("1/9") == true &&
                      weekly.accessibilityLabel()?.contains("到期") == true && weekly.resets[0]?.short == "5d 19h",
                      key+" subscription and reset are visible without a disclosure")
                mixed[1].sampledAt = "2026-12-13T00:02:00Z"
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                check(extra() == nil && weekly.frame == weeklyFrame,key+" resampling never opens a supplement")
                panel.showDetails("doubao")
                check(wallet.captions == ["套餐 80 · 赠送 20"] && extra() == nil && weekly.frame == weeklyFrame &&
                      !wallet.isHidden && wallet.reorder != nil,key+" short balance breakdown stays visible without disclosure")
                mixed[1] = provider("codex",[window("本周",49)],["plan":"self_serve_business_prolite","subscriptionUntil":"2027-12-31T00:00:00Z"])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                check(weekly.action == nil && weekly.frame == weeklyFrame &&
                      weekly.accessibilityLabel()?.contains("Business Premium") == true &&
                      weekly.accessibilityLabel()?.contains("12/31") == true, key+" long plan keeps the expiry and original row height")
                mixed[1] = provider("codex",[window("本周",49)],["plan":"unknown","subscriptionUntil":"invalid"])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                check(weekly.captions.isEmpty && weekly.action == nil && weekly.toolTip?.contains("到期") == false,
                      key+" invalid subscription removes the previous caption")
                mixed[4] = provider("doubao",[credit("100").merging(["detail":String(repeating:"较长的额度说明",count:5)]) { _,new in new }])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                panel.showDetails("doubao")
                check(wallet.captions.isEmpty && wallet.extraLines.count == 1 && extra()?.frame.minY == wallet.frame.maxY,
                      key+" a long breakdown still opens below the wallet")
                _ = panel.closeDetails()
                mixed[0] = provider("opencode",[reset("本周",100,"  "),reset("本月",33,"33%")])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                check(tiles()[0].action == nil && !tiles()[0].accessibilityPerformPress(),
                      key+" blank and duplicate qualifiers cannot open details")
                mixed[0] = provider("opencode",[reset("本周",100,String(repeating:"长说明",count:14))])
                panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                panel.showDetails("opencode")
                check((extra()?.frame.height ?? 0) > 40 && tiles()[0].extraLines.count == 1,
                      key+" long qualifier wraps instead of clipping")
                _ = panel.closeDetails()
                if design == .ink {
                    let long = "本周 Claude Sonnet 4.6 Extended"
                    mixed[0] = provider("opencode",[window("本周 Sonnet",82),reset(long,51,"6 天 21 小时后重置")])
                    panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
                    let tile = tiles()[0]
                    let rows = tile.item.inkPeriods
                    check(rows.count == 2 && rows.allSatisfy(\.stacked) && rows[1].height > rows[0].height &&
                          tile.frame.height >= tile.item.inkHeight && tile.frame.maxY <= tiles()[1].frame.minY &&
                          tile.accessibilityLabel()?.contains(long) == true && tile.extraLines.isEmpty,
                          key+" long model labels wrap inside their own period without covering the next row")
                }
                panel.setPanelVisible(false)
                check(tiles().isEmpty && extra() == nil,key+" inline details close cleanly")
            }
            var detailed = sample
            for i in detailed.indices { detailed[i] = provider(sample[i].id, [window("本周",71).merging(["detail":"仅限工作区"]) { _,new in new }], ["plan":"trial"]) }
            panel.update(snapshot:snap(detailed),error:nil,isRefreshing:false)
            let group = tiles()
            if design == .claude {
                check(group.first?.frame.height ?? 999 < 155,key+" one-period pair does not reserve rows for two more periods")
            }
            let baseline = group.map(\.frame)
            for (i,tile) in group.enumerated() {
                panel.showDetails(tile.item.provider.id)
                panel.view.layoutSubtreeIfNeeded()
                let extra = views(panel.view).first { $0.identifier?.rawValue == "quota-supplement" }
                check(tile.frame == baseline[i] && !tile.isHidden && extra?.frame.minY == tile.frame.maxY &&
                      !views(panel.view).contains { $0 is ProviderRowView } &&
                      group.allSatisfy { !$0.isHidden && !($0.frame.intersects(extra?.frame ?? .zero)) },
                      key+" keeps original service, type and neighbours "+tile.item.provider.id)
                check(panel.closeDetails() && group.map(\.frame) == baseline,key+" restores "+tile.item.provider.id)
            }
            panel.setPanelVisible(false)
            check(tiles().isEmpty && !views(panel.view).contains { $0 is ProviderRowView },key+" closes cleanly")
        }
    }
    Theme.design = .original
    for mode in [NSAppearance.Name.aqua, .darkAqua] {
        NSApp.appearance = NSAppearance(named:mode)
        host.appearance = NSApp.appearance
        panel.update(snapshot:data,error:nil,isRefreshing:false)
        check(tiles().prefix(2).allSatisfy(\.usesSharedHeader), "matching three-period services share labels " + mode.rawValue)
        var mixed = sample
        mixed[1] = provider("codex",[window("本周",75)],["serviceStatus":"degraded"])
        panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
        host.setContentSize(panel.preferredContentSize)
        panel.view.layoutSubtreeIfNeeded()
        let rows = tiles()
        check(rows.prefix(2).allSatisfy { !$0.usesSharedHeader } && rows.first?.windows.count == 3,
              "mixed periods label each service independently " + mode.rawValue)
        if let weekly = rows.first(where: { $0.item.provider.id == "codex" }) {
            check(weekly.windows.count == 1 && weekly.item.summary.contains("本周 75%") &&
                  weekly.item.note == "服务降级", "weekly quota preserves its value and incident " + mode.rawValue)
            // Inspect the tile before compositing. The fill is opaque and the track is translucent.
            let bitmap = weekly.bitmapImageRepForCachingDisplay(in:weekly.bounds)!
            weekly.cacheDisplay(in:weekly.bounds,to:bitmap)
            let scale = CGFloat(bitmap.pixelsWide) / weekly.bounds.width
            let trackY = Int((weekly.bounds.midY + 13) * scale)
            let alpha = (156..<362).map { x in
                bitmap.colorAt(x:Int(CGFloat(x)*scale),y:trackY)?.alphaComponent ?? 0
            }
            check(alpha.filter { $0 > 0.05 }.count >= 204 &&
                  (153...156).contains(alpha.filter { $0 > 0.9 }.count),
                  "weekly quota fills 75% of one 206 pt track " + mode.rawValue)
        } else { check(false,"weekly quota missing") }
        mixed[1] = provider("codex",[window("5 小时",55),window("本周",75)])
        panel.update(snapshot:snap(mixed),error:nil,isRefreshing:false)
        check(tiles().prefix(2).allSatisfy { !$0.usesSharedHeader } && tiles().dropFirst().first?.windows.count == 2,
              "two periods leave no third placeholder " + mode.rawValue)
    }
    let extreme = provider("codex",[window("本月",0),window("本周",0.4),window("5 小时",99.9),["label":"每日","kind":"percent"]])
    let readout = QuotaReadout(extreme)
    check(readout.ordered(for:.glass).first?.remainingPercent == 0 && readout.ordered(for:.claude).first?.remainingPercent == 0 &&
          readout.summary.contains("每日 未知") && readout.summary.contains("<1%") && readout.summary.contains(">99%"),"unknown, exhausted and fractional periods stay distinct")
    panel.availableHeight = 235
    panel.update(snapshot:data,error:nil,isRefreshing:false)
    check(tiles().isEmpty && panel.preferredContentSize.height <= 235 && views(panel.view).contains { $0 is ProviderRowView },"short screen uses paginated services")
    panel.setPanelVisible(false)
    host.contentViewController = nil
    // Closing the window must detach the view tree without losing the controller or its actions.
    var refreshCount = 0
    panel.compact.onRefresh = { refreshCount += 1 }
    var priorPanel: NSPanel?
    for attempt in 1...4 {
        let window = panel.makePanel()
        panel.availableHeight = attempt == 2 ? 235 : 720
        panel.update(snapshot:data,error:nil,isRefreshing:false)
        window.setContentSize(panel.preferredContentSize)
        panel.setPanelVisible(true)
        let isCompact = attempt == 2
        check(window !== priorPanel && window.contentViewController === panel &&
              panel.view.window === window && window.styleMask.contains(.nonactivatingPanel) &&
              window.isFloatingPanel && !window.hidesOnDeactivate && window.collectionBehavior.contains(.fullScreenAuxiliary),
              "fresh panel keeps placement and focus policy \(attempt)")
        if isCompact {
            check(tiles().isEmpty && views(panel.view).contains { $0 is ProviderRowView },
                  "short display keeps pagination after reopening")
        } else {
            check(tiles().map { $0.item.provider.id } == sample.map(\.id), "service order on reopening \(attempt)")
            if let refresh = views(panel.view).compactMap({ $0 as? NSButton }).first(where: { $0.toolTip == "立即刷新" }) {
                _ = refresh.sendAction(refresh.action,to:refresh.target)
            }
            panel.showDetails("codex")
        }
        panel.dismissPanel(window)
        check(window.contentViewController == nil && !window.isVisible && tiles().isEmpty &&
              !views(panel.view).contains { $0 is ProviderRowView } && !panel.closeDetails(),
              "closing detaches the window, rows and details \(attempt)")
        priorPanel = window
    }
    check(refreshCount == 3, "each new overview keeps one working refresh action")
    panel.compact.onRefresh = nil
    NSApp.appearance = oldAppearance
    Theme.design = oldTheme
}

// Use a tiny local fixture as the producer. The consumer may start only after exit.
do {
    func reply(_ executable: String, _ args: [String], within: Double = 2) throws -> String {
        let producer = Process()
        producer.executableURL = URL(fileURLWithPath: executable)
        producer.arguments = args
        let input = QuotaService.completedOutput(of: producer, deadline: .now() + within)
        guard !producer.isRunning else { return "still running" }
        let consumer = Process()
        consumer.executableURL = URL(fileURLWithPath: "/bin/cat")
        consumer.standardInput = input
        let output = Pipe()
        consumer.standardOutput = output
        try consumer.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        consumer.waitUntilExit()
        return String(decoding: data, as: UTF8.self)
    }
    let success = try reply("/usr/bin/printf", ["fixture"])
    check(success == "fixture", "short response survives producer exit")
    let partial = try reply("/bin/sh", ["-c", "printf partial; exit 1"])
    check(partial.isEmpty, "failed producer discards partial reply")
    let missing = try reply("/nonexistent/aqb-producer", [])
    check(missing.isEmpty, "missing producer returns EOF")
    let started = DispatchTime.now()
    let timeout = try reply("/bin/sleep", ["5"], within: 0.1)
    check(timeout.isEmpty && DispatchTime.now() < started + 2, "timeout reaps producer and returns EOF promptly")
    let oversized = try reply("/bin/dd", ["if=/dev/zero", "bs=1048576", "count=1"], within: 0.2)
    check(oversized.isEmpty, "blocked producer cannot pass a truncated reply")
    let expired = try reply("/usr/bin/printf", ["unexpected"], within: -1)
    check(expired.isEmpty, "expired deadline skips producer")
} catch {
    check(false, "sequential process pipeline")
}

// Test presentation changes without collecting data or touching live preferences.
do {
    let previous = QuotaReadout(provider("opencode", [window("5 小时", 100), window("本周", 67.01)]))
    func reading(_ percent: Double, _ extra: [String: Any] = [:]) -> QuotaReadout {
        QuotaReadout(provider("opencode", [window("5 小时", 100), window("本周", percent)], extra))
    }
    check(reading(60).changesReading(from: previous), "secondary quota changes get motion")
    check(!reading(67.02).changesReading(from: previous), "equal displayed percentages stay still")
    check(!reading(60, ["cached": true]).changesReading(from: previous) &&
          !reading(60, ["account": "another"]).changesReading(from: previous) &&
          !reading(60, ["status": "error"]).changesReading(from: previous), "stale or incomparable readings stay still")
    let service = QuotaService(publishWidgets: false)
    let sample = [provider("opencode", [window("5 小时", 100), window("本周", 72), window("本月", 33)]),
                  provider("codex", [window("本周", 79)]), provider("workbuddy", [credit("3302")]),
                  provider("trae", [credit("2478.02")]), provider("doubao", [credit("13351")]),
                  provider("deepseek", [credit("0.27", "CNY")])]
    service.config.set("providerOrder", sample.map(\.id))
    let panel = QuotaPanelController(service: service)
    let host = panel.makePanel()
    host.alphaValue = 0
    panel.availableHeight = 760
    panel.update(snapshot: snap(sample), error: nil, isRefreshing: false)
    host.setContentSize(panel.preferredContentSize)
    host.orderBack(nil)
    panel.setPanelVisible(true)
    let reduce = QuotaMotion.reducesMotion
    let tiles = views(panel.view).compactMap { $0 as? QuotaTile }
    var next = sample
    next[2] = provider("workbuddy", [credit("3152")])
    let data = snap(next)
    panel.update(snapshot: data, error: nil, isRefreshing: false)
    let animated = tiles.filter { $0.layer?.animation(forKey: "aqb.reading") != nil }
    check(tiles.count == 6 && tiles[2].item.provider == next[2] &&
          animated.map { $0.item.provider.id } == (reduce ? [] : ["workbuddy"]), "only changed wallets animate and final values are immediate")
    func wait() { RunLoop.current.run(until: Date().addingTimeInterval(0.32)) }
    if let button = views(panel.view).compactMap({ $0 as? NSButton }).first(where: { $0.accessibilityLabel() == "立即刷新" }) {
        var requests = 0
        panel.compact.onRefresh = { [weak panel] in
            requests += 1
            panel?.update(snapshot: nil, error: nil, isRefreshing: true)
        }
        func refresh() { _ = button.sendAction(button.action, to: button.target) }
        func progress() -> Int { button.subviews.filter { $0 is NSProgressIndicator }.count }
        refresh()
        refresh()
        check(!button.isEnabled && progress() == 0 && requests == 1, "slow refresh guards repeated actions before the spinner delay")
        panel.update(snapshot: data, error: nil, isRefreshing: false)
        wait()
        check(progress() == 0 && button.isEnabled && animated.allSatisfy { $0.layer?.animation(forKey: "aqb.reading") == nil },
              "fast refresh cancels pending progress and row animations expire")
        refresh()
        wait()
        check(progress() == (reduce ? 0 : 1) && button.accessibilityLabel() == "正在刷新…", "slow refresh respects reduced motion and reports status")
        panel.setPanelVisible(false)
        check(progress() == 0 && button.imagePosition == .imageOnly, "closing releases progress and restores the icon")
    } else { check(false, "overview refresh button exists") }
    host.orderOut(nil)
}

exit(failures == 0 ? 0 : 1)





