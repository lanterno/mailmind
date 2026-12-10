import Foundation
import Observation
import XCTest

/// The window's list keeps only the pages near the screen, reads again what it holds on a refresh, keeps the chosen
/// copy's row by its name, and says when a page couldn't be read.
@MainActor
final class MailListTests: XCTestCase {
    func testTheFirstPageCountsTheWholeList() async {
        let folder = Folder(count: 1000)
        let list = MailListModel(load: folder.load)
        list.start()
        await until { list.total == 1000 }
        XCTAssertEqual(list.row(at: 0)?.subject, "Message 0")
        XCTAssertEqual(list.row(at: 199)?.subject, "Message 199")
        XCTAssertNil(list.row(at: 200), "only the first page was asked for")
        XCTAssertNotNil(list.firstRowsAt)
        let asked = await folder.asked
        XCTAssertEqual(asked, [0])
    }

    func testScrollingKeepsThePagesNearTheScreenAndLetsTheRestGo() async {
        let folder = Folder(count: 1000)
        let list = MailListModel(load: folder.load)
        list.start()
        await until { list.total == 1000 }
        list.setVisible(600..<620)
        await until { list.row(at: 400) != nil && list.row(at: 999) != nil }
        XCTAssertNil(list.row(at: 0), "the first page is far from the screen")
        XCTAssertEqual(list.row(at: 610)?.subject, "Message 610")
        let asked = await folder.asked
        XCTAssertEqual(asked.sorted(), [0, 400, 600, 800], "the pages on screen and one on either side")
    }

    func testARefreshReadsAgainWhatIsHeldAndRedrawsWhatChanged() async {
        let folder = Folder(count: 300)
        let display = Recorder()
        let list = MailListModel(load: folder.load)
        list.displays.add(display)
        list.start()
        await until { list.total == 300 }
        await folder.rename(5, "Plan, again")
        list.refresh()
        await until { list.row(at: 5)?.subject == "Plan, again" }
        XCTAssertEqual(display.changes.last, IndexSet(integer: 5), "only the row that changed is redrawn")
    }

    /// Rows a verb takes away leave at the click, before the server has answered: the rows after them close up
    /// across the pages held, a page that comes meanwhile and still holds them leaves them out, and once the server
    /// has answered the list read again says how it stands, here with the rows the server didn't take.
    func testRowsLeaveAtOnceAndStayOffUntilTheServerHasAnswered() async throws {
        let folder = Folder(count: 450)
        let display = Recorder()
        let list = MailListModel(load: folder.load)
        list.displays.add(display)
        list.start()
        await until { list.total == 450 }
        list.setVisible(190..<230)
        await until { list.row(at: 449) != nil }
        let gone = Set(try [5, 205].map { MailCopy(try XCTUnwrap(list.copy(at: $0))) })

        list.leave(gone)
        XCTAssertEqual(list.total, 448)
        XCTAssertEqual(list.leaving, gone)
        XCTAssertEqual(list.row(at: 4)?.subject, "Message 4", "the rows before stay")
        XCTAssertEqual(list.row(at: 5)?.subject, "Message 6", "the rows after close up")
        XCTAssertEqual(list.row(at: 199)?.subject, "Message 200", "across a page's end")
        XCTAssertEqual(list.row(at: 204)?.subject, "Message 206", "and past the second that left")
        XCTAssertEqual(list.row(at: 447)?.subject, "Message 449")
        XCTAssertNil(list.row(at: 448))
        XCTAssertEqual(display.changes.last, IndexSet(integersIn: 5..<450), "drawn again from the first that left")

        // The server still lists them: read before it hid them, or not taken yet.
        await folder.rename(0, "Plan, again")
        list.refresh()
        await until { list.row(at: 0)?.subject == "Plan, again" }
        XCTAssertEqual(list.total, 448, "a page that comes meanwhile leaves them out")
        XCTAssertEqual(list.row(at: 5)?.subject, "Message 6")

        // The server has answered, and here took neither: each comes back with its page read anew, not before.
        list.stay(gone)
        XCTAssertEqual(list.total, 448, "still left out until a page has come since the answer")
        await until { list.total == 450 }
        XCTAssertTrue(list.leaving.isEmpty)
        XCTAssertEqual(list.row(at: 5)?.subject, "Message 5", "what the server didn't take is back")
        list.leave([])
        XCTAssertEqual(list.total, 450)
    }

