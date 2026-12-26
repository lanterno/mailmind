import AppKit
import SwiftUI
import WebKit
import XCTest

/// The list's keys as they come, real `NSEvent`s through the table's own `keyDown`, and what they do to the list,
/// the reader beside it and the window's keyboard.
@MainActor
final class ListKeysTests: XCTestCase {
    private var routes = DeskRoutes()
    /// The window's desk, kept for the test: the mailbox holds its hooks weakly.
    private var desk: Desk?
    /// The app, kept for the test: the table holds its mailbox weakly, and a test that names only the table would
    /// otherwise lose it, and the table's keys with it.
    private var app: MailApp?

    override func setUp() async throws {
        routes = DeskRoutes()
    }

    override func tearDown() async throws {
        desk = nil
        app = nil
    }

    /// The Inbox's first six rows in the list's table, the desk joined to its window.
    private func table(brief: Bool = false, server: FakeCore = Fixture.server(rows: Array(Fixture.inbox.prefix(6))))
        async throws -> (MailApp, MailboxTableController)
    {
        let app = MailApp()
        self.app = app
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        let desk = Desk()
        desk.use(app, calls: routes)
        self.desk = desk
        app.openList()
        let list = try XCTUnwrap(app.list)
        await until { list.row(at: list.total - 1) != nil }
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: app.mailbox.accounts)
        let controller = MailboxTableController(list: list, mailbox: app.mailbox, look: look, sections: true)
        controller.setBrief(brief ? BriefLine(needs: [], waiting: 0, canWait: 0) : nil, chosen: false)
        controller.scrollView.frame = NSRect(x: 0, y: 0, width: 420, height: 800)
        controller.table.reloadData()
        return (app, controller)
    }

    /// A window as wide as the list and a reader beside it.
    private func window() -> NSWindow {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 860, height: 800), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        return window
    }

    /// A key typed in the list, as AppKit hands it over: its characters, its key code, what was held.
    private func press(_ typed: String, _ table: NSView, code: UInt16 = 0, held: NSEvent.ModifierFlags = []) {
        table.keyDown(with: try! RealKeys.event(typed, code, held: held, in: table.window))
    }

    // MARK: Keys the list doesn't use

    /// The row's ring goes at once as the keyboard leaves the list, and is back as it comes back.
    func testTheRowsRingGoesWithTheKeyboard() async throws {
        let (app, controller) = try await table()
        let table = controller.table, window = window()
        window.contentView = Host()
        defer { window.contentView = nil }
        window.contentView?.addSubview(controller.scrollView)
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        window.contentView?.addSubview(field)
        window.layoutIfNeeded()
        XCTAssertEqual(controller.scrollView.verticalScroller?.refusesFirstResponder, true, "no stop of Tab's")

        XCTAssertTrue(window.makeFirstResponder(table))
        press("j", table)
        // As the window does once it draws again.
        controller.follow(app.mailbox.marks)
        table.layoutSubtreeIfNeeded()
        let cell = try XCTUnwrap(table.view(atColumn: 0, row: 0, makeIfNecessary: false) as? MailRowCell)
        XCTAssertTrue(cell.state.keyed, "j chose it")
        XCTAssertTrue(window.makeFirstResponder(field))
        XCTAssertFalse(cell.state.keyed, "Tab moved on")
        XCTAssertTrue(window.makeFirstResponder(table))
        XCTAssertTrue(cell.state.keyed, "and came back")
    }

    func testAKeyTheListDoesntUseKeepsThePlaceAndOpensNoBrief() async throws {
        let (app, controller) = try await table(brief: true)
        let table = controller.table
        XCTAssertFalse(table.allowsTypeSelect, "no row is chosen by the letter its sender starts with")
        table.selectRowIndexes(IndexSet(integer: 3), byExtendingSelection: false)
        let open = try XCTUnwrap(app.selection.copy)
        let place = app.place
        for (typed, held) in [("7", []), ("y", []), ("q", []), ("Q", .shift), (" ", []), ("~", .shift)]
            as [(String, NSEvent.ModifierFlags)]
        {
            press(typed, table, held: held)
            XCTAssertEqual(table.selectedRowIndexes, IndexSet(integer: 3), "\(typed) keeps the row chosen")
            XCTAssertEqual(app.selection.copy, open, "\(typed) keeps the message open")
            XCTAssertEqual(app.place, place, "\(typed) opens no brief")
        }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(routes.sent.filter { $0.method == "POST" }.isEmpty, "nothing is written by AI on its own")
    }

    func testTheListsOwnKeysStillGoWhereTheyDid() async throws {
        let (app, controller) = try await table()
        let table = controller.table
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        press("j", table)
        XCTAssertEqual(app.selection.copy?.key, 3, "j goes on to the next row")
        var focused = 0
        app.mailbox.keys["\r"] = { focused += 1 }
        press("\r", table, code: 36)
        XCTAssertEqual(focused, 1, "Return is the shell's, for focus reading")
        XCTAssertTrue(MailboxTableView.tablesOwn(NSDownArrowFunctionKey), "the arrows are the table's")
        XCTAssertTrue(MailboxTableView.tablesOwn(0x09), "and Tab, which leaves the list")
        XCTAssertFalse(MailboxTableView.tablesOwn(0x0D))
        XCTAssertFalse(MailboxTableView.tablesOwn(Int(("x" as Character).asciiValue!)))
    }

    /// Under a layout whose letters aren't Latin (Arabic, its characters on the US key codes, as macOS hands them
    /// over), each key does what it does under ABC: ت is j, ي is d, ث is e, and ل then س goes to Sent. With ⌘ held it
    /// is the menus', and a field gets the Arabic typed in it, from the list's table or from the window behind it.
    func testUnderANonLatinLayoutEachKeyIsTheOneItStandsOn() async throws {
        let close = try KeyLayouts.arabic()
        defer { close() }
        let inbox = Array(Fixture.inbox.prefix(6))
        let server = Fixture.server(rows: inbox)
        // Sent has rows of its own, none of them the Inbox's, so a key that reaches a list other than Sent's shows.
        let sentRows = (101...106).map { Fixture.row($0, folder: "Sent") }
        server.lists { list in
            if case .folder(_, "Sent", _, _) = list { FakeCore.Listed(sentRows) } else { FakeCore.Listed(inbox) }
        }
        let (app, controller) = try await table(server: server)
        let table = controller.table
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        press("ت", table, code: 38)
        XCTAssertEqual(app.selection.copy?.key, 3, "ت is j: on to the next row")
        press("ن", table, code: 40)
        XCTAssertEqual(app.selection.copy?.key, 2, "ن is k: back up")
        press("ي", table, code: 2, held: .command)
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(server.commands, [], "⌘ي is the menus', never d")
        press("ي", table, code: 2)
        await until { server.commands.count == 1 }
        press("ث", table, code: 14)
        await until { server.commands.count == 2 }
        let filed: [Command] = [.file(verb: .trash, rows: [MailCopy(inbox[1]).whole("t2")]),
                                .file(verb: .archive, rows: [MailCopy(inbox[2]).alone])]
        XCTAssertEqual(server.commands, filed, "ي is d, and ث is e on the row it went on to")
        press("ل", table, code: 5)
        press("س", table, code: 1)
        XCTAssertEqual(app.place, .folder(account: Fixture.ada, folder: "Sent"), "ل then س is g s")

        // A field keeps the Arabic typed in it, and nothing is filed.
        let window = window()
        let host = NSHostingView(rootView: Color.clear.frame(width: 860, height: 800))
        window.contentView = host
        host.addSubview(controller.scrollView)
        UntakenKeys.Catcher.hang(on: window, for: app.mailbox)
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        host.addSubview(field)
        XCTAssertTrue(window.makeFirstResponder(field))
        window.sendEvent(try KeyLayouts.event("ث", 14, in: window))
        window.sendEvent(try KeyLayouts.event("ي", 2, in: window))
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(field.currentEditor()?.string, "ثي", "the field gets what was typed")
        XCTAssertEqual(server.commands, filed, "and nothing is filed")

        // From the window behind the list, a key nothing took goes on to the list as the key it stands on. Sent's
        // rows are read first, as a person sees them before pressing j there: pressed while they were still on their
        // way (a loaded runner), j had no rows to move through and the test failed now and then.
        XCTAssertTrue(window.makeFirstResponder(host))
        let sent = try XCTUnwrap(app.list)
        await until { sent.total > 0 && sent.row(at: 0) != nil }
        let before = app.selection.copy
        window.sendEvent(try KeyLayouts.event("ت", 38, in: window))
        let moved = try XCTUnwrap(app.selection.copy, "ت opens a row, as j does")
        XCTAssertNotEqual(moved, before, "ت moves the list, as j does")
        XCTAssertTrue(sentRows.contains { MailCopy($0) == moved }, "to one of Sent's rows")
        XCTAssertNotNil(sent.position(of: moved))
        XCTAssertTrue(window.firstResponder === table, "and the list has the keyboard")
        window.contentView = nil
    }

    func testWhileADialogIsUpTheListsKeysWait() async throws {
        let server = Fixture.server(rows: Array(Fixture.inbox.prefix(6)))
        let (app, controller) = try await table(server: server)
        let table = controller.table
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        let open = app.selection.copy
        app.mailbox.dialogUp = true
        press("j", table)
        press("e", table)
        XCTAssertEqual(app.selection.copy, open, "j doesn't move the list behind the scrim")
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(server.commands, [], "and e files nothing")
    }

    // MARK: Space

    private final class Flipped: NSView {
        override var isFlipped: Bool { true }
    }

    /// The reader beside the list: a scroll view 300 points high over a message 2000 points long.
    @discardableResult
    private func reader(in window: NSWindow) -> NSScrollView {
        let scroll = NSScrollView(frame: NSRect(x: 440, y: 0, width: 400, height: 300))
        let document = Flipped(frame: NSRect(x: 0, y: 0, width: 400, height: 2000))
        document.addSubview(FrameWebView(frame: NSRect(x: 0, y: 0, width: 400, height: 2000),
                                         configuration: WKWebViewConfiguration()))
        scroll.documentView = document
        window.contentView?.addSubview(scroll)
        return scroll
    }

    func testSpacePagesTheMessageOpenBesideTheList() async throws {
        let (_, controller) = try await table()
        let window = window()
        window.contentView?.addSubview(controller.scrollView)
        let scroll = reader(in: window)
        let table = controller.table
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        press(" ", table, code: 49)
        XCTAssertEqual(scroll.contentView.bounds.minY, 260, "a page down, less a little kept in sight")
        XCTAssertEqual(table.selectedRowIndexes, IndexSet(integer: 1), "and the list keeps its place")
        press(" ", table, code: 49, held: .shift)
        XCTAssertEqual(scroll.contentView.bounds.minY, 0, "⇧Space pages back up")
        press(" ", table, code: 49, held: .shift)
        XCTAssertEqual(scroll.contentView.bounds.minY, 0, "and goes no higher than the top")
        window.contentView = nil
    }

    // MARK: The keyboard as the list comes

    /// A window's content as SwiftUI's is: it takes the keyboard for a button clicked in it.
    private final class Host: NSView {
        override var acceptsFirstResponder: Bool { true }
    }

    func testAListComingIntoTheWindowTakesTheKeyboard() async throws {
        let (_, controller) = try await table()
        let window = window()
        window.contentView = Host()
        window.contentView?.addSubview(controller.scrollView)
        let table = controller.table
        XCTAssertTrue(window.initialFirstResponder === table, "the list, not the search, as the window opens")
        await until { window.firstResponder === table }

        // A tab clicked: SwiftUI holds the keyboard, and the list that comes in its place takes it.
        XCTAssertTrue(window.makeFirstResponder(window.contentView))
        table.takeKeyboardIfNowhere()
        XCTAssertTrue(window.firstResponder === window.contentView, "only a list just placed takes it from SwiftUI")
        table.takeKeyboardIfNowhere(placed: true)
        XCTAssertTrue(window.firstResponder === table)

        // A field has it: nothing takes it from there.
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        window.contentView?.addSubview(field)
        XCTAssertTrue(window.makeFirstResponder(field))
        table.takeKeyboardIfNowhere(placed: true)
        XCTAssertFalse(window.firstResponder === table)
        window.contentView = nil
    }

    /// Placed under the first run's welcome, the list takes the keyboard once the first account's rows show, from
    /// where the window put it as the welcome went, and only then. The splitter keeps only a focus Tab gave it.
    func testAListPlacedUnderTheWelcomeTakesTheKeyboardOnceTheFirstRowsShow() async throws {
        let (_, controller) = try await table()
        let table = controller.table
        var welcome = true
        table.welcomeUp = { welcome }
        let window = window()
        window.contentView = Host()
        window.contentView?.addSubview(controller.scrollView)
        XCTAssertTrue(window.makeFirstResponder(window.contentView))
        table.takeKeyboardIfNowhere(placed: true)
        XCTAssertFalse(window.firstResponder === table, "not under the welcome")
        table.rowsShown()
        XCTAssertFalse(window.firstResponder === table, "nor while it stands")
        welcome = false
        table.rowsShown()
        XCTAssertTrue(window.firstResponder === table, "the first account's rows show: the list has the keyboard")
        XCTAssertTrue(window.makeFirstResponder(window.contentView))
        table.rowsShown()
        XCTAssertFalse(window.firstResponder === table, "once: rows that come later leave the keyboard where it is")
        window.contentView = nil

        let tab = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
                                   context: nil, characters: "\t", charactersIgnoringModifiers: "\t", isARepeat: false,
                                   keyCode: 48)
        let click = NSEvent.mouseEvent(with: .leftMouseDown, location: .zero, modifierFlags: [], timestamp: 0,
                                       windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)
        XCTAssertTrue(MeadowSplitter.keepsFocus(after: tab), "Tab brings the keyboard to the splitter")
        XCTAssertFalse(MeadowSplitter.keepsFocus(after: click), "a click gives it back to the list")
        XCTAssertFalse(MeadowSplitter.keepsFocus(after: nil), "and so does the window opening")
    }

    /// A click on the window's SwiftUI (the brief's card, a lane) leaves the keyboard there, where no list key once
    /// worked: a single key nothing takes goes on to the list, which takes the keyboard with it; where no list is
    /// shown it runs as the list runs it, so z undoes. A field keeps every key typed in it.
    func testTheListsKeysWorkAfterAClickOnTheWindowsSwiftUI() async throws {
        let server = Fixture.server(rows: Array(Fixture.inbox.prefix(6)))
        let (app, controller) = try await table(server: server)
        let window = window()
        let host = NSHostingView(rootView: Color.clear.frame(width: 860, height: 800))
        window.contentView = host
        host.addSubview(controller.scrollView)
        let catcher = UntakenKeys.Catcher.hang(on: window, for: app.mailbox)
        XCTAssertTrue(UntakenKeys.Catcher.hang(on: window, for: app.mailbox) === catcher, "once a window")
        // The list took the keyboard as it came: a click on SwiftUI takes it from there.
        try await Task.sleep(for: .milliseconds(20))
        XCTAssertTrue(window.makeFirstResponder(host), "a click on SwiftUI: the keyboard is its")
        func type(_ key: String, _ code: UInt16, in window: NSWindow) async throws {
            window.sendEvent(try XCTUnwrap(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
                context: nil, characters: key, charactersIgnoringModifiers: key, isARepeat: false, keyCode: code)))
            for _ in 0..<10 { try await Task.sleep(for: .milliseconds(10)) }
        }
        try await type("j", 38, in: window)
        let first = MailCopy(try XCTUnwrap(app.list?.row(at: 0)))
        XCTAssertEqual(app.selection.copy, first, "j goes on to the list, which opens its first row")
        XCTAssertTrue(window.firstResponder === controller.table, "and the list has the keyboard")
        try await type("j", 38, in: window)
        XCTAssertEqual(app.selection.copy, MailCopy(try XCTUnwrap(app.list?.row(at: 1))))

        // A field: what is typed is its own.
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        host.addSubview(field)
        XCTAssertTrue(window.makeFirstResponder(field))
        let open = app.selection.copy
        try await type("k", 40, in: window)
        XCTAssertEqual(app.selection.copy, open, "k typed in a field moves nothing")
        XCTAssertEqual(field.currentEditor()?.string, "k")
        window.contentView = nil

        // No list shown: z undoes, as the toast says.
        let bare = self.window()
        let lone = NSHostingView(rootView: Color.clear.frame(width: 860, height: 800))
        bare.contentView = lone
        UntakenKeys.Catcher.hang(on: bare, for: app.mailbox)
        XCTAssertTrue(bare.makeFirstResponder(lone))
        try await type("z", 6, in: bare)
        await until { !server.commands.isEmpty }
        XCTAssertEqual(server.commands, [.undo(group: nil)], "the last thing done, no toast offering its own")
        bare.contentView = nil
    }

    /// The same in a window whose content view has a view controller, as the windows SwiftUI opens do: AppKit keeps the
    /// controller next after the view, and a catcher put between the two stood in no chain at all.
    func testTheListsKeysWorkWhereTheContentHasAController() async throws {
        let (app, controller) = try await table()
        let window = window(), host = NSHostingController(rootView: Color.clear.frame(width: 860, height: 800))
        window.contentViewController = host
        defer { window.contentViewController = nil }
        host.view.addSubview(controller.scrollView)
        XCTAssertTrue(host.view.nextResponder === host, "the case at hand")
        let catcher = UntakenKeys.Catcher.hang(on: window, for: app.mailbox)
        UntakenKeys.Catcher.hang(on: window, for: app.mailbox)
        let chain = Array(sequence(first: host.view as NSResponder, next: { $0 === window ? nil : $0.nextResponder })
            .prefix(20))
        XCTAssertTrue(chain.last === window, "the chain still ends at the window: \(chain)")
        XCTAssertEqual(chain.filter { $0 === catcher }.count, 1, "with the catcher in it once: \(chain)")
        XCTAssertTrue(chain.dropLast().last === catcher, "last before the window: \(chain)")

        try await Task.sleep(for: .milliseconds(20))
        XCTAssertTrue(window.makeFirstResponder(host.view), "a click on SwiftUI: the keyboard is its")
        window.sendEvent(try RealKeys.event("j", 38, in: window))
        await until { app.selection.copy != nil }
        XCTAssertEqual(app.selection.copy, MailCopy(try XCTUnwrap(app.list?.row(at: 0))))
        XCTAssertTrue(window.firstResponder === controller.table, "and the list has the keyboard")
    }

    /// What e on the Inbox's first row does, then d on the one it goes on to, a conversation's.
    private static let archivedThenDeleted: [Command] = [
        .file(verb: .archive, rows: [MailCopy(Fixture.inbox[0]).alone]),
        .file(verb: .trash, rows: [MailCopy(Fixture.inbox[1]).whole("t2")]),
    ]

    /// After a click on the window's SwiftUI, e and d still reach the list past the Edit menu, whose Emoji & Symbols
    /// and Start Dictation the menu bar matches on e and d alone: the keys pressed as a person presses them.
    func testEAndDReachTheListPastTheEditMenuAfterAClickOnSwiftUI() async throws {
        let (taken, restore) = RealKeys.withEditMenu()
        defer { restore() }
        let server = Fixture.server(rows: Array(Fixture.inbox.prefix(6)))
        let (app, controller) = try await table(server: server)
        let window = window()
        let host = NSHostingView(rootView: Color.clear.frame(width: 860, height: 800))
        window.contentView = host
        host.addSubview(controller.scrollView)
        UntakenKeys.Catcher.hang(on: window, for: app.mailbox)
        RealKeys.key(window)
        defer {
            window.orderOut(nil)
            window.contentView = nil
        }
        func type(_ key: String, _ code: UInt16) async throws {
            XCTAssertTrue(window.makeFirstResponder(host), "a click on SwiftUI: the keyboard is its")
            try RealKeys.press(key, code, in: window)
            for _ in 0..<10 { try await Task.sleep(for: .milliseconds(10)) }
        }
        try await type("j", 38)
        XCTAssertNotNil(app.selection.copy, "j opens the first row")
        try await type("e", 14)
        await until { server.commands.count == 1 }
        try await type("d", 2)
        await until { server.commands.count == 2 }
        XCTAssertEqual(server.commands, Self.archivedThenDeleted)
        XCTAssertEqual(taken.keys, [], "the Edit menu took neither")
    }

    /// Under Arabic, the keys d and e stand on (key codes 2 and 14) type ي and ث, as the layout's own table says,
    /// and still reach the list's single keys as d and e, past the Edit menu: d deletes and e archives.
    func testDAndEUnderArabicReachTheListAsDAndE() async throws {
        let close = try KeyLayouts.arabic()
        defer { close() }
        let (taken, restore) = RealKeys.withEditMenu()
        defer { restore() }
        XCTAssertEqual(try RealKeys.event(2, layout: .arabic).characters, "ي", "the layout's own character")
        XCTAssertEqual(try RealKeys.event(14, layout: .arabic).characters, "ث")
        let server = Fixture.server(rows: Array(Fixture.inbox.prefix(6)))
        let (app, controller) = try await table(server: server)
        let window = window()
        let host = NSHostingView(rootView: Color.clear.frame(width: 860, height: 800))
        window.contentView = host
        host.addSubview(controller.scrollView)
        UntakenKeys.Catcher.hang(on: window, for: app.mailbox)
        RealKeys.key(window)
        defer {
            window.orderOut(nil)
            window.contentView = nil
        }
        func type(_ code: UInt16) async throws {
            XCTAssertTrue(window.makeFirstResponder(host), "a click on SwiftUI: the keyboard is its")
            try RealKeys.press(code, layout: .arabic, in: window)
            for _ in 0..<10 { try await Task.sleep(for: .milliseconds(10)) }
        }
        try await type(38)
        XCTAssertNotNil(app.selection.copy, "ت is j: it opens the first row")
        try await type(14)
        await until { server.commands.count == 1 }
        try await type(2)
        await until { server.commands.count == 2 }
        XCTAssertEqual(server.commands, Self.archivedThenDeleted, "ث is e: it archives; ي is d: it deletes")
        XCTAssertEqual(taken.keys, [], "the Edit menu took neither")
    }

    /// Return in the search field leaves the keyboard there, as the page's does, where J would be typed: the empty
    /// pane says ↓ then, and ↓ goes on to the list, which takes the keyboard and opens its first row.
    func testTheEmptyPaneSaysTheKeyThatStartsAtTheTopFromWhereTheKeyboardIs() async throws {
        let (app, controller) = try await table()
        let window = window()
        window.contentView = Host()
        window.contentView?.addSubview(controller.scrollView)
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        window.contentView?.addSubview(field)
        XCTAssertTrue(window.makeFirstResponder(field))
        XCTAssertEqual(PaneEmptyWords.of(app).line, "Or press J to start at the top.")
        app.mailbox.inSearchField = true
        XCTAssertEqual(PaneEmptyWords.of(app).line, "Or press ↓ to start at the top.")
        app.mailbox.enterList(in: window)
        XCTAssertTrue(window.firstResponder === controller.table, "↓ hands the keyboard to the list")
        XCTAssertEqual(app.selection.copy, MailCopy(try XCTUnwrap(app.list?.row(at: 0))), "and opens its first row")
        window.contentView = nil
    }

    /// Esc out of a search, with a message chosen there that stands far down its Inbox: back in the Inbox the message
    /// stays chosen, and its row is scrolled into view as the Inbox's rows come.
    func testLeavingASearchShowsTheRowOfTheMessageStillChosen() async throws {
        let rows = (1...60).map { Fixture.row($0) }
        let app = MailApp()
        self.app = app
        app.mailbox.standIn = Fixture.server(rows: rows)
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        app.place = .search(Search(q: "budget"))
        let far = rows[50]
        app.mailbox.chose([far])
        app.mailbox.leaveSearch()
        XCTAssertEqual(app.place, .allInboxes)
        let list = try XCTUnwrap(app.list)
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: app.mailbox.accounts)
        let controller = MailboxTableController(list: list, mailbox: app.mailbox, look: look, sections: true)
        defer { controller.stop() }
        controller.scrollView.frame = NSRect(x: 0, y: 0, width: 420, height: 400)
        controller.table.reloadData()
        await until { list.position(of: MailCopy(far)) != nil }

        XCTAssertEqual(app.selection.copy, MailCopy(far), "the message stays open")
        let row = controller.table.selectedRow
        XCTAssertGreaterThan(row, 20, "its row is chosen, far down")
        XCTAssertTrue(controller.table.visibleRect.intersects(controller.table.rect(ofRow: row)), "and in view")
    }

    /// Ask, then Esc: back to where the question was asked, as the page's Esc stops asking, whether Esc comes from the
    /// window (the answer has no list to take it), the search field, or the palette that asked. A message the answer
    /// cites, opened from the palette, keeps the answer beside it. The list placed again takes the keyboard.
    func testEscOnAnAnswerGoesBackToWhereTheQuestionWasAsked() async throws {
        let (app, controller) = try await table()
        let desk = try XCTUnwrap(self.desk)
        let inbox = app.place
        let cited = MailCopy(try XCTUnwrap(app.list?.row(at: 0)))
        desk.goToAnswer()
        XCTAssertEqual(app.place, .desk(.ask))
        XCTAssertTrue(app.mailbox.leaveAsk())
        XCTAssertEqual(app.place, inbox, "Esc goes back to where the question was asked")
        XCTAssertFalse(app.mailbox.leaveAsk(), "and only from an answer")
        XCTAssertEqual(app.place, inbox)

        // From a folder, asked again on the answer, then the search field's Esc.
        let sent = Place.folder(account: Fixture.ada, folder: "Sent")
        app.place = sent
        desk.goToAnswer()
        desk.goToAnswer()
        app.mailbox.leaveSearch()
        XCTAssertEqual(app.place, sent, "back where the first question was asked")

        // The palette that asked goes back as it goes; one that came up over an answer, or that a cited message
        // was opened from, leaves the answer; and another dialog's going leaves it too.
        XCTAssertTrue(WindowOverlays.leavesAnswer(palette: true, overAnswer: false, place: .desk(.ask), open: nil))
        XCTAssertFalse(WindowOverlays.leavesAnswer(palette: true, overAnswer: true, place: .desk(.ask), open: nil))
        XCTAssertFalse(WindowOverlays.leavesAnswer(palette: true, overAnswer: false, place: .desk(.ask), open: cited))
        XCTAssertFalse(WindowOverlays.leavesAnswer(palette: false, overAnswer: false, place: .desk(.ask), open: nil))
        XCTAssertFalse(WindowOverlays.leavesAnswer(palette: true, overAnswer: false, place: inbox, open: nil))
        desk.openCited(cited)
        XCTAssertEqual(app.place, .desk(.ask))
        XCTAssertEqual(app.selection.copy, cited)
        XCTAssertTrue(app.mailbox.leaveAsk())
        XCTAssertEqual(app.place, sent, "Esc later still goes back")

        // The answer's window held the keyboard: the list that comes back takes it.
        let window = window()
        window.contentView = Host()
        XCTAssertTrue(window.makeFirstResponder(window.contentView))
        window.contentView?.addSubview(controller.scrollView)
        await until { window.firstResponder === controller.table }
        window.contentView = nil
    }

    // MARK: Esc

    func testEscEndsFocusReadingBeforeTheListsOwnEsc() async throws {
        let (app, controller) = try await table()
        let shell = MeadowShell(defaults: try XCTUnwrap(UserDefaults(suiteName: "ListKeysTests-\(UUID())")))
        controller.shell = shell
        app.place = .search(Search(q: "from:grace", account: Fixture.ada))
        shell.focus = true
        press("\u{1b}", controller.table, code: 53)
        XCTAssertFalse(shell.focus, "Esc leaves focus reading, as the legend says")
        XCTAssertNotNil(app.place?.search, "and only that: the search stays")
        press("\u{1b}", controller.table, code: 53)
        XCTAssertNil(app.place?.search, "the next Esc leaves the search")
    }

    /// A file's Quick Look put up from the reader, a person back in the list: Esc takes the preview down first, the
    /// list keeping the keyboard and its place, and the next Esc is the list's own.
    func testEscTakesAFilesQuickLookDownBeforeTheListsOwnEsc() async throws {
        let (app, controller) = try await table()
        let window = window()
        defer { window.close() }
        window.contentView?.addSubview(controller.scrollView)
        window.makeFirstResponder(controller.table)
        app.place = .search(Search(q: "from:grace", account: Fixture.ada))
        var taken = 0
        QuickLookShown.up(UUID()) { taken += 1 }

        press("\u{1b}", controller.table, code: 53)
        XCTAssertEqual(taken, 1, "Esc takes the preview down")
        XCTAssertFalse(QuickLookShown.isUp)
        XCTAssertNotNil(app.place?.search, "and only that: the search stays")
        XCTAssertTrue(window.firstResponder === controller.table, "the list keeps the keyboard")
        press("\u{1b}", controller.table, code: 53)
        XCTAssertEqual(taken, 1)
        XCTAssertNil(app.place?.search, "the next Esc is the list's: it leaves the search")
    }

    /// The reader's files and the Document Hub show a file in Quick Look through `quickLookClosable`, which says
    /// while it is up, so the list's Esc can take it down, and stops saying so once it went.
    func testAFileShownInQuickLookIsOneEscCanTakeDown() throws {
        let window = NSWindow(contentRect: NSRect(x: -4000, y: -4000, width: 300, height: 200), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let preview = PreviewHolder()
        window.contentView = NSHostingView(rootView: PreviewHolder.Shown(holder: preview))
        window.orderFront(nil)
        let base = FileManager.default.temporaryDirectory.appending(path: "ListKeysTests-\(UUID())")
        defer { try? FileManager.default.removeItem(at: base) }
        func settle(until done: () -> Bool) {
            for _ in 0..<60 where !done() { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
        }
        preview.url = try PreviewFiles.write(Data("fictional".utf8), named: "floor-plan.txt", in: base)
        settle { QuickLookShown.isUp }
        XCTAssertTrue(QuickLookShown.close(), "a file shown is one Esc can take down")
        settle { preview.url == nil }
        XCTAssertNil(preview.url, "closing it clears what the view shows")
        XCTAssertFalse(QuickLookShown.close(), "and nothing is up after")

        preview.url = try PreviewFiles.write(Data("fictional".utf8), named: "floor-plan.txt", in: base)
        settle { QuickLookShown.isUp }
        XCTAssertTrue(QuickLookShown.isUp)
        preview.url = nil
        settle { !QuickLookShown.isUp }
        XCTAssertFalse(QuickLookShown.isUp, "a preview closed some other way is no longer up")
    }

    /// Esc with several rows marked and no message open clears the marks and opens none, which would mark it read; j
    /// goes on from the one marked last.
    func testEscWithSeveralChosenOpensNoneAndJGoesOnFromTheLast() async throws {
        let (app, controller) = try await table()
        let table = controller.table
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        // ⌘-clicks on two rows below it, the fourth last.
        table.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: true)
        table.selectRowIndexes(IndexSet(integer: 3), byExtendingSelection: true)
        XCTAssertEqual(app.mailbox.chosenRows.count, 3)
        press("\u{1b}", table, code: 53)
        XCTAssertTrue(table.selectedRowIndexes.isEmpty)
        XCTAssertNil(app.selection.copy, "no message opens")
        press("j", table)
        XCTAssertEqual(app.selection.copy?.key, 5, "and j goes on from the row clicked last, not from the top")
    }

    /// The same for rows marked by ⌘-clicks alone, in any order.
    func testEscAfterCommandClicksGoesOnFromTheLastOne() async throws {
        let (app, controller) = try await table()
        for row in [4, 1, 2] { XCTAssertTrue(controller.commandClick(row: row)) }
        press("\u{1b}", controller.table, code: 53)
        XCTAssertNil(app.selection.copy)
        press("k", controller.table)
        XCTAssertEqual(app.selection.copy?.key, 2, "k goes up from the third row")
    }

    // MARK: Marks

    func testXMarksTheRowOpenAndJAndKMoveOnWithoutLosingTheMarks() async throws {
        let (app, controller) = try await table()
        let table = controller.table, mailbox = app.mailbox
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        XCTAssertFalse(mailbox.marking, "a row clicked is open, not marked")
        press("x", table)
        XCTAssertTrue(mailbox.marking, "x marks the row open, and the bulk bar shows for it")
        XCTAssertEqual(mailbox.marked.map(\.key), [2])
        XCTAssertEqual(app.selection.copy?.key, 2, "the message stays open")
        XCTAssertEqual(table.selectedRowIndexes, IndexSet(integer: 1))

        press("j", table)
        XCTAssertEqual(app.selection.copy?.key, 3, "j opens the next row")
        XCTAssertEqual(mailbox.marked.map(\.key), [2], "and the mark stays")
        press("\u{F701}", table, code: 125, held: [.numericPad, .function])
        XCTAssertEqual(app.selection.copy?.key, 4, "↓ goes on as j does")
        press("x", table)
        XCTAssertEqual(mailbox.marked.map(\.key), [2, 4], "x marks the next one too")
        XCTAssertEqual(table.selectedRowIndexes, IndexSet([1, 3]), "and the table checks both")
        let targets = await mailbox.targets(standing: false)
        XCTAssertEqual(targets.map(\.key), [2, 4], "a verb acts on the marks")

        press("k", table)
        press("k", table)
        XCTAssertEqual(app.selection.copy?.key, 2)
        XCTAssertEqual(mailbox.marked.map(\.key), [2, 4], "k keeps the marks too")
        press("x", table)
        XCTAssertEqual(mailbox.marked.map(\.key), [4], "x on a marked row takes its mark off")
        XCTAssertTrue(mailbox.marking, "and the other stays marked, alone")
        let left = await mailbox.targets(standing: false)
        XCTAssertEqual(left.map(\.key), [4], "a verb acts on the one marked, not the message open")

        press("j", table)
        press("j", table)
        press("x", table)
        XCTAssertFalse(mailbox.marking, "with the last mark gone, no bulk bar")
        XCTAssertEqual(mailbox.chosenRows.map(\.key), [4], "and the row open is chosen alone, as before")
        XCTAssertEqual(table.selectedRowIndexes, IndexSet(integer: 3))
    }

    func testXOnTheOpenRowAgainTakesItsMarkOff() async throws {
        let (app, controller) = try await table()
        let table = controller.table, mailbox = app.mailbox
        table.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: false)
        press("x", table)
        XCTAssertTrue(mailbox.marking)
        press("x", table)
        XCTAssertFalse(mailbox.marking)
        XCTAssertEqual(mailbox.chosenRows.map(\.key), [3])
        XCTAssertEqual(app.selection.copy?.key, 3, "the message stays open throughout")
    }

    func testXWithNothingOpenSaysSo() async throws {
        let (app, controller) = try await table()
        press("x", controller.table)
        XCTAssertFalse(app.mailbox.marking)
        XCTAssertEqual(app.mailbox.toast?.text, "Choose a message first")
    }

    func testEscTakesTheMarksOffAndKeepsTheMessageOpen() async throws {
        let (app, controller) = try await table()
        let table = controller.table, mailbox = app.mailbox
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        press("x", table)
        press("j", table)
        press("x", table)
        press("j", table)
        XCTAssertEqual(mailbox.marked.map(\.key), [1, 2])
        press("\u{1b}", table, code: 53)
        XCTAssertFalse(mailbox.marking, "Esc takes every mark off")
        XCTAssertEqual(app.selection.copy?.key, 3, "and the message open beside them stays open")
        XCTAssertEqual(table.selectedRowIndexes, IndexSet(integer: 2))
    }

    func testFilingTheMarksTakesThemOffAndKeepsTheMessageOpen() async throws {
        let server = Fixture.server(rows: Array(Fixture.inbox.prefix(6)))
        let (app, controller) = try await table(server: server)
        let table = controller.table, mailbox = app.mailbox
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        press("x", table)
        press("j", table)
        press("j", table)
        press("x", table)
        press("j", table)
        press("e", table)
        await until { !mailbox.marking }
        XCTAssertEqual(app.selection.copy?.key, 4, "the message open wasn't among them, and stays")
        XCTAssertEqual(mailbox.chosenRows.map(\.key), [4])
        await until { !server.commands.isEmpty }
        let marked = [Fixture.inbox[0], Fixture.inbox[2]].map { MailCopy($0).alone }
        XCTAssertEqual(server.commands, [.file(verb: .archive, rows: marked)])
    }

    // MARK: The ends of the list

    func testKFromTheInboxsFirstRowGoesToTheBrief() async throws {
        let (app, controller) = try await table(brief: true)
        app.mailbox.chose([try XCTUnwrap(app.list?.row(at: 0))])
        press("k", controller.table)
        XCTAssertEqual(app.place, .desk(.brief), "k reaches the brief, as the up arrow does")
        press("k", controller.table)
        XCTAssertEqual(app.place, .desk(.brief), "nothing is above it, and nothing is said")
        XCTAssertNil(app.mailbox.toast)
        XCTAssertTrue(routes.sent.filter { $0.method == "POST" }.isEmpty, "the brief opens; nothing is written")
    }

    func testJAndKAtTheEndsSaySo() async throws {
        let (app, _) = try await table()
        let mailbox = app.mailbox
        app.place = .folder(account: Fixture.ada, folder: "Archive")
        let list = try XCTUnwrap(app.list)
        await until { list.total > 0 && list.row(at: list.total - 1) != nil }
        let last = try XCTUnwrap(list.row(at: list.total - 1))
        mailbox.chose([last])
        mailbox.move(by: 1)
        XCTAssertEqual(app.selection.copy, MailCopy(last), "the last row stays open")
        XCTAssertEqual(mailbox.toast?.text, "No more messages below", "as n says there's no more unread")
        XCTAssertEqual(mailbox.toast?.refused, true, "with the alert, not the tick")
        mailbox.chose([try XCTUnwrap(list.row(at: 0))])
        mailbox.move(by: -1)
        XCTAssertEqual(mailbox.toast?.text, "No more messages above", "outside the Inbox no brief is above")
    }

    // MARK: Moving on

    /// A server whose lists hold `listed`, read past `gate`, and whose commands take the rows they name out of it, as
    /// the real one files them.
    private func shrinking(_ listed: Locked<[MessageRow]>, gate: Gate = Gate(shut: false)) -> FakeCore {
        let server = Fixture.server()
        server.lists { _ in
            await gate.passes()
            return FakeCore.Listed(listed.value)
        }
        server.runs { command in
            listed.change { rows in rows.removeAll { row in command.rows.contains { $0.names(row) } } }
            return FakeCore.wentWell(command)
        }
        return server
    }

    /// A verb that moves on, run as the window runs it: the next row is chosen, the window draws that choice in the
    /// table (SwiftUI's `updateNSView` calls `follow`) while the list read again is still on its way, and then it
    /// comes, with the row that left gone.
    private func movesOn(_ app: MailApp, _ controller: MailboxTableController, gate: Gate,
                         _ verb: () async -> Void) async throws {
        let list = try XCTUnwrap(app.list)
        let total = list.total, open = app.selection.copy
        gate.shut()
        await verb()
        await until { app.selection.copy != open }
        controller.follow(app.mailbox.marks)
        gate.open()
        await until { list.leaving.isEmpty }
        XCTAssertEqual(list.total, total - 1)
    }

    /// e or # on the row just before a conversation, the list's last row, opens the conversation, chosen in its row
    /// as a click chooses it, as the list read again moves it up; the next key files it whole, and with nothing left
    /// the pane empties. The table once let AppKit drop the conversation's row as the list shrank under it, and told
    /// the mailbox that nothing was chosen: the pane emptied and the next e had nothing to file.
    func testFilingTheRowBeforeAConversationOpensTheConversationAndTheNextKeyFilesIt() async throws {
        for (typed, code, filing) in [("e", UInt16(14), FilingVerb.archive), ("#", 20, .trash)] {
            let rows = [Fixture.row(1, needs: true, from: "Ada Lovelace"),
                        Fixture.row(2, count: 3, needs: true, from: "Lin Mori")]
            let gate = Gate(shut: false)
            let server = shrinking(Locked(rows), gate: gate)
            let (app, controller) = try await table(server: server)
            let list = try XCTUnwrap(app.list)
            XCTAssertEqual(list.total, 2)
            XCTAssertTrue(app.mailbox.standsForAll(try XCTUnwrap(list.row(at: 1))))
            let table = controller.table
            table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
            XCTAssertEqual(app.selection.copy?.key, 1)

            try await movesOn(app, controller, gate: gate) { press(typed, table, code: code) }
            XCTAssertEqual(app.selection.copy?.key, 2, "\(typed): the conversation opens")
            XCTAssertEqual(app.mailbox.chosenRows.map(\.key), [2], "\(typed): chosen as a click chooses it")
            XCTAssertEqual(table.selectedRowIndexes, IndexSet(integer: 0), "\(typed): its row, moved up")

            press(typed, table, code: code)
            await until { server.commands.count == 2 }
            await until { list.total == 0 }
            XCTAssertEqual(server.commands, [.file(verb: filing, rows: [MailCopy(rows[0]).alone]),
                                             .file(verb: filing, rows: [MailCopy(rows[1]).whole("t2")])],
                           "\(typed): the conversation goes whole")
            XCTAssertNil(app.selection.copy, "\(typed): nothing is left to open")
            XCTAssertTrue(app.mailbox.chosenRows.isEmpty)
        }
    }

    /// Mail that comes in the conversation open makes its row another message's, at the list's top: that row is the one
    /// chosen, the window goes by its message, and j goes on from it. A message open alone is left as it is, so filing
    /// it files what was read.
    func testTheConversationOpenStaysChosenAsMailComesInIt() async throws {
        let listed = Locked([Fixture.row(1, from: "Ada Lovelace"),
                             Fixture.row(2, count: 3, thread: "t2", from: "Lin Mori")])
        let (app, controller) = try await table(server: shrinking(listed))
        let list = try XCTUnwrap(app.list)
        let table = controller.table
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        XCTAssertEqual(app.selection.copy?.key, 2)
        listed.take(2)
        listed.put(Fixture.row(9, unread: true, count: 4, thread: "t2", from: "Lin Mori"))
        list.refresh()
        await until { list.row(at: 0)?.key == 9 }
        XCTAssertEqual(app.selection.copy?.key, 9)
        XCTAssertEqual(app.mailbox.chosenRows.map(\.key), [9])
        XCTAssertEqual(table.selectedRowIndexes, IndexSet(integer: 0))
        press("j", table)
        XCTAssertEqual(app.selection.copy?.key, 1)

        listed.take(1)
        listed.put(Fixture.row(8, unread: true, count: 2, thread: "t1", from: "Ada Lovelace"))
        list.refresh()
        await until { list.row(at: 0)?.key == 8 }
        XCTAssertEqual(app.selection.copy?.key, 1, "a message read alone is still the one open")
    }

    /// The conversation the reader shows is read again as the event stream says mail changed, and after a verb.
    func testTheConversationOpenIsReadAgainAsMailChanges() async throws {
        let (app, _) = try await table()
        let conversations = FakeRoutes()
        let conversation = ConversationModel(calls: conversations, account: Fixture.work, id: "t2", profile: { nil })
        app.mailbox.shows(conversation)
        let other = FakeRoutes()
        let beside = ConversationModel(calls: other, account: Fixture.work, id: "t2", profile: { nil })
        app.mailbox.shows(beside)       // a second mail window's
        app.heard(CoreEvent(id: "1", name: "new-mail", data: #"{"account": "work@example.test", "folder": "INBOX"}"#))
        await until { conversations.calls(to: API.Get.Thread.path).count == 1 }
        app.heard(CoreEvent(id: "2", name: "summarized", data: "{}"))
        app.mailbox.readAgain()
        await until { conversations.calls(to: API.Get.Thread.path).count == 2 }
        await until { other.calls(to: API.Get.Thread.path).count == 2 }
        withExtendedLifetime((conversation, beside)) {}
    }

    /// A snooze whose time was still being chosen as mail came in the conversation open is the conversation's, and it
    /// leaves by the row it has now.
    func testWhatWasAskedOfTheConversationOpenIsAskedOfItAsItGoesByNow() async throws {
        let listed = Locked([Fixture.row(1, from: "Ada Lovelace"),
                             Fixture.row(2, count: 3, thread: "t2", from: "Lin Mori")])
        let (app, controller) = try await table(server: shrinking(listed))
        let list = try XCTUnwrap(app.list)
        controller.table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        let asked = try XCTUnwrap(app.selection.copy)
        let now = Fixture.row(9, count: 1, thread: "t2", from: "Lin Mori")
        listed.take(2)
        listed.put(now)
        list.refresh()
        await until { app.selection.copy?.key == 9 }
        XCTAssertEqual(app.mailbox.attended(asked), MailCopy(now).whole("t2"),
                       "whole, though its row holds one of it now")
        _ = app.mailbox.depart([asked])
        XCTAssertNil(list.position { $0.key == 9 }, "its row leaves at the click")
        XCTAssertEqual(app.selection.copy?.key, 1, "and the pane moves on")
        XCTAssertEqual(app.mailbox.goesBy(asked), asked, "another message open, it names itself again")
    }

    /// A conversation read as one stays so when the rest of it is filed elsewhere and its row is left with one message,
    /// and a tab is told the conversation by it still. A message opened alone is no conversation.
    func testAConversationLeftWithOneMessageInItsRowIsReadAsOneStill() async throws {
        let (app, controller) = try await table(server: Fixture.server(rows: [
            Fixture.row(1, from: "Ada Lovelace"), Fixture.row(2, count: 1, thread: "t2", from: "Lin Mori"),
        ]))
        controller.table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        let open = try XCTUnwrap(app.selection.copy)
        XCTAssertEqual(app.mailbox.attended(open), open.alone)
        XCTAssertEqual(app.list?.openName?(open), open.alone)
        app.mailbox.readsWhole(open)             // the reader has it open as its conversation
        XCTAssertEqual(app.mailbox.attended(open), open.whole("t2"))
        XCTAssertEqual(app.list?.openName?(open), open.whole("t2"))
        press("k", controller.table)
        XCTAssertNil(app.mailbox.openConversation, "another message open, it isn't")
    }

    /// A conversation opened beside rows marked is followed as one chosen is, and the marks stay.
    func testAConversationOpenBesideMarksIsFollowedAsMailComesInIt() async throws {
        let listed = Locked([Fixture.row(1, from: "Ada Lovelace"), Fixture.row(3, from: "Grace Hopper"),
                             Fixture.row(2, count: 3, thread: "t2", from: "Lin Mori")])
        let (app, controller) = try await table(server: shrinking(listed))
        let list = try XCTUnwrap(app.list)
        let rows = (0..<3).compactMap { list.row(at: $0) }
        app.mailbox.chose([rows[0], rows[1]])
        app.mailbox.openBeside(rows[2])
        listed.take(2)
        listed.put(Fixture.row(9, unread: true, count: 4, thread: "t2", from: "Lin Mori"))
        list.refresh()
        await until { app.selection.copy?.key == 9 }
        XCTAssertEqual(app.mailbox.chosenRows.map(\.key), [1, 3], "the marks stay")
        let open = try XCTUnwrap(app.selection.copy)
        XCTAssertEqual(app.mailbox.heldRow(of: open)?.count, 4)
        withExtendedLifetime(controller) {}
    }

    /// A conversation marked stays marked as mail comes in it, by the row it has now, and a verb takes it whole: so is a
    /// message alone, which the mail makes a conversation, and the reader goes on from it with its row.
    func testAConversationMarkedStaysMarkedAsMailComesInItAndIsFiledWhole() async throws {
        let listed = Locked([Fixture.row(1, thread: "t1", from: "Ada Lovelace"), Fixture.row(3, from: "Grace Hopper"),
                             Fixture.row(2, count: 3, thread: "t2", from: "Lin Mori")])
        let server = shrinking(listed)
        let (app, controller) = try await table(server: server)
        let list = try XCTUnwrap(app.list)
        let rows = (0..<3).compactMap { list.row(at: $0) }
        app.mailbox.chose([rows[0]])                    // read, and marked where it is open
        app.mailbox.markOpen()
        app.mailbox.toggleMark(rows[2])
        let asked = app.mailbox.marked
        let grown: [(MessageKey, MessageRow)] = [
            (2, Fixture.row(9, unread: true, count: 4, thread: "t2", from: "Lin Mori")),
            (1, Fixture.row(8, unread: true, count: 2, thread: "t1", from: "Ada Lovelace")),
        ]
        for (gone, came) in grown {
            listed.take(gone)
            listed.put(came)
        }
        list.refresh()
        await until { list.row(at: 0)?.key == 8 }
        XCTAssertEqual(app.mailbox.chosenRows.map(\.key), [8, 9])
        XCTAssertEqual(controller.table.selectedRowIndexes, IndexSet([0, 1]), "each checked where it stands")
        XCTAssertEqual(app.selection.copy?.key, 1, "a message read alone is still the one open")
        let whole = app.mailbox.chosenRows.map { MailCopy($0).whole($0.thread) }
        let about = await app.mailbox.about(asked)
        XCTAssertEqual(about.names, whole, "what was asked before the mail came is asked of them still")

        app.mailbox.markOpen()
        XCTAssertEqual(app.mailbox.marked.map(\.key), [9], "x takes the mark off the row of the message open")
        app.mailbox.markOpen()
        press("e", controller.table, code: 14)
        await until { !server.commands.isEmpty }
        XCTAssertEqual(server.commands, [.file(verb: .archive, rows: whole)])
        XCTAssertEqual(app.selection.copy?.key, 3, "the reader goes on from the message that left with its row")
    }

    /// A list of messages holds one row a message: another message of the conversation open is a row of its own there,
    /// and the one open has only left it.
    func testAListOfMessagesIsNotFollowedToAnotherOfTheConversationsMessages() async throws {
        let listed = Locked([Fixture.row(1, from: "Ada Lovelace"), Fixture.row(2, thread: "t2", from: "Lin Mori")])
        let server = shrinking(listed)
        server.on("GET", API.Get.Preferences.path, Fixture.preferences(conversations: false))
        let (app, controller) = try await table(server: server)
        XCTAssertFalse(app.mailbox.grouped)
        let list = try XCTUnwrap(app.list)
        controller.table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        app.mailbox.readsWhole(app.selection.copy)
        listed.take(2)
        listed.put(Fixture.row(9, thread: "t2", from: "Lin Mori"))
        list.refresh()
        await until { list.row(at: 0)?.key == 9 }
        XCTAssertEqual(app.selection.copy?.key, 2)
        XCTAssertEqual(app.mailbox.chosenRows.map(\.key), [2])
    }

    /// A message open in a window of its own leaves with its conversation, which the mail window has gone on with by
    /// another of its messages since.
    func testAWindowOfItsOwnClosesAsItsConversationIsFiledByAnotherOfItsMessages() async throws {
        let listed = Locked([Fixture.row(1, from: "Ada Lovelace"),
                             Fixture.row(2, count: 3, thread: "t2", from: "Lin Mori")])
        let (app, controller) = try await table(server: shrinking(listed))
        let list = try XCTUnwrap(app.list)
        controller.table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        let own = try XCTUnwrap(app.selection.copy)
        let window = MessageWindowVerbs(copy: own, mailbox: app.mailbox, reader: ReaderModel(), calls: nil)
        app.mailbox.opened(window: window)
        listed.take(2)
        listed.put(Fixture.row(9, unread: true, count: 4, thread: "t2", from: "Lin Mori"))
        list.refresh()
        await until { app.selection.copy?.key == 9 }
        let gone = app.mailbox.depart([try XCTUnwrap(app.selection.copy)])
        XCTAssertEqual(gone.windows, [own], "its Undo opens the window again")
        XCTAssertTrue(window.left)
        XCTAssertEqual(app.selection.copy?.key, 1)
    }

    /// Going to a list that holds another message of the conversation open doesn't go on with that one: what is open
    /// closes there, as any message the list doesn't hold.
    func testAListGoneToDoesntTakeUpTheConversationOpenByAnotherOfItsMessages() async throws {
        let inbox = [Fixture.row(1, from: "Ada Lovelace"), Fixture.row(2, count: 3, thread: "t2", from: "Lin Mori")]
        let sent = [Fixture.row(7, folder: "Sent", count: 2, thread: "t2", from: "Lin Mori")]
        let server = Fixture.server(rows: inbox)
        server.lists { list in
            if case .folder(_, "Sent", _, _) = list { FakeCore.Listed(sent) } else { FakeCore.Listed(inbox) }
        }
        let (app, controller) = try await table(server: server)
        controller.table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        XCTAssertEqual(app.selection.copy?.key, 2)
        app.place = .folder(account: Fixture.ada, folder: "Sent")
        let list = try XCTUnwrap(app.list)
        let other = MailboxTableController(list: list, mailbox: app.mailbox, look: controller.look, sections: true)
        await until { list.total == 1 && app.selection.copy == nil }
        XCTAssertTrue(app.mailbox.chosenRows.isEmpty)
        withExtendedLifetime(other) {}
    }

    /// Moved, or snoozed, from the row just before a conversation at the list's end, or from the conversation just
    /// before a last row, the next row opens, chosen in its row, as filing moves on.
    func testMovingAndSnoozingMoveOnToTheNextRowWhereverTheConversationStands() async throws {
        let orders: [[MessageRow]] = [
            [Fixture.row(1, from: "Ada Lovelace"), Fixture.row(2, count: 3, from: "Lin Mori")],
            [Fixture.row(2, count: 3, from: "Lin Mori"), Fixture.row(1, from: "Ada Lovelace")],
        ]
        for rows in orders {
            for verb in ["move", "snooze"] {
                let listed = Locked(rows), gate = Gate(shut: false)
                let (app, controller) = try await table(server: shrinking(listed, gate: gate))
                controller.table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
                let first = MailCopy(rows[0]), next = MailCopy(rows[1])
                XCTAssertEqual(app.selection.copy, first)
                try await movesOn(app, controller, gate: gate) {
                    if verb == "move" {
                        let moved = await app.mailbox.moveNow(to: "Receipts", label: "Receipts")
                        XCTAssertTrue(moved)
                    } else {
                        // As a snooze runs it (`AttentionModel.leaving`): gone at the click, settled once the
                        // server has taken it, and the list read again.
                        let then = app.mailbox.leaving([first])
                        listed.take(rows[0].key)
                        then(.took(undoGroup: "command:1"))
                        app.mailbox.readAgain()
                    }
                }
                XCTAssertEqual(app.selection.copy, next, "\(verb) from \(first.key): the next row opens")
                XCTAssertEqual(app.mailbox.marked, [next])
                XCTAssertEqual(controller.table.selectedRowIndexes, IndexSet(integer: 0))
            }
        }
    }

    // MARK: Two windows

    /// Every mail window draws the process's one list in a table of its own. With a second window closed, the table
    /// left still hears the list: a message that woke shows at its top, and one filed elsewhere goes, with no other
    /// folder chosen and the Inbox again. The list once told only the last table to open, and not one of the others
    /// once that one closed. Closed in the other order, the second hears it too.
    func testATableStillOpenHearsTheListOnceAnotherWindowsTableCloses() async throws {
        for closesSecond in [true, false] {
            let listed = Locked(Array(Fixture.inbox.prefix(6)))
            let (app, first) = try await table(server: shrinking(listed))
            let list = try XCTUnwrap(app.list)
            let second = MailboxTableController(list: list, mailbox: app.mailbox, look: first.look, sections: true)
            second.scrollView.frame = NSRect(x: 0, y: 0, width: 420, height: 800)
            second.table.reloadData()
            XCTAssertEqual(first.table.numberOfRows, 6)
            XCTAssertEqual(second.table.numberOfRows, 6)
            let (closes, stays) = closesSecond ? (second, first) : (first, second)
            closes.stop()

            listed.put(Fixture.row(90, unread: true, from: "Lin Mori", subject: "Woke"))
            list.refresh()
            await until { list.total == 7 }
            XCTAssertEqual(stays.table.numberOfRows, 7, "the message that woke shows in the window left")
            let top = try XCTUnwrap(stays.table.view(atColumn: 0, row: 0, makeIfNecessary: true) as? MailRowCell)
            XCTAssertEqual(top.row?.key, 90, "at the top")
            XCTAssertEqual(closes.table.numberOfRows, 6, "the closed window's table is told nothing")

            listed.take(3)
            list.refresh()
            await until { list.total == 6 }
            XCTAssertEqual(stays.table.numberOfRows, 6, "a message gone goes from the window left")
            first.stop()
            second.stop()
        }
    }

    // MARK: A row's clock

    func testARowsClockIsWhereItsSnoozeChooserHangs() async throws {
        let (app, controller) = try await table()
        let window = window()
        window.contentView?.addSubview(controller.scrollView)
        let anchors = MeadowAnchors()
        controller.anchors = anchors
        var asked: [MailCopy] = []
        app.mailbox.snoozes = { rows in asked += rows.map(MailCopy.init) }
        let table = controller.table
        let cell = try XCTUnwrap(table.view(atColumn: 0, row: 2, makeIfNecessary: true) as? MailRowCell)
        let clock = try XCTUnwrap(cell.frame(of: .snooze))
        controller.press(.act(.snooze), row: 2)
        XCTAssertEqual(asked.map(\.key), [3])
        let hung = try XCTUnwrap(anchors.frames[MailboxTableController.rowSnooze], "the row's clock, not the pane's")
        // In the window, its top left first, as SwiftUI's global space has it.
        let inWindow = cell.convert(clock, to: nil)
        XCTAssertEqual(hung.minX, inWindow.minX, accuracy: 0.5)
        XCTAssertEqual(hung.minY, window.contentView!.bounds.height - inWindow.maxY, accuracy: 0.5)
        XCTAssertEqual(hung.size, clock.size)
        window.contentView = nil
    }

    /// h hangs its chooser where a click on what it snoozes would: under the pane's Snooze for the message in the
    /// pane, under the first marked row's clock for the marks, and under the pane's Snooze where no row is on screen.
    func testHHangsItsChooserUnderThePanesSnoozeOrTheMarkedRowsClock() async throws {
        let (app, controller) = try await table()
        let window = window()
        window.contentView?.addSubview(controller.scrollView)
        let anchors = MeadowAnchors()
        controller.anchors = anchors
        let pane = CGRect(x: 600, y: 20, width: 80, height: 30)
        anchors.remember("snooze", at: pane)
        let list = try XCTUnwrap(app.list)
        let open = MailCopy(try XCTUnwrap(list.row(at: 1)))
        XCTAssertEqual(anchors.snooze(for: [open], open: open), pane, "the message in the pane: the pane's Snooze")
        let marks = [MailCopy(try XCTUnwrap(list.row(at: 2))), MailCopy(try XCTUnwrap(list.row(at: 4)))]
        _ = controller.table.view(atColumn: 0, row: 2, makeIfNecessary: true)
        let clock = try XCTUnwrap(controller.clockFrame(row: 2))
        XCTAssertEqual(anchors.snooze(for: marks, open: open), clock, "the marks: the first one's clock")
        XCTAssertEqual(anchors.snooze(for: marks, open: nil), clock)
        let away = MailCopy(key: 90, folder: "INBOX", uid: 90, account: Fixture.ada)
        XCTAssertEqual(anchors.snooze(for: [away], open: nil), pane, "no row on screen: the pane's Snooze")
        anchors.forget("snooze")
        XCTAssertNil(anchors.snooze(for: [away], open: nil), "nothing on screen: the middle of the window")

        // A view that goes forgets only where it said a name stands, not where the view that came after it said.
        let (gone, came) = (UUID(), UUID())
        anchors.remember("snooze", at: pane, by: gone)
        anchors.remember("snooze", at: pane.offsetBy(dx: -40, dy: 0), by: came)
        anchors.forget("snooze", by: gone)
        XCTAssertEqual(anchors.frames["snooze"], pane.offsetBy(dx: -40, dy: 0))
        anchors.forget("snooze", by: came)
        XCTAssertNil(anchors.frames["snooze"])
        window.contentView = nil
    }
}

/// A message's own window: it has the keyboard as it opens, and Space, the arrows, Page Up and Down, Home and End
/// scroll its message.
@MainActor
final class MessageWindowKeysTests: XCTestCase {
    private final class Flipped: NSView {
        override var isFlipped: Bool { true }
    }

    private func key(_ typed: String, code: UInt16 = 0, held: NSEvent.ModifierFlags = []) -> NSEvent {
        NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: held, timestamp: 0, windowNumber: 0,
                         context: nil, characters: typed, charactersIgnoringModifiers: typed, isARepeat: false,
                         keyCode: code)!
    }

    private func function(_ key: Int) -> String {
        String(Character(UnicodeScalar(UInt32(key))!))
    }

    /// Tab goes on from what keeps the keyboard in a message's window, and never stops there: nothing would show it.
    func testTabNeverStopsAtWhatKeepsTheKeyboardInAMessagesWindow() throws {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let content = try XCTUnwrap(window.contentView)
        let keys = MessageWindowKeys.Keys(frame: content.bounds)
        content.addSubview(keys)
        let fields = [250, 40].map { NSTextField(frame: NSRect(x: 20, y: $0, width: 200, height: 22)) }
        fields.forEach(content.addSubview)
        window.recalculateKeyViewLoop()
        keys.takeIfNowhere()
        XCTAssertTrue(window.firstResponder === keys)
        for stop in [fields[0], fields[1], fields[0]] {
            try RealKeys.press("\t", 48, in: window)
            XCTAssertTrue(DialogFocus.owner(of: window.firstResponder) === stop)
        }
        window.contentView = nil
    }

    func testAMessagesWindowScrollsItsMessageByTheKeyboard() throws {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        let document = Flipped(frame: NSRect(x: 0, y: 0, width: 400, height: 2000))
        document.addSubview(FrameWebView(frame: document.bounds, configuration: WKWebViewConfiguration()))
        scroll.documentView = document
        window.contentView?.addSubview(scroll)
        let keys = MessageWindowKeys.Keys(frame: .zero)
        window.contentView?.addSubview(keys)
        XCTAssertTrue(window.initialFirstResponder === keys, "the message, as the window opens")
        keys.takeIfNowhere()
        XCTAssertTrue(window.firstResponder === keys)
        var top: CGFloat { scroll.contentView.bounds.minY }

        keys.keyDown(with: key(" ", code: 49))
        XCTAssertEqual(top, 260, "Space pages down")
        keys.keyDown(with: key(" ", code: 49, held: .shift))
        XCTAssertEqual(top, 0, "⇧Space back up")
        keys.keyDown(with: key(function(NSDownArrowFunctionKey), code: 125, held: [.function, .numericPad]))
        XCTAssertEqual(top, ReaderPage.line, "an arrow, a line")
        keys.keyDown(with: key(function(NSEndFunctionKey), code: 119, held: .function))
        XCTAssertEqual(top, 2000 - 300, "End, the foot")
        keys.keyDown(with: key(function(NSPageUpFunctionKey), code: 116, held: .function))
        XCTAssertEqual(top, 1700 - 260)
        keys.keyDown(with: key(function(NSHomeFunctionKey), code: 115, held: .function))
        XCTAssertEqual(top, 0, "Home, the top")

        XCTAssertFalse(ReaderPage.scrolls(key("r", code: 15), in: window), "r goes on, to the Message menu")
        XCTAssertFalse(ReaderPage.scrolls(key(function(NSDownArrowFunctionKey), code: 125, held: .command), in: window))

        // A field takes the keyboard (Find in Message's); the message takes it back once the field lets it go.
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        window.contentView?.addSubview(field)
        XCTAssertTrue(window.makeFirstResponder(field))
        keys.takeIfNowhere()
        XCTAssertFalse(window.firstResponder === keys)
        field.removeFromSuperview()
        keys.takeIfNowhere()
        XCTAssertTrue(window.firstResponder === keys)
        window.contentView = nil
    }
}

private extension Locked<[MessageRow]> {
    /// The row of the message `key` gone from the list.
    func take(_ key: MessageKey) { change { $0.removeAll { $0.key == key } } }

    /// A row come to the list's top, as new mail does, or a snoozed message as it wakes.
    func put(_ row: MessageRow) { change { $0.insert(row, at: 0) } }
}

/// A file shown in Quick Look while `url` is set, as the reader's files and the Document Hub show one.
@MainActor
@Observable
private final class PreviewHolder {
    var url: URL?

    struct Shown: View {
        @Bindable var holder: PreviewHolder

        var body: some View {
            // Read here, as a view's own `@State` is: a change draws the view again.
            let _ = holder.url
            Color.clear.quickLookClosable($holder.url)
        }
    }
}
