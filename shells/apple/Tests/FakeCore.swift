import Foundation

/// The core as a test stands in for it (`CoreCalls`): each route answers what the test says, each list of mail is what
/// the test says it holds, held as a view as the core holds one, and each change to mail comes to what the test says,
/// or goes well. Everything asked is kept, so a test can say what was. Nothing reaches a core, a network or a keychain,
/// and every address is at example.test.
class FakeCore: CoreCalls, @unchecked Sendable {
    private let lock = NSLock()

    // MARK: Routes

    /// A request, as the core was asked it.
    struct Asked: Equatable, Sendable {
        let method: String
        let path: String
        let query: [String: String]
        let body: Data
        /// Sent with the person's leave to go over today's AI limit.
        let overLimit: Bool
    }

    typealias Answer = @Sendable (Asked) async -> CoreAnswer

    private var routes: [String: Answer] = [:]
    private var requests: [Asked] = []

    /// Every request, in the order they came.
    var asked: [Asked] { lock.withLock { requests } }

    func asked(_ path: String) -> [Asked] { asked.filter { $0.path == path } }

    /// Answer `method path` with `answer`'s JSON, or with what `make` says to each request. A route nothing is said of
    /// is not found, as the core's router says.
    func on(_ method: String, _ path: String, _ answer: some Encodable & Sendable) {
        let said = Self.ok(answer)
        on(method, path) { _ in said }
    }

    func on(_ method: String, _ path: String, _ make: @escaping Answer) {
        lock.withLock { routes["\(method) \(path)"] = make }
    }

    func send(_ method: String, _ target: String, _ body: Data, overLimit: Bool) async -> CoreAnswer {
        let parts = URLComponents(string: target)
        var query: [String: String] = [:]
        for item in parts?.queryItems ?? [] { query[item.name] = item.value ?? "" }
        let asked = Asked(method: method, path: parts?.path ?? target, query: query, body: body, overLimit: overLimit)
        let route = lock.withLock { () -> Answer? in
            requests.append(asked)
            return routes["\(method) \(asked.path)"]
        }
        return await route?(asked) ?? Self.refused(404, "This test says nothing of \(method) \(asked.path)")
    }

    static func ok(_ data: Data) -> CoreAnswer {
        CoreAnswer(status: 200, contentType: "application/json", headers: [], body: data)
    }

    static func ok(_ answer: some Encodable) -> CoreAnswer {
        ok(try! JSONEncoder().encode(answer))
    }

    /// A refusal as the core words one, with what `more` it says beside its words, and `problem`, the same as what is
    /// thrown for it.
    static func refused(_ status: UInt16, _ detail: String, more: [String: JSONValue] = [:]) -> CoreAnswer {
        let fields: [String: JSONValue] = ["type": .string("/problems/refused"), "title": .string("Refused"),
                                           "status": .number(Double(status)), "detail": .string(detail)]
        return CoreAnswer(status: status, contentType: "application/problem+json", headers: [],
                          body: try! JSONEncoder().encode(JSONValue.object(fields.merging(more) { said, _ in said })))
    }

    static func problem(_ status: UInt16, _ detail: String, more: [String: JSONValue] = [:]) -> Problem {
        Problem(refused(status, detail, more: more))
    }

    // MARK: Lists of mail

    /// A list as it stands: how many rows it holds, each made as it is needed, and how its folder's reading goes.
    struct Listed: Sendable {
        var total: Int
        var sync: FolderSync
        var row: @Sendable (Int) -> MessageRow

        init(total: Int, sync: FolderSync = .done, row: @escaping @Sendable (Int) -> MessageRow) {
            (self.total, self.sync, self.row) = (total, sync, row)
        }

        init(_ rows: [MessageRow], sync: FolderSync = .done) {
            self.init(total: rows.count, sync: sync) { rows[$0] }
        }
    }

    /// What was asked of the lists held.
    enum ListCall: Equatable, Sendable {
        case open(MailList, keep: RowName? = nil, shown: RowsShown)
        case show(RowsShown)
        case hear(keep: RowName? = nil)
        case close
    }

    /// A row asked for alone.
    struct Sought: Equatable, Sendable {
        let account: String
        let folder: String
        let uid: Int?
        let key: Int?
    }

