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
        let list = folder.list()
        list.start()
        await until { list.total == 1000 }
        XCTAssertEqual(list.row(at: 0)?.subject, "Message 0")
        XCTAssertEqual(list.row(at: 99)?.subject, "Message 99", "the rows shown first and a page after them")
        XCTAssertNil(list.row(at: 100), "nothing past what the view said to hold")
        XCTAssertNotNil(list.firstRowsAt)
        XCTAssertEqual(folder.core.listCalls, [.open(Folder.list, shown: .rows(0, MailListModel.firstShown))])
    }

    func testScrollingAsksForTheRowsNearTheScreenAndLetsTheRestGo() async {
        let folder = Folder(count: 1000)
        let display = Recorder()
        let list = folder.list()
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
        XCTAssertEqual(folder.core.listCalls, [.open(Folder.list, shown: .rows(0, 50)), .show(.rows(600, 20))],
                       "rows already held near the screen ask nothing")
    }

    /// Windows passed faster than the view answers: one is asked for at a time, and after it the last alone. The rows
    /// held near it already are kept, as the view doesn't send them again.
    func testOnlyTheLastWindowPassedIsAskedForAndTheRowsHeldAreKept() async {
        let folder = Folder(count: 1000), list = folder.list()
        list.start()
        await until { list.total == 1000 }
        for first in [60, 300, 700, 90] { list.setVisible(first..<first + 20) }
        await until { list.row(at: 159) != nil }
        XCTAssertEqual(folder.core.listCalls,
                       [.open(Folder.list, shown: .rows(0, 50)), .show(.rows(60, 20)), .show(.rows(90, 20))])
        XCTAssertEqual(folder.core.rowsSent, 30)
        XCTAssertEqual(list.row(at: 40)?.subject, "Message 40")
        XCTAssertNil(list.row(at: 39))
    }

    /// What is said beside the list of it as a whole is drawn again as its total changes, never for the rows a scroll
    /// brings.
    func testTheWatchedTotalChangesOnlyAsTheTotalDoes() async {
        let folder = Folder(count: 1000), list = folder.list()
        list.start()
        await until { list.watchedTotal == 1000 }
        let drawn = Locked(0)
        withObservationTracking { _ = list.watchedTotal } onChange: { drawn.change { $0 += 1 } }
        list.setVisible(600..<620)
        await until { list.row(at: 610) != nil }
        XCTAssertEqual(drawn.value, 0)
        folder.arrive(1)
        list.refresh()
        await until { list.total == 1001 }
        XCTAssertEqual(drawn.value, 1)
        XCTAssertEqual(list.watchedTotal, 1001)
    }

    func testAChangeHeardKeepsTheRowsThatMovedAndRedrawsOnlyWhatChanged() async {
        let folder = Folder(count: 300)
        let display = Recorder()
        let list = folder.list()
        list.displays.add(display)
        list.start()
        await until { list.total == 300 }
        folder.rename(5, "Plan, again")
        list.refresh()
        await until { list.row(at: 5)?.subject == "Plan, again" }
        XCTAssertEqual(display.changes.last, IndexSet(integer: 5), "only the row that changed is redrawn")
        XCTAssertEqual(folder.core.rowsSent, 1, "the view sent only the row that changed; the rest it moved")
        XCTAssertEqual(folder.core.listCalls.last, .hear())
    }

    /// Rows a verb takes away leave at the click, before the server has answered: the rows after them close up, a
    /// change heard meanwhile still leaves them out, and once the server has answered, the change its view hears
    /// then says how the list stands, here with the rows the server didn't take.
    func testRowsLeaveAtOnceAndStayOffUntilTheServerHasAnswered() async throws {
        let folder = Folder(count: 450)
        let display = Recorder()
        let list = folder.list()
        list.displays.add(display)
        list.start()
        await until { list.total == 450 }
        let gone = Set(try [5, 60].map { MailCopy(try XCTUnwrap(list.row(at: $0))) })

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
        folder.rename(0, "Plan, again")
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
        let list = folder.list()
        list.start()
        await until { list.total == 120 }
        let gone = MailCopy(try XCTUnwrap(list.row(at: 3)))
        list.leave([gone])
        XCTAssertEqual(list.total, 119)
        folder.rows.change { $0.remove(at: 3) }
        list.stay([gone])
        await until { list.leaving.isEmpty }
        XCTAssertEqual(list.total, 119)
        XCTAssertEqual(list.row(at: 3)?.subject, "Message 4")
        XCTAssertNil(list.position(of: gone))
        XCTAssertEqual(folder.core.rowsSent, 1, "only the row that came into what is held was sent")
    }

    /// A reading begun before the core answered may still list a row it took: only one begun since says how it stands.
    func testAReadingBegunBeforeTheAnswerBringsNoFiledRowBack() async throws {
        let folder = Folder(count: 3), list = folder.list(), before = Gate(), since = Gate()
        folder.core.lists { [core = folder.core, rows = folder.rows] _ in
            if core.listReads == 2 { await before.passes() } else if core.listReads == 3 { await since.passes() }
            return FakeCore.Listed(rows.value)
        }
        list.start()
        await until { list.total == 3 }
        let gone = MailCopy(try XCTUnwrap(list.row(at: 0)))
        list.leave([gone])
        list.refresh()
        await until { folder.core.listReads == 2 }
        list.stay([gone])
        before.open()
        await until { folder.core.listReads == 3 }
        XCTAssertEqual(list.leaving, [gone], "the reading that still lists it is in, and says nothing of it")
        XCTAssertEqual(list.total, 2)
        folder.rows.change { _ = $0.remove(at: 0) }
        since.open()
        await until { list.leaving.isEmpty }
        XCTAssertEqual(list.total, 2)
        XCTAssertEqual(list.row(at: 0)?.subject, "Message 1")
    }

    /// The server says how long ago a row's mail came ("just now", "12m ago") as its view reads it. While a row on
    /// screen says minutes, the view hears a change once a minute, in place; while one says hours, every ten minutes;
    /// never for rows that say days, nor for a row that says minutes off the screen.
    func testTheRowsOnScreenThatSayMinutesAreReadAgainEachMinute() async {
        let folder = Folder(count: 300)
        folder.stamp(ago: 3 * 86_400)
        folder.stamp(250, ago: 3 * 60)
        folder.stamp(120, ago: 2 * 3600)
        let list = folder.list()
        list.start()
        await until { list.total == 300 }
        list.setVisible(0..<20)
        let later = { (seconds: TimeInterval) in Date().addingTimeInterval(seconds) }

        XCTAssertFalse(list.refreshIfAging(now: later(61)), "the rows on screen say days")

        list.setVisible(240..<260)
        await until { list.row(at: 250) != nil }
        let heard = folder.core.listReads
        XCTAssertFalse(list.refreshIfAging(now: later(30)), "read less than a minute ago")
        XCTAssertTrue(list.refreshIfAging(now: later(61)), "a row on screen says minutes")
        await until { folder.core.listReads > heard }
        XCTAssertEqual(folder.core.listCalls.last { $0 != .show(.rows(240, 20)) }, .hear(), "its view hears a change")

        list.setVisible(110..<130)
        await until { list.row(at: 120) != nil }
        XCTAssertFalse(list.refreshIfAging(now: later(61)), "hours: not each minute")
        XCTAssertTrue(list.refreshIfAging(now: later(601)), "hours: every ten minutes")
    }

    func testTheChosenCopyIsFoundByItsNameWhereverItMoved() async {
        let folder = Folder(count: 50)
        let selection = Selection()
        let list = folder.list(selection: selection)
        list.start()
        await until { list.total == 50 }
        selection.copy = list.row(at: 7).map(MailCopy.init)
        XCTAssertEqual(list.chosenPosition, 7)
        folder.arrive(2)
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
        let list = folder.list(selection: selection)
        let told = Told()
        withObservationTracking { _ = list.chosenPosition } onChange: { told.yes() }
        XCTAssertNil(list.chosenPosition, "nothing held yet")
        list.start()
        await until { list.total == 50 }
        XCTAssertTrue(told.was, "the view's opening is heard")
        XCTAssertEqual(list.chosenPosition, 7)
    }

    func testAListThatCouldntBeReadSaysSo() async {
        let folder = Folder(count: 10)
        folder.core.lists { _ in throw FakeCore.problem(400, "Refused here.") }
        let list = folder.list()
        list.start()
        await until { list.problem != nil }
        XCTAssertEqual(list.problem, "Refused here.")
        XCTAssertEqual(list.total, 0)
    }

    /// A view the server let go (it holds a few a person) is not found: the list opens again at the window shown,
    /// and lets go of none it still holds.
    func testAViewTheServerLetGoOpensAgainAtTheWindowShown() async {
        let folder = Folder(count: 1000)
        let list = folder.list()
        list.start()
        await until { list.total == 1000 }
        folder.core.forgetViews()
        list.setVisible(600..<620)
        await until { list.row(at: 610) != nil }
        XCTAssertEqual(folder.core.listCalls.filter { $0 != .close },
                       [.open(Folder.list, shown: .rows(0, 50)), .show(.rows(600, 20)),
                        .open(Folder.list, shown: .rows(600, 20))])
        XCTAssertEqual(list.row(at: 600)?.subject, "Message 600")
        XCTAssertEqual(folder.core.viewsOpen, 1)
    }

    /// Retry under a folder whose sync failed opens its view again, which reads the folder again as an open does;
    /// hearing a change would start no sync, and leave "Couldn't sync this folder." as it was.
    func testRetryUnderAFailedSyncOpensTheViewAgain() async {
        let folder = Folder(count: 0)
        folder.core.lists { [core = folder.core] _ in FakeCore.Listed([], sync: core.listReads == 1 ? .failed : .done) }
        let list = folder.list()
        list.start()
        await until { list.facts.sync == .failed }
        list.retry()
        await until { list.facts.sync == .done }
        let open = FakeCore.ListCall.open(Folder.list, shown: .rows(0, 50))
        XCTAssertEqual(folder.core.listCalls.filter { $0 != .close }, [open, open], "opened again, no change heard")
    }

    /// A list pulled down is read again until it has been, its folder with it: what came is on screen as the wait ends.
    /// One let go meanwhile waits for nothing.
    func testReadingAListAgainWaitsForItsAnswer() async {
        let folder = Folder(count: 3), list = folder.list(), gate = Gate(shut: false)
        folder.core.lists { [rows = folder.rows] _ in
            await gate.passes()
            return FakeCore.Listed(rows.value)
        }
        list.start()
        await until { list.total == 3 }

        gate.shut()
        folder.arrive(1)
        let pulled = Task { () -> Int in
            await list.reread()
            return list.total
        }
        await until { folder.core.listReads == 2 }
        XCTAssertEqual(list.total, 3, "still on its way")
        gate.open()
        let shown = await pulled.value
        XCTAssertEqual(shown, 4)

        gate.shut()
        let left = Task { await list.reread() }
        await until { folder.core.listReads == 3 }
        list.close()
        await left.value
        await list.reread()
        XCTAssertEqual(folder.core.listReads, 3, "a list let go is read no more")
        gate.open()
    }

    /// While a folder's first reading goes on, what the event stream says of it opens its list again, which says how it
    /// went. A reading that failed is said at once, and asks for nothing: opened again, the list would read the folder
    /// again, and hear of that failure too, for as long as its server says no.
    func testAFolderStillBeingReadOpensAgainAtEachStepAndSaysAFailureWithoutAsking() async {
        let folder = Folder(count: 0), sync = Locked(FolderSync.syncing)
        folder.core.lists { [rows = folder.rows] _ in FakeCore.Listed(rows.value, sync: sync.value) }
        let list = folder.list()
        list.start()
        await until { list.facts.sync == .syncing }

        folder.arrive(3)
        sync.value = .catchingUp
        list.heard(Self.read())
        await until { list.facts.sync == .catchingUp }
        XCTAssertEqual(list.total, 3)
        XCTAssertEqual(folder.core.listReads, 2)

        sync.value = .syncing
        list.heard(Self.read())
        await until { list.facts.sync == .syncing }
        list.heard(Self.read(folder: "Archive", ok: false))
        XCTAssertEqual(list.facts.sync, .syncing, "another folder's failure isn't its own")
        list.heard(Self.read(ok: false))
        XCTAssertEqual(list.facts.sync, .failed)
        XCTAssertEqual(folder.core.listReads, 3, "nothing is read for it")
    }

    /// Every account's Inbox is still being read while any of them is: one that fails leaves the others' mail, and no
    /// failure of the list's own to try again.
    func testOneInboxThatCantBeReadLeavesEveryAccountsInboxAsItIs() async {
        let folder = Folder(count: 3)
        folder.core.lists { [rows = folder.rows] _ in FakeCore.Listed(rows.value, sync: .syncing) }
        let list = folder.list(.inboxes(grouped: false, only: nil))
        list.start()
        await until { list.facts.sync == .syncing }
        list.heard(Self.read(ok: false))
        XCTAssertEqual(list.facts.sync, .done)
        XCTAssertEqual(list.total, 3)
    }

    /// A reading can fail before the opening that began it has answered: the answer then says it still goes on.
    func testAFailureHeardBeforeItsListOpensIsSaidOnceItDoes() async {
        let folder = Folder(count: 0), gate = Gate()
        folder.core.lists { _ in
            await gate.passes()
            return FakeCore.Listed([], sync: .syncing)
        }
        let list = folder.list()
        list.start()
        list.heard(Self.read(ok: false))
        gate.open()
        await until { list.firstRowsAt != nil }
        XCTAssertEqual(list.facts.sync, .failed)
    }

    /// What `folder-synced` says of Ada's `folder`.
    private static func read(folder: String = "INBOX", ok: Bool = true) -> CoreEvent {
        CoreEvent(id: "1", name: "folder-synced",
                  data: #"{"account": "ada@example.test", "folder": "\#(folder)", "ok": \#(ok)}"#)
    }

    /// An Inbox's tab, and a search, hold the copy open in the reader where it stands: the view is told the copy as it
    /// opens and each time it hears a change, with the conversation it is open as. Any other list is told of none.
    func testATabsViewIsToldTheCopyOpenInTheReader() async {
        let folder = Folder(count: 20), selection = Selection()
        let (third, fourth) = (MailCopy(Folder.row(3)), MailCopy(Folder.row(4)))
        let unread = MailList.folder(account: third.account, folder: "INBOX", grouped: false, only: .unread)
        for named in [unread, .search(q: "is:unread", account: nil, thread: nil, lane: false)] {
            let from = folder.core.listCalls.count
            selection.copy = third
            let list = folder.list(named, selection: selection)
            list.start()
            await until { list.firstRowsAt != nil }
            selection.copy = fourth
            list.openName = { $0.whole("t4") }
            list.refresh()
            await until { folder.core.listCalls.count == from + 2 }
            XCTAssertEqual(Array(folder.core.listCalls[from...]),
                           [.open(named, keep: third.alone, shown: .rows(0, 50)), .hear(keep: fourth.whole("t4"))])
        }

        let list = folder.list(selection: selection)
        list.start()
        await until { list.firstRowsAt != nil }
        XCTAssertEqual(folder.core.listCalls.last, .open(Folder.list, shown: .rows(0, 50)))
    }

    /// The window that shows another list lets go of the view before it.
    func testAListLetGoClosesItsView() async {
        let folder = Folder(count: 20)
        let list = folder.list()
        list.start()
        await until { list.total == 20 }
        list.close()
        await until { folder.core.viewsOpen == 0 }
        list.refresh()
        XCTAssertEqual(folder.core.listReads, 1, "a list let go asks nothing more")
    }

    /// Rows chosen that aren't held (Select All in a long list) are read before a verb acts from the window's own
    /// view, at the places it shows them: mail come since, which the view hasn't heard of, moves no row read, as a
    /// view opened for them would take the order anew. The view is shown the screen again after, the window holds what
    /// it held, and a change heard next lines up with it.
    func testRowsNotHeldAreReadFromTheWindowsOwnViewAtThePlacesItShowsThem() async {
        let folder = Folder(count: 1000)
        let list = folder.list()
        list.start()
        await until { list.total == 1000 }
        folder.arrive(2)
        let read = await list.reading(IndexSet([2, 300, 301, 950])).value
        XCTAssertEqual(read.map(\.subject), ["Message 2", "Message 300", "Message 301", "Message 950"],
                       "the rows the window shows there, not those a new reading puts there")
        XCTAssertEqual(folder.core.listCalls, [
            .open(Folder.list, shown: .rows(0, 50)), .show(.rows(300, 2)), .show(.rows(950, 1)), .show(.rows(0, 50)),
        ], "no view opened for them, no row held asked for, and the view is shown the screen again")
        XCTAssertNil(list.row(at: 300), "what the window holds is as it was")
        XCTAssertEqual(list.row(at: 99)?.subject, "Message 99")

        list.refresh()
        await until { list.total == 1002 }
        XCTAssertEqual(list.row(at: 0)?.subject, "Message 10000")
        XCTAssertEqual(list.row(at: 2)?.subject, "Message 0", "the rows held moved down under the mail that came")
        XCTAssertEqual(folder.core.rowsSent, 2, "only the mail that came was sent")
    }

    /// A place names a row only for as long as the list stands: where a change on its way as places are read moves the
    /// rows, only those held are had, and never what stands at the others since. One that moves none loses none.
    func testRowsAreReadPastAChangeOnlyWhereItMovedNone() async throws {
        for moves in [false, true] {
            let folder = Folder(count: 300), list = folder.list(), gate = Gate(shut: false)
            folder.core.lists { [rows = folder.rows] _ in
                await gate.passes()
                return FakeCore.Listed(rows.value)
            }
            list.start()
            await until { list.total == 300 }
            gate.shut()
            list.refresh()                      // a change is on its way as the places are marked
            let reading = list.reading(IndexSet(90..<300))
            if moves { folder.arrive(1) } else { folder.rows.change { $0[5].when = "11m ago" } }
            gate.open()
            let read = await reading.value
            XCTAssertEqual(read.map(\.subject), (90..<(moves ? 100 : 300)).map { "Message \($0)" }, "moves: \(moves)")
        }
    }

    /// What was asked of the rows at some places is asked of those rows, whatever leaves the list, comes near the
    /// screen or is shown in the list's place before they have been read. A row that has left isn't had twice.
    func testRowsReadAreThoseThereWereAsTheyWereAsked() async throws {
        let folder = Folder(count: 450), list = folder.list(), gate = Gate(shut: false)
        folder.core.holdsWindows(at: gate)
        list.start()
        await until { list.total == 450 }
        gate.shut()
        list.setVisible(120..<140)              // a window is on its way
        await until { folder.core.listCalls.last == .show(.rows(120, 20)) }
        let reading = list.reading(IndexSet(0..<450))
        list.leave([MailCopy(try XCTUnwrap(list.row(at: 0)))])
        list.close()                            // another list is shown
        gate.open()
        let read = await reading.value
        XCTAssertEqual(read.map(\.subject), (1..<450).map { "Message \($0)" })
        await until { folder.core.viewsOpen == 0 }
    }

    /// A long read keeps the view to itself, so nothing moves under it, but for the rows a person scrolls to: those
    /// come between two of its runs, not after the last.
    func testRowsScrolledToComeWhileMoreAreRead() async {
        let folder = Folder(count: 20_000), list = folder.list(), gate = Gate(shut: false)
        folder.core.holdsWindows(at: gate)
        list.start()
        await until { list.total == 20_000 }
        gate.shut()
        let reading = list.reading(IndexSet(0..<20_000))
        await until { folder.core.listCalls.count == 2 }
        list.setVisible(9_000..<9_020)
        gate.open()
        await until { list.row(at: 9_010) != nil }
        XCTAssertEqual(Array(folder.core.listCalls[1..<4]), [
            .show(.rows(100, 500)), .show(.rows(9_000, 20)), .show(.rows(600, 500)),
        ])
        let read = await reading.value
        XCTAssertEqual(read.count, 20_000)
        XCTAssertEqual(read.last?.subject, "Message 19999")
        XCTAssertNotNil(list.row(at: 9_010), "and the window holds the screen's rows after")
    }

    /// The core shows so many rows at once and refuses more, so a longer read asks for a run after another: the rows
    /// chosen past those held (Select All), and a list read once from its top (a lane).
    func testALongReadAsksForNoMoreRowsAtOnceThanTheCoreShows() async throws {
        let folder = Folder(count: 1300), list = folder.list()
        list.start()
        await until { list.total == 1300 }
        let read = await list.reading(IndexSet(100..<1300)).value
        XCTAssertEqual(read.map(\.subject), (100..<1300).map { "Message \($0)" })

        let (rows, total, _) = try await Lists.read(folder.core, Folder.list, first: 1200)
        XCTAssertEqual(rows.map(\.subject), (0..<1200).map { "Message \($0)" })
        XCTAssertEqual(total, 1300)
        do {
            _ = try await folder.core.openList(Folder.list, keep: nil, shown: .rows(0, MailListModel.mostShown + 1))
            XCTFail("the core refuses more")
        } catch {
            XCTAssertEqual((error as? Problem)?.status, 400)
        }
    }
}

