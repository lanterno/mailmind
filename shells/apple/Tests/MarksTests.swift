import AppKit
import XCTest

/// Rows marked in a folder longer than the window holds (Select All, then a verb), while the rows past those held are
/// still being read, and once they have been.
@MainActor
final class MarksTests: XCTestCase {
    private let rows = (1...450).map { Fixture.row($0) }
    private var every: [RowName] { rows.map { MailCopy($0).alone } }

    /// Ada's Inbox in a window, of 450 messages unless a test names its own, each window of its rows waiting at a gate.
    @MainActor private struct World {
        let server: FakeCore
        let app: MailApp
        let list: MailListModel
        let gate: Gate
        var mailbox: Mailbox { app.mailbox }

        /// Select All, as the table tells of it: the rows held, and the places of the rest.
        func markAll() {
            let held = (0..<list.total).filter { list.row(at: $0) != nil }
            mailbox.chose(held.compactMap { list.row(at: $0) },
                          unheld: IndexSet(integersIn: 0..<list.total).subtracting(IndexSet(held)))
        }
    }

    private func world(_ listed: [MessageRow]? = nil) async throws -> World {
        let server = Fixture.server(rows: listed ?? rows, grouped: false), gate = Gate(shut: false), app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        let list = try XCTUnwrap(app.list)
        await until { list.row(at: 0) != nil }
        server.holdsWindows(at: gate)
        return World(server: server, app: app, list: list, gate: gate)
    }