    /// A list held: its rows as it last read them, the window it was last told is shown, and what the shell holds of
    /// it.
    private struct View {
        let list: MailList
        var rows: Listed
        var shown: RowsShown
        var held: [Int: MessageRow] = [:]
        var range = 0..<0
    }

    typealias Lists = @Sendable (MailList) async throws -> Listed

    private var source: Lists = { _ in throw FakeCore.problem(404, "This test holds no such list") }
    private var views: [UInt32: View] = [:]
    private var opens: UInt32 = 0
    private var windows: Gate?
    private var listLog: [ListCall] = []
    private var soughtLog: [Sought] = []
    private var sent = 0

    /// What each list holds, asked again each time one is opened or hears a change.
    func lists(_ make: @escaping Lists) { lock.withLock { source = make } }

    /// Each window of rows asked for waits at `gate` while it is shut.
    func holdsWindows(at gate: Gate) { lock.withLock { windows = gate } }

    var listCalls: [ListCall] { lock.withLock { listLog } }

    /// How often a list was read: opened, or told that it may have changed.
    var listReads: Int {
        listCalls.count { call in
            switch call {
            case .open, .hear: true
            case .show, .close: false
            }
        }
    }

    /// The rows asked for alone (`findRow`).
    var sought: [Sought] { lock.withLock { soughtLog } }

    /// The views open now, and how many rows the last batch sent.
    var viewsOpen: Int { lock.withLock { views.count } }
    var rowsSent: Int { lock.withLock { sent } }

    /// Let go of every view, as the core does past the few it holds.
    func forgetViews() { lock.withLock { views = [:] } }

    func openList(_ list: MailList, keep: RowName?, shown: RowsShown) async throws -> OpenedList {
        note(.open(list, keep: keep, shown: shown))
        try Self.few(shown)
        let (rows, counts) = try await read(list, keep: keep)
        var view = View(list: list, rows: rows, shown: shown)
        let batch = batch(for: &view, moving: false)
        let id = lock.withLock {
            opens += 1
            views[opens] = view
            return opens
        }
        return OpenedList(view: id, batch: batch, sync: rows.sync, counts: counts, leavesOut: Self.leavesOut(list))
    }

    func showRows(_ id: UInt32, _ shown: RowsShown) async throws -> ViewAnswer {
        note(.show(shown))
        try Self.few(shown)
        await lock.withLock { windows }?.passes()
        guard var view = lock.withLock({ views[id] }) else { throw Self.problem(404, "No such view") }
        let was = view.range
        view.shown = shown
        let batch = batch(for: &view, moving: false)
        lock.withLock { views[id] = view }
        return ViewAnswer(batch: batch.ranges.isEmpty && view.range == was ? nil : batch, counts: nil)
    }

    func hearChange(_ id: UInt32, keep: RowName?) async throws -> ViewAnswer {
        note(.hear(keep: keep))
        guard var view = lock.withLock({ views[id] }) else { throw Self.problem(404, "No such view") }
        let (was, range) = (view.rows, view.range)
        let (found, counts) = try await read(view.list, keep: keep)
        let rows = if case .search = view.list, let keep { Self.holding(keep, in: found, was: was) } else { found }
        view.rows = rows
        let batch = batch(for: &view, moving: true)
        lock.withLock { views[id] = view }
        let still = batch.ranges.isEmpty && rows.total == was.total && view.range == range
            && (batch.moved ?? []).allSatisfy { $0.from == $0.to }
        return ViewAnswer(batch: still ? nil : batch, counts: counts)
    }

    func closeView(_ id: UInt32) async {
        note(.close)
        lock.withLock { _ = views.removeValue(forKey: id) }
    }

    /// The first row of the account's folder, as its list stands, with this uid and this key, where each is given:
    /// found alone, it stands for its message, never its conversation.
    func findRow(account: String, folder: String, uid: Int?, key: Int?) async throws -> MessageRow {
        lock.withLock { soughtLog.append(Sought(account: account, folder: folder, uid: uid, key: key)) }
        let make = lock.withLock { source }
        let listed = try await make(.folder(account: account, folder: folder, grouped: false, only: nil))
        for place in 0..<listed.total {
            var row = listed.row(place)
            guard row.folder == folder, uid == nil || Int(row.uid) == uid, key == nil || Int(row.key) == key else {
                continue
            }
            (row.count, row.whole) = (1, false)
            return row
        }
        throw Self.problem(404, "not listed")
    }