    /// The iPhone's and iPad's list leaves a filed row out from the click (#79): a read begun before the server
    /// answered still leaves it out, one begun after says how it stands, and a refusal shows it again at once.
    func testASimpleListLeavesRowsOutFromTheClickUntilAReadSinceTheAnswer() {
        let rows = (1...4).map { Fixture.row($0) }
        let first = MailCopy(rows[0]), second = MailCopy(rows[1])
        var leaving = LeavingRows()
        XCTAssertEqual(leaving.showing(rows), rows)

        leaving.leave([first, second])
        XCTAssertEqual(leaving.showing(rows).map(\.key), [3, 4], "gone at the click")
        let before = leaving.begin()
        leaving.settle([first], took: true)
        leaving.settle([second], took: false)
        XCTAssertEqual(leaving.showing(rows).map(\.key), [2, 3, 4], "refused, it shows again at once")
        leaving.read(began: before)
        XCTAssertEqual(leaving.showing(rows).map(\.key), [2, 3, 4], "a read begun before the answer may still list it")
        XCTAssertTrue(leaving.contains(first))
        let after = leaving.begin()
        leaving.read(began: after)
        XCTAssertTrue(leaving.isEmpty, "a read begun since the answer says how it stands")
        XCTAssertEqual(leaving.showing(rows), rows, "here the server still lists it")

        leaving.leave([first])
        let during = leaving.begin()
        leaving.read(began: during)
        XCTAssertTrue(leaving.contains(first), "no answer yet: still leaving, whatever a read says")
        leaving.settle([second], took: true)
        XCTAssertFalse(leaving.contains(second), "an answer for a row that isn't leaving changes nothing")
    }

    /// The server says how long ago a row's mail came ("just now", "12m ago") as the list is read. While a row on
    /// screen says minutes, the list is read again once a minute, in place; while one says hours, every ten minutes;
    /// never for rows that say days, nor for a row that says minutes off the screen.
    func testTheRowsOnScreenThatSayMinutesAreReadAgainEachMinute() async {
        let folder = Folder(count: 300)
        await folder.stampAll(ago: 3 * 86_400)
        await folder.stamp(250, ago: 3 * 60)
        await folder.stamp(120, ago: 2 * 3600)
        let list = MailListModel(load: folder.load)
        list.start()
        await until { list.total == 300 }
        list.setVisible(0..<20)
        await until { list.row(at: 250) != nil }
        let later = { (seconds: TimeInterval) in Date().addingTimeInterval(seconds) }

        XCTAssertFalse(list.refreshIfAging(now: later(61)), "the rows on screen say days")
        XCTAssertFalse(list.refreshIfAging(now: later(3600)), "a row off the screen says minutes: none on it does")

        list.setVisible(240..<260)
        let shown = await folder.asked.count
        XCTAssertFalse(list.refreshIfAging(now: later(30)), "read less than a minute ago")
        XCTAssertTrue(list.refreshIfAging(now: later(61)), "a row on screen says minutes")
        var again = shown
        for _ in 0..<1000 where again == shown {
            try? await Task.sleep(for: .milliseconds(5))
            again = await folder.asked.count
        }
        XCTAssertGreaterThan(again, shown, "what is held is read again")

        list.setVisible(110..<130)
        XCTAssertFalse(list.refreshIfAging(now: later(61)), "hours: not each minute")
        XCTAssertTrue(list.refreshIfAging(now: later(601)), "hours: every ten minutes")
    }

