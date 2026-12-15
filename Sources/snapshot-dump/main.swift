import Foundation
import NodeClubTrackerCore

// Golden-diff dumper for the Swift side (master plan, phase 0 step 2;
// deleted at cut-over). Scans the same fixtures the Rust `dump` example
// runs against and prints canonical JSON: one pretty-printed document per
// section, keys sorted, timestamps as RFC 3339, floats with 12 significant
// digits (Swift's `%g` shortest round-trip) so subnormal costs survive
// serde's shorter formatting.
//
// Usage:
//   snapshot-dump --sessions <dir> --opencode <db> --hermes <db[,db...]> \
//                 --history <file> --now <epoch-secs> [--utc-offset <secs>]
//
// The history file is only *read*, never written: both dumpers load the
// same copy so neither scan can mutate the other's inputs.

// MARK: - Arguments

struct Args {
    var sessions: URL
    var opencode: URL
    var hermes: [URL]
    var history: URL
    var now: Date
    var offset: Int
}

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("snapshot-dump: \(message)\n".utf8))
    exit(2)
}

func parseArgs() -> Args {
    var sessions: String?
    var opencode: String?
    var hermes = ""
    var history: String?
    var now: String?
    var offset = 0

    var arguments = Array(CommandLine.arguments.dropFirst())
    func value(_ name: String) -> String {
        guard !arguments.isEmpty else { fail("\(name) requires a value") }
        return arguments.removeFirst()
    }
    while let argument = arguments.first {
        arguments.removeFirst()
        switch argument {
        case "--sessions": sessions = value("--sessions")
        case "--opencode": opencode = value("--opencode")
        case "--hermes": hermes = value("--hermes")
        case "--history": history = value("--history")
        case "--now": now = value("--now")
        case "--utc-offset":
            guard let parsed = Int(value("--utc-offset")) else { fail("--utc-offset must be an integer") }
            offset = parsed
        default: fail("unknown argument: \(argument)")
        }
    }

    guard let now, let seconds = Double(now) else {
        fail("--now is required (pin it; both dumpers run at the same instant)")
    }
    guard
        let sessions,
        let opencode,
        let history
    else { fail("--sessions, --opencode, --history are required") }

    return Args(
        sessions: URL(fileURLWithPath: sessions),
        opencode: URL(fileURLWithPath: opencode),
        hermes: hermes.split(separator: ",").map { URL(fileURLWithPath: String($0)) },
        history: URL(fileURLWithPath: history),
        now: Date(timeIntervalSince1970: seconds),
        offset: offset
    )
}

let args = parseArgs()
var calendar = Calendar(identifier: .gregorian)
calendar.timeZone = TimeZone(secondsFromGMT: args.offset) ?? TimeZone(identifier: "UTC")!

// MARK: - Canonical JSON

/// RFC 3339 with millisecond precision, matching Rust's chrono
/// `to_rfc3339_opts(SecondsFormat::Millis, true)`.
func rfc3339(_ date: Date) -> String {
    // Truncate (floor) to whole milliseconds like chrono's SecondsFormat::
    // Millis — mtimes landing exactly on .5 ms must render as Rust does.
    let interval = date.timeIntervalSince1970
    let totalMillis = (interval * 1000).rounded(.down)
    var wholeSeconds = (totalMillis / 1000).rounded(.down)
    var remainder = totalMillis - wholeSeconds * 1000
    if remainder < 0 {
        wholeSeconds -= 1
        remainder += 1000
    }
    let utc = Date(timeIntervalSince1970: TimeInterval(wholeSeconds))
    let formatter = DateFormatter()
    formatter.locale = Locale(identifier: "en_US_POSIX")
    formatter.timeZone = TimeZone(secondsFromGMT: 0)
    formatter.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"
    let base = formatter.string(from: utc)
    return String(format: "%@.%03ldZ", base, Int64(remainder))
}

/// 12-significant-digit shortest round-trip, matching Rust's `{:.*}` (g)
/// so both sides emit `1e-314`, `4.9e-324`, `1.5`, …
func g12(_ value: Double) -> String {
    var text = String(format: "%.12g", value)
    // serde_json prints whole floats with a trailing ".0"; keep both sides
    // byte-identical.
    if !text.contains(where: { $0 == "." || $0 == "e" || $0 == "E" }) {
        text += ".0"
    }
    return text
}

/// Canonical pretty-printed JSON, byte-identical to the Rust dumper's
/// `serde_json::to_string_pretty`: 2-space indent, keys sorted (BTreeMap /
/// explicit order), RFC 3339 timestamps, floats via `g12`.

// Every renderer emits its block at column 0 with relative indentation;
// callers re-indent an embedded block to the key's level with `nest`.

func usageJSON(_ usage: PiUsage) -> String {
    var lines = ["{"]
    lines.append("  \"input\": \(usage.input),")
    lines.append("  \"output\": \(usage.output),")
    lines.append("  \"cacheRead\": \(usage.cacheRead),")
    lines.append("  \"cacheWrite\": \(usage.cacheWrite),")
    lines.append("  \"reasoning\": \(usage.reasoning),")
    lines.append("  \"totalTokens\": \(usage.totalTokens),")
    lines.append("  \"cost\": \(g12(usage.cost)),")
    lines.append("  \"turnCount\": \(usage.turnCount)")
    lines.append("}")
    return lines.joined(separator: "\n")
}