    private func note(_ call: ListCall) { lock.withLock { listLog.append(call) } }

    /// The core refuses a window of more rows than it shows at once.
    private static func few(_ shown: RowsShown) throws {
        guard shown.count <= mostRowsShown() else { throw problem(400, "Show fewer rows at once.") }
    }

    /// What the core says a list leaves out of what a person puts aside.
    private static func leavesOut(_ list: MailList) -> LeftOut {
        switch list {
        case .folder, .inboxes, .needsYou, .safeToFile, .topic: LeftOut(snoozed: true, muted: true)
        case .search(let q, _, _, _): LeftOut(snoozed: !q.contains("is:snoozed"), muted: false)
        case .snoozed, .muted: LeftOut(snoozed: false, muted: false)
        case .waiting, .replyLater: LeftOut(snoozed: false, muted: true)
        }
    }

    /// A list as it stands, held to its tab where it is an Inbox's, with the row kept for the reader where it stands
    /// though it no longer fits, and what each tab holds.
    private func read(_ list: MailList, keep: RowName?) async throws -> (Listed, TabCounts?) {
        let make = lock.withLock { source }
        let listed = try await make(list)
        let tab: MailTab? = switch list {
        case .folder(_, _, _, let only), .inboxes(_, let only): only
        default: nil
        }
        guard let tab else { return (listed, nil) }
        let rows = (0..<listed.total).map(listed.row)
        let counts = TabCounts(everything: UInt32(rows.count), needsYou: UInt32(rows.count(where: \.needsYou)),
                               unread: UInt32(rows.count(where: \.unread)))
        return (Listed(rows.filter { row in
            if let keep, keep.names(row) { return true }
            return switch tab {
            case .everything: true
            case .needsYou: row.needsYou
            case .unread: row.unread
            }
        }, sync: listed.sync), counts)
    }

    /// What a search finds, with the message open in the reader (`keep`) held where it stood among the rows it `was`,
    /// though the search no longer finds it.
    private static func holding(_ keep: RowName, in found: Listed, was: Listed) -> Listed {
        var rows = (0..<found.total).map(found.row)
        let before = (0..<was.total).map(was.row), open = RowName(copy: keep.copy, conversation: nil)
        guard !rows.contains(where: open.names), let stood = before.firstIndex(where: open.names) else { return found }
        let after = before[..<stood].reversed().lazy.compactMap { row in
            rows.firstIndex { MailCopy($0) == MailCopy(row) }
        }.first
        rows.insert(before[stood], at: after.map { $0 + 1 } ?? 0)
        return Listed(rows, sync: found.sync)
    }

    /// The batch for the window shown, 50 rows on each side of it: the rows the shell lacks, and where the list changed
    /// (`moving`), the runs of rows it holds that are as they were, each to its new place.
    private func batch(for view: inout View, moving: Bool) -> ViewBatch {
        let end = min(view.rows.total, Int(view.shown.first) + Int(view.shown.count) + 50)
        let first = min(max(0, Int(view.shown.first) - 50), end)
        var was: [MailCopy: (Int, MessageRow)] = [:]
        for (place, row) in view.held { was[MailCopy(row)] = (place, row) }
        var moved: [Moved] = [], ranges: [RowRange] = [], held: [Int: MessageRow] = [:]
        for place in first..<end {
            let row = view.rows.row(place)
            held[place] = row
            if let (from, old) = was[MailCopy(row)], old == row, moving || from == place {
                guard moving else { continue }
                if let last = moved.last, Int(last.from + last.count) == from, Int(last.to + last.count) == place {
                    moved[moved.count - 1].count += 1
                } else {
                    moved.append(Moved(from: UInt32(from), to: UInt32(place), count: 1))
                }
            } else if let last = ranges.last, Int(last.first) + last.rows.count == place {
                ranges[ranges.count - 1].rows.append(row)
            } else {
                ranges.append(RowRange(first: UInt32(place), rows: [row]))
            }
        }
        view.held = held
        view.range = first..<end
        lock.withLock { sent = ranges.reduce(0) { $0 + $1.rows.count } }
        return ViewBatch(total: UInt32(view.rows.total), heldFirst: UInt32(first), heldCount: UInt32(end - first),
                         ranges: ranges, moved: moving ? moved : nil)
    }

