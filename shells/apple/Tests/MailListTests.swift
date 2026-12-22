import Foundation
import Observation
import XCTest

/// The window's list is held as the core's view: it keeps only the rows the view says to hold near the screen, asks
/// for more only as the screen nears their edge, hears a change as the rows that moved, keeps the chosen copy's row by
/// its name, opens again where the view is gone, and says when the list couldn't be read.
@MainActor
final class MailListTests: XCTestCase {
    func testTheFirstWindowCountsTheWholeListAndHoldsOnlyTheRowsNearIt() async {
        let folder = Folder(count: 1000)
        let list = MailListModel(link: folder.link)
        list.start()
        await until { list.total == 1000 }
        XCTAssertEqual(list.row(at: 0)?.subject, "Message 0")
        XCTAssertEqual(list.row(at: 99)?.subject, "Message 99", "the rows shown first and a page after them")
        XCTAssertNil(list.row(at: 100), "nothing past what the view said to hold")
        XCTAssertNotNil(list.firstRowsAt)
        let asked = await folder.asked
        XCTAssertEqual(asked, [.open(0, MailListModel.firstShown)])
    }

    func testScrollingAsksForTheRowsNearTheScreenAndLetsTheRestGo() async {
        let folder = Folder(count: 1000)
        let display = Recorder()
        let list = MailListModel(link: folder.link)
        list.displays.add(display)
        list.start()
        await until { list.total == 1000 }
        list.setVisible(10..<40)
        list.setVisible(600..<620)
        await until { list.row(at: 610) != nil }
        XCTAssertEqual(display.changes.last, IndexSet(integersIn: 550..<670),
                       "the rows that came are drawn, not those let go, whose shapes the table keeps")
        XCTAssertNil(list.row(at: 0), "the top is far from the screen")
        XCTAssertNil(list.row(at: 549))
        XCTAssertEqual(list.row(at: 550)?.subject, "Message 550")
        XCTAssertEqual(list.row(at: 669)?.subject, "Message 669")
        let asked = await folder.asked
        XCTAssertEqual(asked, [.open(0, 50), .visible(600, 20)], "rows already held near the screen ask nothing")
    }

    func testAChangeHeardKeepsTheRowsThatMovedAndRedrawsOnlyWhatChanged() async {
        let folder = Folder(count: 300)
        let display = Recorder()
        let list = MailListModel(link: folder.link)
        list.displays.add(display)
        list.start()
        await until { list.total == 300 }
        await folder.rename(5, "Plan, again")
        list.refresh()
        await until { list.row(at: 5)?.subject == "Plan, again" }
        XCTAssertEqual(display.changes.last, IndexSet(integer: 5), "only the row that changed is redrawn")
        let sent = await folder.sent
        XCTAssertEqual(sent, 1, "the view sent only the row that changed; the rest it moved")
        let asked = await folder.asked
        XCTAssertEqual(asked.last, .changed)
    }

    /// Rows a verb takes away leave at the click, before the server has answered: the rows after them close up, a
    /// change heard meanwhile still leaves them out, and once the server has answered, the change its view hears
    /// then says how the list stands, here with the rows the server didn't take.
    func testRowsLeaveAtOnceAndStayOffUntilTheServerHasAnswered() async throws {
        let folder = Folder(count: 450)
        let display = Recorder()
        let list = MailListModel(link: folder.link)
        list.displays.add(display)
        list.start()
        await until { list.total == 450 }
        let gone = Set(try [5, 60].map { MailCopy(try XCTUnwrap(list.copy(at: $0))) })

        list.leave(gone)
        XCTAssertEqual(list.total, 448)
        XCTAssertEqual(list.leaving, gone)
        XCTAssertEqual(list.row(at: 4)?.subject, "Message 4", "the rows before stay")
        XCTAssertEqual(list.row(at: 5)?.subject, "Message 6", "the rows after close up")
        XCTAssertEqual(list.row(at: 59)?.subject, "Message 61", "and past the second that left")
        XCTAssertEqual(list.row(at: 97)?.subject, "Message 99")
        XCTAssertNil(list.row(at: 98))
        XCTAssertEqual(display.changes.last, IndexSet(integersIn: 5..<98), "drawn again from the first that left")

        // The server still lists them: read before it hid them, or not taken yet.
        await folder.rename(0, "Plan, again")
        list.refresh()
        await until { list.row(at: 0)?.subject == "Plan, again" }
        XCTAssertEqual(list.total, 448, "a change heard meanwhile leaves them out")
        XCTAssertEqual(list.row(at: 5)?.subject, "Message 6")

        // The server has answered, and here took neither: each comes back with the change heard since.
        list.stay(gone)
        XCTAssertEqual(list.total, 448, "still left out until the change heard since the answer has come")
        await until { list.total == 450 }
        XCTAssertTrue(list.leaving.isEmpty)
        XCTAssertEqual(list.row(at: 5)?.subject, "Message 5", "what the server didn't take is back")
        list.leave([])
        XCTAssertEqual(list.total, 450)
    }

