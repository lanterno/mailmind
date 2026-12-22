import XCTest

/// Rows dragged from the list drop on the rail's folders and move there, as Move To moves them: only on a folder that
/// takes filing, and only rows of that folder's account. Into another app a row goes as its subject.
@MainActor
final class RowDragTests: XCTestCase {
    private func opened(_ server: FakeCore) async throws -> (MailApp, MailboxTableController) {
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        let list = try XCTUnwrap(app.list)
        await until { list.row(at: 0) != nil }
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: app.mailbox.accounts)
        let controller = MailboxTableController(list: list, mailbox: app.mailbox, look: look, sections: true)
        controller.scrollView.frame = NSRect(x: 0, y: 0, width: 420, height: 800)
        controller.table.reloadData()
        return (app, controller)
    }

    private let receipts = Fixture.folder("Receipts", role: "custom")

    func testAFolderTakesOnlyItsAccountsRowsAndOnlyIfItTakesFiling() async throws {
        let (app, _) = try await opened(Fixture.server(grouped: false))
        let mailbox = app.mailbox
        XCTAssertFalse(mailbox.takesDrop(receipts, of: Fixture.ada), "nothing is being dragged")
        mailbox.dragging = [Fixture.row(1), Fixture.row(3)]
        XCTAssertTrue(mailbox.takesDrop(receipts, of: Fixture.ada))
        XCTAssertFalse(mailbox.takesDrop(Fixture.folder("Drafts", role: "drafts", filing: false), of: Fixture.ada))
        XCTAssertFalse(mailbox.takesDrop(Fixture.folder("INBOX", role: "inbox"), of: Fixture.work),
                       "a move stays in its account")
        mailbox.dragging = [Fixture.row(1), Fixture.row(2, account: Fixture.work)]
        XCTAssertFalse(mailbox.takesDrop(receipts, of: Fixture.ada))
        XCTAssertFalse(mailbox.drop(on: receipts, of: Fixture.ada))
    }

    func testADropMovesTheRowsDraggedThere() async throws {
        let server = Fixture.server(grouped: false)
        let (app, _) = try await opened(server)
        let mailbox = app.mailbox, dragged = [Fixture.row(1), Fixture.row(3)]
        mailbox.dragging = dragged
        XCTAssertTrue(mailbox.drop(on: receipts, of: Fixture.ada))
        XCTAssertTrue(mailbox.dragging.isEmpty, "the drag is done with")
        await until { !server.commands.isEmpty }
        XCTAssertEqual(server.commands, [.move(to: "Receipts", rows: dragged.map { MailCopy($0).alone })])
    }

    /// One of the rows marked, dragged, takes every one of them, those past the rows the window holds too; any other
    /// row goes alone.
    func testARowOfTheMarksDraggedTakesThemAll() async throws {
        let rows = (1...450).map { Fixture.row($0) }
        let (app, controller) = try await opened(Fixture.server(rows: rows, grouped: false))
        let mailbox = app.mailbox
        mailbox.chose((0..<100).compactMap { app.list?.row(at: $0) }, unheld: IndexSet(100..<300))
        await until { mailbox.unheld.isEmpty }
        XCTAssertEqual(controller.dragged(IndexSet(0..<100)), Array(rows.prefix(300)))
        mailbox.chose([rows[1], rows[2]])
        XCTAssertEqual(controller.dragged(IndexSet(integer: 50)), [rows[50]])
    }

    func testARowGoesToAnotherAppAsItsSubject() async throws {
        let (_, controller) = try await opened(Fixture.server(grouped: false))
        let writer = try XCTUnwrap(controller.tableView(controller.table, pasteboardWriterForRow: 0) as? NSPasteboardItem)
        XCTAssertEqual(writer.string(forType: .string), "Launch date")
        XCTAssertNil(controller.tableView(controller.table, pasteboardWriterForRow: 10_000))
    }
}