    // MARK: Changes to mail

    typealias Runs = @Sendable (Command) async throws -> CommandDone

    private var commandLog: [Command] = []
    /// What a change comes to, from the change and the group its Undo names.
    private var runner: @Sendable (Command, String) async throws -> CommandDone = {
        FakeCore.wentWell($0, group: $1)
    }

    /// Every change asked for, in order, those refused among them.
    var commands: [Command] { lock.withLock { commandLog } }

    /// What a change comes to, or the refusal thrown, in place of `wentWell`.
    func runs(_ make: @escaping Runs) {
        lock.withLock { runner = { command, _ in try await make(command) } }
    }

    /// Every change goes well, and comes to what `make` makes of that.
    func comesTo(_ make: @escaping @Sendable (inout CommandDone) -> Void) {
        lock.withLock {
            runner = { command, group in
                var done = Self.wentWell(command, group: group)
                make(&done)
                return done
            }
        }
    }

    /// The nth change asked for is undone by the group `command:n`, where it can be.
    func run(_ command: Command) async throws -> CommandDone {
        let (make, number) = lock.withLock {
            commandLog.append(command)
            return (runner, commandLog.count)
        }
        return try await make(command, "command:\(number)")
    }

    /// What a change that goes well comes to: one message taken of each row, and `group` for its Undo where it has one.
    static func wentWell(_ command: Command, group: String = "command:1") -> CommandDone {
        var done = CommandDone(count: UInt32(command.rows.count), failed: 0, rowsFailed: 0, partial: false, filed: [],
                               undoGroup: nil, until: nil, undone: nil, waitingForFullRun: 0)
        switch command {
        case .file, .move: (done.filed, done.undoGroup) = (command.rows.map(\.copy), group)
        case .snooze: (done.until, done.undoGroup) = (1_800_000_000, group)
        case .mute: done.undoGroup = group
        case .undo: (done.count, done.undone) = (1, "Archived")
        case .retryChange, .discardChange: done.count = 1
        case .flag, .opened, .unsnooze, .unmute, .replyLater, .dismissFollowUp: break
        }
        return done
    }
}

extension Command {
    /// The rows it is about, none for one that names no mail.
    var rows: [RowName] {
        switch self {
        case .file(_, let rows), .move(_, let rows), .flag(_, _, let rows), .opened(let rows), .snooze(let rows, _),
             .unsnooze(let rows), .mute(let rows), .unmute(let rows), .replyLater(_, let rows),
             .dismissFollowUp(let rows): rows
        case .undo, .retryChange, .discardChange: []
        }
    }
}

extension RowName {
    /// Whether it names `row`: its copy, or the conversation the row is of.
    func names(_ row: MessageRow) -> Bool {
        guard row.folder == copy.folder else { return false }
        if row.key == copy.key, row.uid == copy.uid { return true }
        return conversation.map { $0.account == row.account && $0.threadId == row.thread } ?? false
    }
}

/// A value a test changes while the core's stand-in reads it, from any thread.
final class Locked<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var held: Value

    init(_ value: Value) { held = value }

    var value: Value {
        get { lock.withLock { held } }
        set { lock.withLock { held = newValue } }
    }

    @discardableResult
    func change<Told>(_ make: (inout Value) -> Told) -> Told { lock.withLock { make(&held) } }
}

/// What a stand-in's answer waits at while it is shut, as a slow server keeps a window waiting.
final class Gate: Sendable {
    private let state: Locked<Bool>

    init(shut: Bool = true) { state = Locked(shut) }

    func open() { state.value = false }
    func shut() { state.value = true }

    func passes() async {
        while state.value { try? await Task.sleep(for: .milliseconds(2)) }
    }
}