/// Ada's Inbox of fictional mail, newest first, as the core holds it while a test changes it.
private struct Folder {
    static let list = MailList.folder(account: "ada@example.test", folder: "INBOX", grouped: false, only: nil)
    let core = FakeCore()
    let rows: Locked<[MessageRow]>

    init(count: Int) {
        rows = Locked((0..<count).map(Self.row))
        core.lists { [rows] _ in FakeCore.Listed(rows.value) }
    }

    /// The window's list of it.
    @MainActor func list(_ list: MailList = Folder.list, selection: Selection? = nil) -> MailListModel {
        MailListModel(list, calls: core, selection: selection)
    }

    func rename(_ position: Int, _ subject: String) { rows.change { $0[position].subject = subject } }

    /// Every row's mail come `seconds` before now, or the one at `position`.
    func stamp(_ position: Int? = nil, ago seconds: Int) {
        let date = Int64(Date().timeIntervalSince1970) - Int64(seconds)
        rows.change { rows in
            for at in position.map({ $0..<$0 + 1 }) ?? rows.indices { rows[at].date = date }
        }
    }

    /// New mail at the top, as a sync brings it.
    func arrive(_ count: Int) {
        rows.change { $0.insert(contentsOf: (0..<count).map { Self.row(10_000 + $0) }, at: 0) }
    }

    static func row(_ n: Int) -> MessageRow {
        var row = Fixture.row(n, unread: n % 2 == 1, from: "Sender \(n)", date: 1_793_620_800 - Int64(n) * 60)
        row.uid = Int64(n) + 1
        return row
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