    func testTheChosenCopyIsFoundByItsNameWhereverItMoved() async {
        let folder = Folder(count: 50)
        let selection = Selection()
        let list = MailListModel(selection: selection, load: folder.load)
        list.start()
        await until { list.total == 50 }
        selection.copy = list.copy(at: 7).map(MailCopy.init)
        XCTAssertEqual(list.chosenPosition, 7)
        await folder.arrive(2)
        list.refresh()
        await until { list.total == 52 }
        XCTAssertEqual(list.chosenPosition, 9, "two new messages above it moved it down")
    }

    /// A list opened under a message already open finds where it stands once its first page comes, and what shows
    /// that place ("3 of 120") hears of it then, though the copy chosen never changed.
    func testWhereTheChosenCopyStandsIsToldAgainOnceItsPageComes() async {
        let folder = Folder(count: 50)
        let selection = Selection()
        selection.copy = MailCopy(Folder.row(7))
        let list = MailListModel(selection: selection, load: folder.load)
        let told = Told()
        withObservationTracking { _ = list.chosenPosition } onChange: { told.yes() }
        XCTAssertNil(list.chosenPosition, "no page yet")
        list.start()
        await until { list.total == 50 }
        XCTAssertTrue(told.was, "the page's coming is heard")
        XCTAssertEqual(list.chosenPosition, 7)
    }

    func testAPageThatCouldntBeReadSaysSo() async {
        let folder = Folder(count: 10, failing: true)
        let list = MailListModel(load: folder.load)
        list.start()
        await until { list.problem != nil }
        XCTAssertEqual(list.problem, "Refused here.")
        XCTAssertEqual(list.total, 0)
    }

    func testARowIsDrawnAsTheServerNamesItsSender() {
        var row = Folder.row(1)
        XCTAssertEqual(row.drawn.sender, "Sender 1")
        row.fromName = ""
        XCTAssertEqual(row.drawn.sender, "sender1@example.test", "no name: the address")
        XCTAssertTrue(row.drawn.unread)
    }

    func testARowIsDrawnWithTheCopyItIsWhomItWentToAndWhatTheVerdictAsks() {
        var row = Folder.row(3)
        row.sentTo = [API.Addressee(addr: "lin@example.test", name: "Lin Example")]
        row.sentToMore = 2
        row.needsYou = true
        row.replyWorthy = true
        row.action = "Reply by Friday"
        row.summary = "Asks about Monday"
        row.bucket = "PERSONAL"
        row.threadId = "t3"
        row.count = 2
        row.threadCount = 4
        row.when = "9h ago"
        let drawn = row.drawn
        XCTAssertEqual([drawn.account, drawn.folder, drawn.senderAddress], ["ada@example.test", "INBOX", "sender3@example.test"])
        XCTAssertEqual(drawn.uid, 4)
        XCTAssertEqual(drawn.sentTo.map(\.name), ["Lin Example"])
        XCTAssertEqual(drawn.sentTo.map(\.address), ["lin@example.test"])
        XCTAssertEqual(drawn.sentToMore, 2)
        XCTAssertTrue(drawn.needsYou && drawn.replyWorthy)
        XCTAssertEqual([drawn.action, drawn.summary, drawn.bucket, drawn.thread, drawn.when],
                       ["Reply by Friday", "Asks about Monday", "PERSONAL", "t3", "9h ago"])
        XCTAssertEqual([drawn.count, drawn.threadCount], [2, 4])
        row.count = nil
        row.threadCount = nil
        XCTAssertEqual([row.drawn.count, row.drawn.threadCount], [1, 1], "a row that is one copy")
    }

    /// Waits on the main actor, without blocking it, for what a page's arrival does.
    private func until(_ done: @MainActor () -> Bool, file: StaticString = #filePath, line: UInt = #line) async {
        let started = ContinuousClock.now
        while !done() {
            guard ContinuousClock.now - started < .seconds(5) else {
                XCTFail("still waiting after five seconds", file: file, line: line)
                return
            }
            try? await Task.sleep(for: .milliseconds(2))
        }
    }
}