    /// A row the server took is gone from the change its view hears after the answer, and the rows after it move up
    /// as the view says, with no row read again.
    func testARowTheServerTookIsGoneOnceItsViewHearsTheChange() async throws {
        let folder = Folder(count: 120)
        let list = MailListModel(link: folder.link)
        list.start()
        await until { list.total == 120 }
        let gone = MailCopy(try XCTUnwrap(list.copy(at: 3)))
        list.leave([gone])
        XCTAssertEqual(list.total, 119)
        await folder.remove(3)
        list.stay([gone])
        await until { list.leaving.isEmpty }
        XCTAssertEqual(list.total, 119)
        XCTAssertEqual(list.row(at: 3)?.subject, "Message 4")
        XCTAssertNil(list.position(of: gone))
        let sent = await folder.sent
        XCTAssertEqual(sent, 1, "only the row that came into what is held was sent")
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

    /// The server says how long ago a row's mail came ("just now", "12m ago") as its view reads it. While a row on
    /// screen says minutes, the view hears a change once a minute, in place; while one says hours, every ten minutes;
    /// never for rows that say days, nor for a row that says minutes off the screen.
    func testTheRowsOnScreenThatSayMinutesAreReadAgainEachMinute() async {
        let folder = Folder(count: 300)
        await folder.stampAll(ago: 3 * 86_400)
        await folder.stamp(250, ago: 3 * 60)
        await folder.stamp(120, ago: 2 * 3600)
        let list = MailListModel(link: folder.link)
        list.start()
        await until { list.total == 300 }
        list.setVisible(0..<20)
        let later = { (seconds: TimeInterval) in Date().addingTimeInterval(seconds) }

        XCTAssertFalse(list.refreshIfAging(now: later(61)), "the rows on screen say days")

        list.setVisible(240..<260)
        await until { list.row(at: 250) != nil }
        let heard = await folder.asked.count { $0 == .changed }
        XCTAssertFalse(list.refreshIfAging(now: later(30)), "read less than a minute ago")
        XCTAssertTrue(list.refreshIfAging(now: later(61)), "a row on screen says minutes")
        var again = heard
        for _ in 0..<1000 where again == heard {
            try? await Task.sleep(for: .milliseconds(5))
            again = await folder.asked.count { $0 == .changed }
        }
        XCTAssertGreaterThan(again, heard, "its view hears a change")

        list.setVisible(110..<130)
        await until { list.row(at: 120) != nil }
        XCTAssertFalse(list.refreshIfAging(now: later(61)), "hours: not each minute")
        XCTAssertTrue(list.refreshIfAging(now: later(601)), "hours: every ten minutes")
    }

    func testTheChosenCopyIsFoundByItsNameWhereverItMoved() async {
        let folder = Folder(count: 50)
        let selection = Selection()
        let list = MailListModel(selection: selection, link: folder.link)
        list.start()
        await until { list.total == 50 }
        selection.copy = list.copy(at: 7).map(MailCopy.init)
        XCTAssertEqual(list.chosenPosition, 7)
        await folder.arrive(2)
        list.refresh()
        await until { list.total == 52 }
        XCTAssertEqual(list.chosenPosition, 9, "two new messages above it moved it down")
    }

    /// A list opened under a message already open finds where it stands once its view has opened, and what shows
    /// that place ("3 of 120") hears of it then, though the copy chosen never changed.
    func testWhereTheChosenCopyStandsIsToldAgainOnceItsViewOpens() async {
        let folder = Folder(count: 50)
        let selection = Selection()
        selection.copy = MailCopy(Folder.row(7))
        let list = MailListModel(selection: selection, link: folder.link)
        let told = Told()
        withObservationTracking { _ = list.chosenPosition } onChange: { told.yes() }
        XCTAssertNil(list.chosenPosition, "nothing held yet")
        list.start()
        await until { list.total == 50 }
        XCTAssertTrue(told.was, "the view's opening is heard")
        XCTAssertEqual(list.chosenPosition, 7)
    }

    func testAListThatCouldntBeReadSaysSo() async {
        let folder = Folder(count: 10, failing: true)
        let list = MailListModel(link: folder.link)
        list.start()
        await until { list.problem != nil }
        XCTAssertEqual(list.problem, "Refused here.")
        XCTAssertEqual(list.total, 0)
    }

    /// A view the server let go (it holds a few a person) is not found: the list opens again at the window shown,
    /// and lets go of none it still holds.
    func testAViewTheServerLetGoOpensAgainAtTheWindowShown() async {
        let folder = Folder(count: 1000)
        let list = MailListModel(link: folder.link)
        list.start()
        await until { list.total == 1000 }
        await folder.forget()
        list.setVisible(600..<620)
        await until { list.row(at: 610) != nil }
        let asked = await folder.asked
        XCTAssertEqual(asked, [.open(0, 50), .visible(600, 20), .open(600, 20)])
        XCTAssertEqual(list.row(at: 600)?.subject, "Message 600")
        let open = await folder.open
        XCTAssertEqual(open, 1)
    }

    /// Retry under a folder whose sync failed opens its view again, which reads the folder again as an open does;
    /// hearing a change would start no sync, and leave "Couldn't sync this folder." as it was.
    func testRetryUnderAFailedSyncOpensTheViewAgain() async {
        let folder = Folder(count: 0, syncFails: true)
        let list = MailListModel(link: folder.link)
        list.start()
        await until { list.facts.syncFailed }
        list.retry()
        await until { !list.facts.syncFailed }
        let asked = await folder.asked
        XCTAssertEqual(asked, [.open(0, 50), .open(0, 50)], "opened again, no change heard")
    }

    /// An Inbox's tab holds the copy open in the reader where it stands: its view is told the copy as it opens and
    /// each time it hears a change. A list that isn't a tab names none.
    func testATabsViewIsToldTheCopyOpenInTheReader() async {
        let folder = Folder(count: 20)
        let selection = Selection()
        selection.copy = MailCopy(Folder.row(3))
        let tab = MailListModel(selection: selection, holdsOpen: true, link: folder.link)
        tab.start()
        await until { tab.total == 20 }
        selection.copy = MailCopy(Folder.row(4))
        tab.refresh()
        await until { tab.row(at: 0) != nil }
        var kept = await folder.kept
        for _ in 0..<1000 where kept.count < 2 {
            try? await Task.sleep(for: .milliseconds(5))
            kept = await folder.kept
        }
        XCTAssertEqual(kept, [MailCopy(Folder.row(3)), MailCopy(Folder.row(4))])

        XCTAssertEqual(OpenCopy(copy: MailCopy(Folder.row(3)), thread: "t3").named,
                       API.KeptCopy(account: Folder.row(3).account, folder: Folder.row(3).folder, key: Folder.row(3).key,
                                    thread: "t3", uid: Folder.row(3).uid), "with the conversation it is read in")
        XCTAssertEqual(OpenCopy(copy: MailCopy(Folder.row(3))).named.account, nil, "named only with its conversation")

        let other = Folder(count: 20)
        let folderList = MailListModel(selection: selection, link: other.link)
        folderList.start()
        await until { folderList.total == 20 }
        let none = await other.kept
        XCTAssertEqual(none, [nil])
    }

    /// The window that shows another list lets go of the view before it.
    func testAListLetGoClosesItsView() async {
        let folder = Folder(count: 20)
        let list = MailListModel(link: folder.link)
        list.start()
        await until { list.total == 20 }
        list.close()
        var open = await folder.open
        for _ in 0..<1000 where open > 0 {
            try? await Task.sleep(for: .milliseconds(5))
            open = await folder.open
        }
        XCTAssertEqual(open, 0)
        list.refresh()
        let asked = await folder.asked
        XCTAssertFalse(asked.contains(.changed), "a list let go asks nothing more")
    }

    /// Rows chosen that aren't held (Select All in a long list) are read before a verb acts from the window's own
    /// view, at the places it shows them: mail come since, which the view hasn't heard of, moves no row read, as a
    /// view opened for them would take the order anew. The view is shown the screen again after, the window holds what
    /// it held, and a change heard next lines up with it.
    func testRowsNotHeldAreReadFromTheWindowsOwnViewAtThePlacesItShowsThem() async {
        let folder = Folder(count: 1000)
        let list = MailListModel(link: folder.link)
        list.start()
        await until { list.total == 1000 }
        await folder.arrive(2)
        let read = await list.read(IndexSet([2, 300, 301, 950]))
        XCTAssertEqual(read.keys.sorted(), [300, 301, 950], "a row held isn't read again")
        XCTAssertEqual(read[300]?.subject, "Message 300", "the row the window shows there, not the one a new reading puts there")
        XCTAssertEqual(read[301]?.subject, "Message 301")
        XCTAssertEqual(read[950]?.subject, "Message 950")
        let asked = await folder.asked
        XCTAssertEqual(asked.filter { if case .open = $0 { true } else { false } }, [.open(0, 50)], "no view opened for them")
        XCTAssertEqual(asked.last, .visible(0, 50), "the view is shown the screen again")
        XCTAssertNil(list.row(at: 300), "what the window holds is as it was")
        XCTAssertEqual(list.row(at: 99)?.subject, "Message 99")

        list.refresh()
        await until { list.total == 1002 }
        XCTAssertEqual(list.row(at: 0)?.subject, "Message 10000")
        XCTAssertEqual(list.row(at: 2)?.subject, "Message 0", "the rows held moved down under the mail that came")
        let sent = await folder.sent
        XCTAssertEqual(sent, 2, "only the mail that came was sent")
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


/// A folder of fictional mail held as the server's views hold one, newest first: each view takes the folder's rows as
/// they stand when it opens or hears a change, holds the window it is told is shown and 50 rows on each side, and sends
/// only the rows the list lacks, a change as the runs of rows held that moved.
private actor Folder {
    enum Asked: Equatable {
        case open(Int, Int)
        case visible(Int, Int)
        case changed
    }

    private struct View {
        var rows: [API.FolderRow]
        var shown: (first: Int, count: Int)
        /// What the list holds of it, by place, as the view last sent it.
        var held: [Int: API.FolderRow] = [:]
        var range: Range<Int> = 0..<0
    }

    private var rows: [API.FolderRow]
    private let failing: Bool
    /// Whether the next open says its folder's sync failed, as one whose first scan its server refused does.
    private var syncFails: Bool
    private var views: [Int: View] = [:]
    private var next = 1
    private(set) var asked: [Asked] = []
    /// The copy each open and each change heard named for the view to hold.
    private(set) var kept: [MailCopy?] = []
    /// How many rows the last batch sent.
    private(set) var sent = 0

    init(count: Int, failing: Bool = false, syncFails: Bool = false) {
        rows = (0..<count).map(Self.row)
        self.failing = failing
        self.syncFails = syncFails
    }

    nonisolated var link: ListViewLink {
        ListViewLink(
            open: { first, count, keep in try await self.open(first, count, keep?.copy) },
            visible: { view, first, count in try await self.visible(view, first, count) },
            changed: { view, keep in try await self.changed(view, keep?.copy) },
            close: { view in await self.close(view) })
    }

    /// How many views are open.
    var open: Int { views.count }

    /// Let go of every view, as the server does past the few it holds.
    func forget() {
        views = [:]
    }

    private static let refused = Problem(CoreAnswer(
        status: 400, contentType: "application/problem+json", headers: [],
        body: Data(#"{"type": "/problems/refused", "detail": "Refused here."}"#.utf8)))
    private static let notFound = Problem(CoreAnswer(status: 404, contentType: "", headers: [], body: Data()))

    func open(_ first: Int, _ count: Int, _ keep: MailCopy?) throws -> API.ViewOpened {
        asked.append(.open(first, count))
        kept.append(keep)
        if failing { throw Self.refused }
        let id = next
        next += 1
        var view = View(rows: rows, shown: (first, count))
        let batch = send(&view, moving: false)
        views[id] = view
        defer { syncFails = false }
        return API.ViewOpened(batch: batch, ok: true, syncFailed: syncFails ? true : nil, total: rows.count, view: id)
    }

    func visible(_ id: Int, _ first: Int, _ count: Int) throws -> API.ViewBatch? {
        asked.append(.visible(first, count))
        guard var view = views[id] else { throw Self.notFound }
        view.shown = (first, count)
        let was = view.range
        let batch = send(&view, moving: false)
        views[id] = view
        return batch.ranges.isEmpty && view.range == was ? nil : batch
    }

    func changed(_ id: Int, _ keep: MailCopy?) throws -> API.ViewChanged {
        asked.append(.changed)
        kept.append(keep)
        guard var view = views[id] else { throw Self.notFound }
        view.rows = rows
        let batch = send(&view, moving: true)
        views[id] = view
        return API.ViewChanged(batch: batch, ok: true)
    }

    func close(_ id: Int) {
        views.removeValue(forKey: id)
    }

    /// The batch for the window shown: the rows the list lacks of it and 50 on each side, and where the list changed
    /// (`moving`), the runs of rows it holds that are still as they were, each to its new place.
    private func send(_ view: inout View, moving: Bool) -> API.ViewBatch {
        let end = min(view.rows.count, view.shown.first + view.shown.count + 50)
        let first = min(max(0, view.shown.first - 50), end)
        var at: [MailCopy: (Int, API.FolderRow)] = [:]
        for (place, row) in view.held { at[MailCopy(row)] = (place, row) }
        var moved: [API.ViewMoved] = []
        var ranges: [API.ViewRowRange] = []
        var held: [Int: API.FolderRow] = [:]
        for place in first..<end {
            let row = view.rows[place]
            held[place] = row
            if let (was, old) = at[MailCopy(row)], old == row, moving || was == place {
                guard moving else { continue }
                if let last = moved.last, last.from + last.count == was, last.to + last.count == place {
                    moved[moved.count - 1].count += 1
                } else {
                    moved.append(API.ViewMoved(count: 1, from: was, to: place))
                }
            } else if let last = ranges.last, last.first + last.rows.count == place {
                ranges[ranges.count - 1].rows.append(row.viewed)
            } else {
                ranges.append(API.ViewRowRange(first: place, rows: [row.viewed]))
            }
        }
        view.held = held
        view.range = first..<end
        sent = ranges.reduce(0) { $0 + $1.rows.count }
        return API.ViewBatch(heldCount: end - first, heldFirst: first, moved: moving ? moved : nil, ranges: ranges,
                             total: view.rows.count)
    }

    func rename(_ position: Int, _ subject: String) {
        rows[position].subject = subject
    }

    func remove(_ position: Int) {
        rows.remove(at: position)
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
        API.FolderRow(account: "ada@example.test", action: "", commitmentWorthy: false, count: 1, flagged: false,
                      folder: "INBOX", fromAddr: "sender\(n)@example.test", fromName: "Sender \(n)", hasAttach: false,
                      isJunk: false, key: n, needsYou: false, replyWorthy: false, safeToFile: false, seen: n % 2 == 0,
                      sentTo: [], sentToMore: 0, snippet: "", subject: "Message \(n)", summary: "", threadCount: 1,
                      ts: 1_793_620_800 - n * 60, uid: n + 1, when: "")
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
