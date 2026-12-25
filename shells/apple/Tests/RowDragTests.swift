import AppKit
import SwiftUI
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

    /// A folder in the rail and the list agree on what a drag does: the rows move. Over the folder, AppKit is told so,
    /// the folder lights, and a drop there moves them; rows of another account it turns down.
    func testAFolderInTheRailLightsAndTakesTheListsRows() async throws {
        let server = Fixture.server(grouped: false)
        let (app, controller) = try await opened(server)
        let mailbox = app.mailbox, lit = Lit()
        let folder = try XCTUnwrap(mailbox.folders(of: Fixture.ada).first { $0.takesFiling && $0.name != "INBOX" })
        let place = Place.folder(account: Fixture.ada, folder: folder.name)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 36), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = NSHostingView(rootView: Color.red.frame(width: 200, height: 36).modifier(
            RailDrop(mailbox: mailbox, place: place, id: "f", on: Binding(get: { lit.id }, set: { lit.id = $0 }))))
        window.layoutIfNeeded()
        let into: any NSDraggingDestination = try XCTUnwrap(Self.takesDrops(in: window.contentView))
        let mask = controller.table.draggingSession(NSDraggingSession(), sourceOperationMaskFor: .withinApplication)
        let writer = try XCTUnwrap(controller.tableView(controller.table, pasteboardWriterForRow: 0))
        let drag = Drag(over: window, at: NSPoint(x: 100, y: 18), mask: mask, writing: writer)
        defer { drag.draggingPasteboard.releaseGlobally() }

        mailbox.dragging = [Fixture.row(2, account: Fixture.work)]
        XCTAssertEqual(into.draggingEntered?(drag) ?? [], [])
        into.draggingExited?(drag)
        mailbox.dragging = [Fixture.row(1)]
        _ = into.draggingEntered?(drag)
        XCTAssertEqual(into.draggingUpdated?(drag) ?? [], .move)
        await until { lit.id == "f" }
        XCTAssertTrue((into.prepareForDragOperation?(drag) ?? true) && (into.performDragOperation?(drag) ?? false))
        await until { !server.commands.isEmpty }
        XCTAssertEqual(server.commands, [.move(to: folder.name, rows: [MailCopy(Fixture.row(1)).alone])])
        XCTAssertNil(lit.id)
    }

    @MainActor private final class Lit {
        var id: String?
    }

    /// The view that takes drops, `view` or one under it.
    private static func takesDrops(in view: NSView?) -> NSView? {
        guard let view else { return nil }
        if !view.registeredDraggedTypes.isEmpty { return view }
        return view.subviews.lazy.compactMap { takesDrops(in: $0) }.first
    }

    func testARowGoesToAnotherAppAsItsSubject() async throws {
        let (_, controller) = try await opened(Fixture.server(grouped: false))
        let writer = try XCTUnwrap(controller.tableView(controller.table, pasteboardWriterForRow: 0) as? NSPasteboardItem)
        XCTAssertEqual(writer.string(forType: .string), "Launch date")
        XCTAssertNil(controller.tableView(controller.table, pasteboardWriterForRow: 10_000))
    }
}

/// A drag of the list's rows as AppKit tells a view of one over it: where the pointer is, what its source allows, and
/// what it carries, on a pasteboard of its own.
@MainActor
private final class Drag: NSObject, @MainActor NSDraggingInfo {
    let draggingDestinationWindow: NSWindow?
    let draggingLocation: NSPoint
    let draggingSourceOperationMask: NSDragOperation
    let draggingPasteboard = NSPasteboard.withUniqueName()

    init(over window: NSWindow, at point: NSPoint, mask: NSDragOperation, writing: any NSPasteboardWriting) {
        draggingDestinationWindow = window
        draggingLocation = point
        draggingSourceOperationMask = mask
        super.init()
        draggingPasteboard.writeObjects([writing])
    }

    var draggedImageLocation: NSPoint { draggingLocation }
    var draggedImage: NSImage? { nil }
    var draggingSource: Any? { nil }
    var draggingSequenceNumber: Int { 1 }
    var draggingFormation: NSDraggingFormation = .default
    var animatesToDestination = false
    var numberOfValidItemsForDrop = 1
    var springLoadingHighlight: NSSpringLoadingHighlight { .none }

    func slideDraggedImage(to screenPoint: NSPoint) {}

    func enumerateDraggingItems(options enumOpts: NSDraggingItemEnumerationOptions, for view: NSView?,
                                classes classArray: [AnyClass],
                                searchOptions: [NSPasteboard.ReadingOptionKey: Any],
                                using block: @escaping (NSDraggingItem, Int, UnsafeMutablePointer<ObjCBool>) -> Void) {}

    func resetSpringLoading() {}
}
