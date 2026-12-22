import Foundation
import XCTest

/// Fictional mail for the mailbox's tests and pictures.
enum Fixture {
    static let ada = "ada@example.test"
    static let work = "work@example.test"

    /// A row of a list: one message, or with `count` a conversation of so many.
    static func row(_ key: Int, account: String = ada, folder: String = "INBOX", unread: Bool = false,
                    flagged: Bool = false, attach: Bool = false, count: UInt32? = nil, thread: String? = nil,
                    junk: Bool = false, needs: Bool = false, action: String = "", summary: String = "",
                    from: String = "Grace Hopper", fromAddr: String? = nil, to: [Addressee] = [], more: UInt32 = 0,
                    subject: String? = nil, date: Int64? = nil, when: String = "10:42") -> MessageRow {
        let address = fromAddr ?? from.lowercased().replacingOccurrences(of: " ", with: ".") + "@example.test"
        return MessageRow(key: MessageKey(key), account: account, folder: folder, uid: Int64(key),
                          sender: from.isEmpty ? address : from, senderAddress: address, sentTo: to, sentToMore: more,
                          subject: subject ?? "Message \(key)", snippet: "A line of fictional mail, number \(key).",
                          date: date ?? 1_790_000_000 - Int64(key) * 600, when: when, unread: unread, flagged: flagged,
                          attachment: attach, junk: junk, thread: thread ?? (count == nil ? "" : "t\(key)"),
                          count: count ?? 1, threadCount: count ?? 1, whole: count.map { $0 > 1 } ?? false,
                          needsYou: needs, replyWorthy: needs, action: action, summary: summary,
                          bucket: junk ? "promo/deals" : nil)
    }

    /// A message a search finds, come at noon of `day`.
    static func hit(_ key: Int, subject: String, day: String = "2026-11-02", from: String = "Shop",
                    unread: Bool = false, account: String = ada) -> MessageRow {
        var hit = row(key, account: account, unread: unread, from: from, subject: subject, date: noon(day), when: "Nov 2")
        hit.snippet = "Thanks for your order."
        return hit
    }

    /// Noon of an ISO day here, in seconds: that day wherever the tests run.
    static func noon(_ day: String) -> Int64 {
        let parts = day.split(separator: "-").compactMap { Int($0) }
        let at = DateComponents(year: parts[0], month: parts[1], day: parts[2], hour: 12)
        return Int64(Calendar.current.date(from: at)?.timeIntervalSince1970 ?? 0)
    }

    /// A folder on the rail: a person's own (`custom`) one they may change, unless the server says otherwise.
    static func folder(_ name: String, role: String, unseen: Int = 0, filing: Bool = true, changeable: Bool? = nil)
        -> API.RailFolder
    {
        API.RailFolder(changeable: changeable ?? (role == "custom"), name: name,
                       ownName: name.split(separator: "/").last.map(String.init) ?? name, role: role,
                       takesFiling: filing, total: 100, unseen: unseen)
    }

    static let adaFolders = [
        folder("INBOX", role: "inbox", unseen: 4), folder("Sent", role: "sent"), folder("Drafts", role: "drafts", filing: false),
        folder("Archive", role: "archive"), folder("Junk", role: "junk", unseen: 2), folder("Trash", role: "trash"),
        folder("Receipts", role: "custom"),
    ]
    static let workFolders = [
        folder("INBOX", role: "inbox", unseen: 1), folder("[Gmail]/Sent Mail", role: "sent"),
        folder("[Gmail]/All Mail", role: "all"), folder("[Gmail]/Trash", role: "trash"),
    ]

    /// The inbox the pictures show: unread and read, starred, with files, a conversation, junk, and what needs you.
    static let inbox: [MessageRow] = [
        row(1, unread: true, needs: true, action: "Reply by Friday", summary: "Ada asks whether the launch can move to Thursday.",
            from: "Ada Lovelace", subject: "Launch date"),
        row(2, account: work, unread: true, flagged: true, count: 3, from: "Alan Turing", subject: "Re: The engine's notes"),
        row(3, attach: true, from: "Library of Ash Hollow", subject: "Your loan is due", when: "Yesterday"),
        row(4, unread: true, junk: true, from: "Deals Daily", subject: "Last chance", when: "Yesterday"),
        row(5, flagged: true, attach: true, from: "Katherine Johnson", subject: "Orbit figures", when: "Mon"),
        row(6, account: work, from: "Edsger Dijkstra", subject: "On the cruelty of really teaching", when: "Sun"),
    ] + (7...40).map { row($0, unread: $0 % 3 == 0, from: "Sender \($0)", when: "Oct \($0 % 28 + 1)") }