/// A folder of fictional mail as `/api/messages` pages it, newest first.
private actor Folder {
    private var rows: [API.FolderRow]
    private let failing: Bool
    private(set) var asked: [Int] = []

    init(count: Int, failing: Bool = false) {
        rows = (0..<count).map(Self.row)
        self.failing = failing
    }

    nonisolated var load: MailListModel.Loader {
        { offset, limit in try await self.page(offset, limit) }
    }

    func page(_ offset: Int, _ limit: Int) throws -> MailListModel.Page {
        asked.append(offset)
        if failing {
            throw Problem(CoreAnswer(status: 400, contentType: "application/problem+json", headers: [],
                                     body: Data(#"{"type": "/problems/refused", "detail": "Refused here."}"#.utf8)))
        }
        return .init(total: rows.count, rows: Array(rows.dropFirst(offset).prefix(limit)))
    }

    func rename(_ position: Int, _ subject: String) {
        rows[position].subject = subject
    }

    /// Every row's mail come `seconds` before now.
    func stampAll(ago seconds: Int) {
        for position in rows.indices { stamp(position, ago: seconds) }
    }

    /// The row at `position`'s mail come `seconds` before now.
    func stamp(_ position: Int, ago seconds: Int) {
        rows[position].ts = Int(Date().timeIntervalSince1970) - seconds
    }

    /// New mail at the top, as a sync brings it.
    func arrive(_ count: Int) {
        rows.insert(contentsOf: (0..<count).map { Self.row(10_000 + $0) }, at: 0)
    }

    static func row(_ n: Int) -> API.FolderRow {
        API.FolderRow(account: "ada@example.test", action: "", commitmentWorthy: false, flagged: false, folder: "INBOX",
                      fromAddr: "sender\(n)@example.test", fromName: "Sender \(n)", hasAttach: false, isJunk: false,
                      key: n, needsYou: false, replyWorthy: false, safeToFile: false, seen: n % 2 == 0,
                      sentTo: [], sentToMore: 0, snippet: "",
                      subject: "Message \(n)", summary: "", ts: 1_793_620_800 - n * 60, uid: n + 1, when: "")
    }
}

/// Whether an observed value changed, told from wherever the change was made.
private nonisolated final class Told: @unchecked Sendable {
    private let lock = NSLock()
    private var said = false

    var was: Bool { lock.withLock { said } }

    func yes() { lock.withLock { said = true } }
}

@MainActor
private final class Recorder: ListDisplay {
    private(set) var changes: [IndexSet] = []

    func rowsChanged(_ positions: IndexSet, totalChanged: Bool) {
        changes.append(positions)
    }
}

/// What reads the window's list again. An Inbox's first scan says no new-mail, so its mail shows by the end of the sync
/// that stored its newest, and by each step of its older mail, never by waiting for new-mail.
@MainActor
final class MailAppRefreshTests: XCTestCase {
    private func event(_ name: String, _ data: String = "{}") -> CoreEvent {
        CoreEvent(id: "1", name: name, data: data)
    }

    func testAFirstScansEndAndEachStepOfItsOlderMailReadTheListAgain() {
        XCTAssertTrue(MailApp.refreshesTheList(event("sync-done", #"{"account": "ada@example.test", "kept": 500, "junk": 0}"#)))
        XCTAssertTrue(MailApp.refreshesTheList(event("folder-synced",
                                                     #"{"account": "ada@example.test", "folder": "INBOX", "ok": true, "new": 500}"#)))
        XCTAssertTrue(MailApp.refreshesTheList(event("new-mail")))
    }

    func testAFolderReadThatFailedOrAnEventAboutNoMailLeavesTheListAsItIs() {
        XCTAssertFalse(MailApp.refreshesTheList(event("folder-synced", #"{"folder": "INBOX", "ok": false}"#)),
                       "reading it again would read the folder again, for as long as its server says no")
        XCTAssertFalse(MailApp.refreshesTheList(event("outbox")))
        XCTAssertFalse(MailApp.refreshesTheList(event("hello")))
    }
}