func mapJSON(_ map: [String: PiUsage]) -> String {
    if map.isEmpty {
        return "{}"
    }
    var lines = ["{"]
    for (index, key) in map.keys.sorted().enumerated() {
        let comma = index == map.count - 1 ? "" : ","
        lines.append("  \"\(key)\": \(nest(usageJSON(map[key] ?? .zero), to: "  "))\(comma)")
    }
    lines.append("}")
    return lines.joined(separator: "\n")
}

func projectJSON(_ project: PiProjectUsage) -> String {
    let lastActivity = project.lastActivity.map { "\"\(rfc3339($0))\"" } ?? "null"
    var lines = ["{"]
    lines.append("  \"name\": \"\(project.name.jsonEscaped)\",")
    lines.append("  \"path\": \"\(project.path.jsonEscaped)\",")
    lines.append("  \"usage\": \(nest(usageJSON(project.usage), to: "  ")),")
    lines.append("  \"session_count\": \(project.sessionCount),")
    lines.append("  \"last_activity\": \(lastActivity)")
    lines.append("}")
    return lines.joined(separator: "\n")
}

extension String {
    /// Minimal JSON string escaping (paths and model ids only ever need
    /// quotes, backslashes, and control characters here).
    var jsonEscaped: String {
        replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
    }
}

/// Re-indent every line after the first by `prefix`.
func nest(_ block: String, to prefix: String) -> String {
    var lines = block.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
    for index in 1..<lines.count {
        lines[index] = prefix + lines[index]
    }
    return lines.joined(separator: "\n")
}

func snapshotJSON(_ snapshot: UsageSnapshot) -> String {
    let inner = "  "
    let projectBlock = snapshot.byProject.isEmpty
        ? ""
        : "\n" + "    " + nest(snapshot.byProject.map { projectJSON($0) }.joined(separator: ",\n"), to: "    ") + "\n" + inner
    var lines = ["{"]
    lines.append("\(inner)\"all_time\": \(nest(usageJSON(snapshot.allTime), to: inner)),")
    lines.append("\(inner)\"today\": \(nest(usageJSON(snapshot.today), to: inner)),")
    lines.append("\(inner)\"by_model\": \(nest(mapJSON(snapshot.byModel), to: inner)),")
    lines.append("\(inner)\"today_by_model\": \(nest(mapJSON(snapshot.todayByModel), to: inner)),")
    lines.append("\(inner)\"by_day\": \(nest(mapJSON(snapshot.byDay), to: inner)),")
    lines.append("\(inner)\"by_project\": [\(projectBlock)],")
    lines.append("\(inner)\"session_count\": \(snapshot.sessionCount),")
    lines.append("\(inner)\"collected_at\": \"\(rfc3339(snapshot.collectedAt))\"")
    lines.append("}")
    return lines.joined(separator: "\n")
}

func historyJSON(_ history: PiUsageHistory) -> String {
    return "{\n  \"days\": \(nest(mapJSON(history.days), to: "  "))\n}"
}

// MARK: - Scan and report

let providers = PiSessionReader.defaultProviders
let pi = PiSessionReader.snapshot(sessionsDir: args.sessions, providers: providers, now: args.now, calendar: calendar)
let open = OpencodeSessionReader.snapshot(databaseURL: args.opencode, providers: providers, now: args.now, calendar: calendar)
let hermes = HermesSessionReader.snapshot(databaseURLs: args.hermes, now: args.now, calendar: calendar)
let merged = UsageSnapshot.merged([pi, open, hermes])

let persisted = PiHistoryStore.load(url: args.history)
let liveDays = merged.byDay
let mergedHistory = PiHistorySummary.merged(live: liveDays, with: persisted, retainedDays: 366, now: args.now, calendar: calendar)

print("# pi")
print(snapshotJSON(pi))
print("# opencode")
print(snapshotJSON(open))
print("# hermes")
print(snapshotJSON(hermes))
print("# merged")
print(snapshotJSON(merged))
print("# history_persisted")
print(historyJSON(persisted))
print("# history_merged")
print(historyJSON(mergedHistory))
print("# agents")

// Normalized to scan order: most recent first, ties broken by id (the
// documented stable-sort deviation — Rust mirrors it).
struct DumpAgent {
    var id: String
    var project: String
    var status: String
    var lastActivity: Date
}
var agents: [DumpAgent] = PiSessionWatcher.findAgents(sessionsDir: args.sessions, now: args.now).map {
    DumpAgent(id: $0.id, project: $0.project, status: $0.status == .working ? "working" : "idle", lastActivity: $0.lastActivity)
}
agents += HermesSessionWatcher.findAgents(databaseURLs: args.hermes, now: args.now).map {
    DumpAgent(id: $0.id, project: $0.project, status: $0.status == .working ? "working" : "idle", lastActivity: $0.lastActivity)
}
agents.sort { $0.lastActivity > $1.lastActivity || ($0.lastActivity == $1.lastActivity && $0.id < $1.id) }
print(
    "[\n" + agents.map { agent in
        """
          {
            "id": "\(agent.id.jsonEscaped)",
            "project": "\(agent.project.jsonEscaped)",
            "status": "\(agent.status)",
            "last_activity": "\(rfc3339(agent.lastActivity))"
          }
        """
    }.joined(separator: ",\n") + "\n]"
)