    static func preferences(conversations: Bool = true, scope: API.SearchScope = .all, singleKeys: Bool = true) -> API.PreferencesAnswer {
        API.PreferencesAnswer(ok: true, preferences: API.Preferences(
            aiBaseUrl: "", aiDailyLimitUsd: 15, aiEnabled: true, aiModel: "", aiProvider: .anthropic, autoTidy: false,
            conversations: conversations, density: .comfortable, draftAhead: false, draftTone: .balanced, guideOffered: true, highContrast: false, mailColors: .auto, morningBrief: false, notifyMeetings: false,
            notifyNewMail: false, quietFrom: "22:00", quietHours: false, quietUntil: "07:00", readFont: .sans, readSize: .m,
            readWidth: .medium, searchScope: scope, singleKeys: singleKeys, theme: .day, timeZone: "", undoSendSeconds: 10,
            weeklyReview: false))
    }

    /// `colours` is the places the core keeps; none, as a server that keeps none says.
    static func digest(accounts: [String] = [ada, work], ai: Bool = true, off: API.AiOff = .noKey,
                       readOnly: Bool = false, colours: [String: Int] = [:]) -> API.Digest {
        API.Digest(accounts: accounts,
                   ai: API.AiStatus(backgroundModel: ai ? "test" : "", cloudModel: false, engine: ai ? "api" : "none", keyFrom: "test",
                                    lastTs: 0, limitMicros: 0,
                                    model: ai ? "test" : "", off: ai ? nil : off, provider: .anthropic),
                   aliases: [ada: "Ada", work: nil], colours: colours, generated: "2026-11-15T09:00:00Z", items: [],
                   profile: readOnly ? "read-only" : "full", sendAccounts: accounts, signatureDefault: "", signatures: [:],
                   stats: API.DigestStats(kept: 0, needs: 1, summarized: 0, total: 40, verified: 0),
                   status: [:], sync: API.SyncState(result: "ok", running: false))
    }

    /// A core with the sidebar's routes answered, and `rows` in every list but a search's.
    static func server(rows: [MessageRow] = inbox, grouped: Bool = true, singleKeys: Bool = true) -> FakeCore {
        let server = FakeCore()
        server.on("GET", API.Get.Digest.path, digest())
        server.on("GET", API.Get.Folders.path) { asked in
            let account = asked.query["account"] ?? ""
            return FakeCore.ok(API.Folders(account: account, folders: account == work ? workFolders : adaFolders,
                                             muted: 0, ok: true, replylater: account == ada ? 2 : 0, snoozed: 1, waiting: 0))
        }
        server.on("GET", API.Get.FoldersAcross.path, API.ViewCounts(muted: 0, ok: true, replylater: 2, snoozed: 1, waiting: 3))
        server.on("GET", API.Get.Labels.path) { asked in
            FakeCore.ok(API.Labels(labels: asked.query["account"] == work
                ? [API.Label(count: 12, name: "Projects"), API.Label(count: 3, name: "Travel \"2026\"")] : [], ok: true))
        }
        server.on("GET", API.Get.Views.path, API.Views(ok: true, views: [
            API.ListedView(builtin: true, id: "__lane_feed__", name: "Feed", q: "category:newsletter"),
            API.ListedView(builtin: true, id: "__lane_papertrail__", name: "Paper trail", q: "category:receipt"),
            API.ListedView(builtin: false, id: "v1", name: "From Grace", q: "from:grace"),
        ]))
        server.on("GET", API.Get.Preferences.path, preferences(conversations: grouped, singleKeys: singleKeys))
        server.lists { list in
            if case .search = list { throw FakeCore.problem(404, "This test holds no such list") }
            return FakeCore.Listed(rows)
        }
        return server
    }
}

/// Wait on the main actor until `done`, or fail after five seconds.
@MainActor
func until(_ done: @MainActor () -> Bool, file: StaticString = #filePath, line: UInt = #line) async {
    let started = ContinuousClock.now
    while !done() {
        guard ContinuousClock.now - started < .seconds(5) else {
            XCTFail("still waiting after five seconds", file: file, line: line)
            return
        }
        try? await Task.sleep(for: .milliseconds(2))
    }
}