    private func table(_ world: World) -> MailboxTableController {
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: world.mailbox.accounts)
        let controller = MailboxTableController(list: world.list, mailbox: world.mailbox, look: look, sections: true)
        controller.scrollView.frame = NSRect(x: 0, y: 0, width: 420, height: 800)
        controller.table.reloadData()
        return controller
    }

    /// What a verb is about is settled as it is asked: every mark, though they are let go of before the last has been
    /// read; and one message clicked after, at once, without waiting for them.
    func testAVerbIsAboutWhatWasChosenAsItWasAsked() async throws {
        let world = try await world(), mailbox = world.mailbox, desk = Desk()
        desk.use(world.app, calls: world.server)
        world.gate.shut()
        world.markAll()
        let muting = Task { await desk.attention.mute(mailbox.marked) }
        mailbox.star()
        try await Task.sleep(for: .milliseconds(20))
        mailbox.clearMarks()
        mailbox.chose([rows[5]])
        await mailbox.fileNow(.archive)
        XCTAssertEqual(world.server.commands, [.file(verb: .archive, rows: [every[5]])])
        mailbox.chose([rows[9]])
        world.gate.open()
        await muting.value
        await until { world.server.commands.count == 3 }
        XCTAssertTrue(world.server.commands.contains(.mute(rows: every)))
        XCTAssertTrue(world.server.commands.contains(.flag(flag: .flagged, on: true, rows: every)))
    }

    /// A window of rows on its way as everything is marked costs no mark.
    func testMarksOutliveAWindowOnItsWayAsTheyWereMade() async throws {
        let world = try await world()
        world.gate.shut()
        world.list.setVisible(120..<140)
        world.markAll()
        world.gate.open()
        await until { world.mailbox.unheld.isEmpty }
        XCTAssertEqual(world.mailbox.marks, Set(rows.map(MailCopy.init)))
        XCTAssertNotNil(world.list.row(at: 130), "and the rows scrolled to are there")
    }

    /// A row clicked before it had come opens once it has.
    func testARowClickedBeforeItCameOpensAsItComes() async throws {
        let world = try await world()
        world.gate.shut()
        world.mailbox.chose([], unheld: IndexSet(integer: 310))
        XCTAssertNil(world.app.selection.copy)
        world.gate.open()
        await until { world.app.selection.copy != nil }
        XCTAssertEqual(world.app.selection.copy?.key, 311)
        XCTAssertEqual(world.mailbox.marked.map(\.key), [311])
    }

    /// One chosen in a list left before it came is chosen no more, and marks made in the next are that list's own.
    func testARowStillComingInAListLeftIsChosenNoMore() async throws {
        let world = try await world(), mailbox = world.mailbox
        world.gate.shut()
        mailbox.chose([], unheld: IndexSet(integer: 449))
        world.app.place = .folder(account: Fixture.ada, folder: "Archive")
        await until { world.app.list?.row(at: 0) != nil }
        XCTAssertFalse(mailbox.hasTarget)
        mailbox.toggleMark(try XCTUnwrap(world.app.list?.row(at: 2)))
        world.gate.open()
        await until { world.server.viewsOpen == 1 }
        XCTAssertEqual(mailbox.marked.map(\.key), [3])
        XCTAssertNil(world.app.selection.copy)
    }

    /// Esc after Select All: the marks go, and no message opens, which would mark it read; j starts at the top.
    func testEscAfterSelectAllOpensNothing() async throws {
        let world = try await world(), mailbox = world.mailbox, controller = table(world)
        for read in [false, true] {
            if !read { world.gate.shut() }
            controller.table.selectAll(nil)
            XCTAssertEqual(mailbox.chosenRows.count + mailbox.unheld.count, 450)
            if read { await until { mailbox.unheld.isEmpty } }
            controller.follow(mailbox.marks)
            controller.table.escape()
            XCTAssertNil(world.app.selection.copy, "read: \(read)")
            XCTAssertFalse(mailbox.hasTarget, "read: \(read)")
            XCTAssertTrue(controller.table.selectedRowIndexes.isEmpty)
            world.gate.open()
        }
        mailbox.move(by: 1)
        XCTAssertEqual(world.app.selection.copy, MailCopy(rows[0]))
    }

    /// The same with every row held, where the table knows which it chose last: that is only the list's end.
    func testEscAfterSelectAllOfAShortListOpensNothing() async throws {
        let few = Array(rows.prefix(6)), world = try await world(few), controller = table(world)
        controller.table.selectAll(nil)
        XCTAssertEqual(world.mailbox.chosenRows, few)
        controller.table.escape()
        XCTAssertNil(world.app.selection.copy)
        XCTAssertFalse(world.mailbox.hasTarget)
        XCTAssertTrue(controller.commandClick(row: 2))
        XCTAssertEqual(world.mailbox.marked, [MailCopy(few[2])], "a ⌘-click then marks one row, not two")
    }

    /// The table shows the marks whose rows are held, and those still being read at their places.
    func testTheTableShowsTheMarksItHoldsAndThoseStillComing() async throws {
        let world = try await world(), mailbox = world.mailbox, controller = table(world)
        world.gate.shut()
        controller.table.selectAll(nil)
        controller.follow(mailbox.marks)
        XCTAssertEqual(controller.table.selectedRowIndexes, IndexSet(0..<450))
        world.gate.open()
        await until { mailbox.unheld.isEmpty }
        controller.follow(mailbox.marks)
        XCTAssertEqual(controller.table.selectedRowIndexes, IndexSet((0..<450).filter { world.list.row(at: $0) != nil }))
    }

    /// ⌘ on a row marks it and opens nothing, after everything marked was let go of too; one still on its way far down
    /// is marked as it comes, beside those marked before it.
    func testACommandClickMarksAndNeverOpens() async throws {
        let world = try await world(), mailbox = world.mailbox, controller = table(world)
        controller.table.selectAll(nil)
        await until { mailbox.unheld.isEmpty }
        controller.table.escape()
        XCTAssertFalse(mailbox.hasTarget)

        XCTAssertTrue(controller.commandClick(row: 2))
        XCTAssertEqual(mailbox.marked, [MailCopy(rows[2])])
        XCTAssertTrue(mailbox.marking)
        world.gate.shut()
        XCTAssertNil(world.list.row(at: 400))
        XCTAssertTrue(controller.commandClick(row: 400))
        world.gate.open()
        await until { mailbox.marked.count == 2 }
        XCTAssertEqual(mailbox.marks, [MailCopy(rows[2]), MailCopy(rows[400])])
        XCTAssertNil(world.app.selection.copy, "nothing opened")

        XCTAssertTrue(controller.commandClick(row: 2))
        XCTAssertEqual(mailbox.marked, [MailCopy(rows[400])], "and again takes the mark off")
        XCTAssertFalse(controller.commandClick(row: -1), "under the last row there is nothing to mark")
    }

    /// ⌘ adds a row to the marks or takes one off, held or still coming, and those scrolled away stay.
    func testACommandClickKeepsTheMarksScrolledAway() async throws {
        let world = try await world(), mailbox = world.mailbox, controller = table(world), table = controller.table
        table.selectAll(nil)
        await until { mailbox.unheld.isEmpty }
        controller.follow(mailbox.marks)
        controller.held = { .command }
        table.deselectRow(4)
        XCTAssertEqual(mailbox.marks.count, 449)
        XCTAssertFalse(mailbox.marks.contains(MailCopy(rows[4])))
        table.selectRowIndexes(IndexSet(integer: 310), byExtendingSelection: true)
        XCTAssertFalse(mailbox.unheld.isEmpty, "its row is still coming")
        await until { mailbox.unheld.isEmpty }
        XCTAssertEqual(mailbox.marks.count, 449, "it was one of them already")
    }

    /// A verb that waits for the marks is the last thing done from the press on: an Undo pressed meanwhile takes it
    /// back, and nothing done before it.
    func testAnUndoPressedWhileTheMarksAreReadIsOfTheVerbThatWaitsForThem() async throws {
        let world = try await world(), mailbox = world.mailbox
        await mailbox.fileNow(.archive, rows: [rows[0]])
        await until { world.list.row(at: 0) != nil && world.list.leaving.isEmpty }
        world.gate.shut()
        world.markAll()
        mailbox.file(.trash)
        await until { mailbox.isAnswering }
        mailbox.undo()
        world.gate.open()
        await until { world.server.commands.count == 3 }
        XCTAssertEqual(world.server.commands.dropFirst(), [.file(verb: .trash, rows: every), .undo(group: "command:2")])
    }

    /// A drag of the marks, or a row's menu on them, begun before the last has been read takes every one.
    func testADragAndARowsMenuTakeTheMarksStillBeingRead() async throws {
        let world = try await world(), mailbox = world.mailbox, desk = Desk(), controller = table(world)
        desk.use(world.app, calls: world.server)
        world.gate.shut()
        controller.table.selectAll(nil)
        let menu = RowMenu.rows(for: mailbox, clicked: rows[3])
        XCTAssertEqual(menu.count, 100, "the rows held say what the menu does")
        XCTAssertNil(mailbox.given(menu))
        let mute = try XCTUnwrap(desk.commands(for: menu.map(MailCopy.init), stack: nil).first { $0.key == "w" })
        mailbox.dragging = controller.dragged(controller.table.selectedRowIndexes)
        XCTAssertTrue(mailbox.drop(on: Fixture.folder("Receipts", role: "custom"), of: Fixture.ada))
        await Task.yield()
        mute.run()
        world.gate.open()
        await until { world.server.commands.count == 2 }
        XCTAssertTrue(world.server.commands.contains(.move(to: "Receipts", rows: every)))
        XCTAssertTrue(world.server.commands.contains(.mute(rows: every)))
    }
}
