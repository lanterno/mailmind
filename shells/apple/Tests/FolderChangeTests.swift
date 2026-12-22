import XCTest

/// Folders made from the Mac app, through the server's folder routes: New Folder in Move To makes the folder, then
/// moves the mail chosen into it; a refusal is said in the server's words and moves nothing.
@MainActor
final class FolderChangeTests: XCTestCase {
    private func opened(_ server: FakeCore) async -> MailApp {
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        await until { app.list?.row(at: 0) != nil }
        return app
    }

    func testNewFolderMakesItThenMovesTheMailChosenThere() async throws {
        let server = Fixture.server(grouped: false)
        server.on("POST", API.Post.FoldersCreate.path, API.FolderChanged(folder: "Tickets", ok: true))
        let app = await opened(server)
        let mailbox = app.mailbox
        let chosen = try XCTUnwrap(app.list?.row(at: 2))
        mailbox.chose([chosen])
        let foldersRead = server.asked(API.Get.Folders.path).count
        let said = await mailbox.makeFolderAndMove("Tickets", ask: MoveAsk(account: Fixture.ada, from: "INBOX"))
        XCTAssertEqual(said, .done("Tickets"))
        let made = try JSONDecoder().decode(API.NewFolderBody.self,
                                            from: try XCTUnwrap(server.asked(API.Post.FoldersCreate.path).first).body)
        XCTAssertEqual(made, API.NewFolderBody(account: Fixture.ada, name: "Tickets"))
        XCTAssertGreaterThan(server.asked(API.Get.Folders.path).count, foldersRead, "the rail reads the new folder")
        XCTAssertEqual(server.commands, [.move(to: "Tickets", rows: [MailCopy(chosen).alone])])
    }

    func testARefusalIsSaidInTheServersWordsAndMovesNothing() async throws {
        let server = Fixture.server(grouped: false)
        server.on("POST", API.Post.FoldersCreate.path) { _ in
            FakeCore.refused(409, "There’s a folder by that name already.")
        }
        let app = await opened(server)
        app.mailbox.chose([try XCTUnwrap(app.list?.row(at: 0))])
        let said = await app.mailbox.makeFolderAndMove("Receipts", ask: MoveAsk(account: Fixture.ada, from: "INBOX"))
        XCTAssertEqual(said, .refused("There’s a folder by that name already."))
        XCTAssertEqual(server.commands, [])
    }

    func testTheFolderDialogComesBeforeMoveTo() {
        let move = MoveAsk(account: Fixture.ada, from: "INBOX")
        XCTAssertEqual(WindowDialog.shown(moving: move, folder: .create(move, name: "Tickets"), savingView: nil,
                                          sheet: nil, planned: nil, palette: false, keys: false),
                       .folder(.create(move, name: "Tickets")))
        XCTAssertEqual(WindowDialog.shown(moving: move, savingView: nil, sheet: nil, planned: nil, palette: false,
                                          keys: false), .move(move))
    }

    /// What Move To offers once a name is typed: the folders it matches, then a new folder by that name, headed as one.
    func testATypedEntryCanNameItsOwnHeading() {
        let folder = Entries.Entry(id: "Receipts", label: "Receipts") {}
        let typed: (String) -> Entries.Entry? = { words in
            Entries.Entry(id: "new", group: "New folder", label: "Make “\(words)” and move there") {}
        }
        let rows = Entries.rows("Rec", entries: [folder], starters: [], typed: typed)
        XCTAssertEqual(rows.map(\.entry.id), ["Receipts", "new"])
        XCTAssertEqual(rows.map(\.section), ["Commands", "New folder"])
    }
}
