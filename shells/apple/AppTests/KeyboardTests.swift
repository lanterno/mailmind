import AppKit
import Carbon.HIToolbox
import XCTest
@testable import MailMind

/// Where the keyboard is, and where a key goes, in the real app with its mail window key: as it opens, after Settings
/// and the palette come and go, and under Arabic, where the Edit menu AppKit adds would take e and d.
@MainActor
final class KeyboardTests: HostedCase {
    func testTheKeyboardIsInTheListAsTheAppOpens() throws {
        XCTAssertTrue(NSApp.isActive)
        XCTAssertTrue(window.isKeyWindow)
        XCTAssertNil(keyboardIsSomewhere(window))
        XCTAssertTrue(window.firstResponder === table, "the list has it, as Mail's does: \(String(describing: window.firstResponder))")
    }

    /// Settings opened with ⌘, and closed with ⌘W hands the keyboard back to the mail window, key again.
    func testTheKeyboardComesBackAfterSettings() async throws {
        try RealKeys.press(UInt16(kVK_ANSI_Comma), held: .command, layout: .us, in: window)
        XCTAssertEqual(RealKeys.route, .app)
        try await until("Settings key") { NSApp.keyWindow != nil && NSApp.keyWindow !== self.window }
        let settings = try XCTUnwrap(NSApp.keyWindow)
        try await settle()
        let seen = "key: \(Self.describe(settings)); windows: \(NSApp.windows.filter(\.isVisible).map(Self.describe))"
        XCTAssertTrue(try menuItem(["File", "Close"]).enabled, "File › Close, for Settings: \(seen)")
        try RealKeys.press(UInt16(kVK_ANSI_W), held: .command, layout: .us, in: settings)
        XCTAssertEqual(RealKeys.route, .app)
        do {
            try await until("Settings closed") { !settings.isVisible }
        } catch {
            throw KitError("\(error): \(seen); key now \(NSApp.keyWindow.map(Self.describe) ?? "none")")
        }
        try await until("the mail window key again") { self.window.isKeyWindow }
        try await until("the keyboard somewhere in it") { keyboardIsSomewhere(self.window) == nil }
    }

    /// The guide, a sheet on the mail window opened from Help › Show Me Around and skipped with Esc, hands the keyboard
    /// back to the window, key again.
    func testTheKeyboardComesBackAfterTheGuidesSheet() async throws {
        try chooseMenuItem(["Help", "Show Me Around"])
        try await until("the guide's sheet key") { NSApp.keyWindow?.sheetParent === self.window }
        try RealKeys.press(UInt16(kVK_Escape), layout: .us, in: try XCTUnwrap(NSApp.keyWindow))
        XCTAssertEqual(RealKeys.route, .app)
        try await until("the guide gone") { !AppStatus.shared.guiding && self.window.attachedSheet == nil }
        try await until("the mail window key again") { self.window.isKeyWindow }
        try await until("the keyboard somewhere in it") { keyboardIsSomewhere(self.window) == nil }
    }

    /// The keys' legend, opened by its SwiftUI button in the top bar and closed with Esc, leaves the keyboard in the
    /// window, and the list's keys working.
    func testTheKeyboardComesBackAfterTheLegend() async throws {
        Find.assistive(true)
        defer { Find.assistive(false) }
        try await settle()
        try RealMouse.click(try Find.role(.button, "Keyboard shortcuts", in: window), in: window)
        try await until("the legend up") { AppStatus.shared.showingKeys }
        try await settle()
        try RealKeys.press(UInt16(kVK_Escape), layout: .us, in: window)
        try await until("the legend gone") { !AppStatus.shared.showingKeys }
        try await until("the keyboard somewhere in the window") { keyboardIsSomewhere(self.window) == nil }
        XCTAssertTrue(window.isKeyWindow)
    }

    /// New Folder… in Move To asks its name with the keyboard in the name's field, though the dialog it takes the place
    /// of had it until it faded.
    func testANewFoldersNameIsTypedAtOnceAfterMoveTo() async throws {
        try await clickFirstRow()
        try RealKeys.press(UInt16(kVK_ANSI_M), layout: .us, in: window)
        try await until("Move To up, its field ready") {
            self.mailbox.moving != nil && (self.window.firstResponder as? NSTextView)?.isFieldEditor == true
        }
        let ask = try XCTUnwrap(mailbox.moving)
        // As its New Folder… does.
        (mailbox.moving, mailbox.folderAsk) = (nil, .create(ask, name: ""))
        try await settle()
        try RealKeys.press(UInt16(kVK_ANSI_Q), layout: .us, in: window)
        try await until("the name typed") {
            (DialogFocus.owner(of: self.window.firstResponder) as? NSTextField)?.stringValue == "q"
        }
        try RealKeys.press(UInt16(kVK_Escape), layout: .us, in: window)
        try await until("the dialog gone") { self.mailbox.folderAsk == nil }
        try await until("the keyboard in the list") { self.window.firstResponder === self.table }
    }

    /// In a lane, which shows no list, the single keys still work after the click in the rail that opened it, and with
    /// the keyboard nowhere else: j opens its first message, and / goes to the search field.
    func testTheSingleKeysWorkInALane() async throws {
        let lane = try XCTUnwrap(mailbox.views.first { MailLane(view: $0.id) == .papertrail }, "no Paper trail")
        Find.assistive(true)
        defer {
            Find.assistive(false)
            app.place = .allInboxes
        }
        try await settle()
        // In a window as narrow as the runner's screen gives it, the rail is a drawer, behind the top bar's button.
        if (try? Find.role(.button, lane.name, in: window)) == nil {
            try RealMouse.click(try Find.role(.button, "Mailboxes", in: window), in: window)
            try await settle()
        }
        try RealMouse.click(try Find.role(.button, lane.name, in: window), in: window)
        try await until("the lane's mail") { self.mailbox.lane?.hits.isEmpty == false }
        try await until("no list shown") { ListTable.find(in: self.window.contentView) == nil }
        try await settle()
        for nowhere in [false, true] {
            if nowhere { window.makeFirstResponder(nil) }
            app.open(nil)
            try await settle()
            XCTAssertFalse(window.firstResponder === window, "a key would go to the menus first")
            try RealKeys.press(UInt16(kVK_ANSI_J), layout: .us, in: window)
            XCTAssertEqual(RealKeys.route, .app)
            do {
                try await until("a message open") { self.app.selection.copy != nil }
            } catch {
                throw KitError("\(error), nowhere: \(nowhere); the keyboard: \(chain())")
            }
        }
        try RealKeys.press(UInt16(kVK_ANSI_Slash), layout: .us, in: window)
        try await until("the search field typed in") { TypingWatch.types(self.window.firstResponder) }
        window.makeFirstResponder(nil)
    }

    /// Two messages archived, the second from a window of its own, come back with ⌘Z pressed twice: the first ⌘Z opens
    /// that window again, in front, and the second is asked there, through the menu bar.
    func testCommandZTwiceBringsBothMessagesBackThroughAWindowOfItsOwn() async throws {
        let list = try XCTUnwrap(app.list)
        let (listed, own) = (try XCTUnwrap(list.row(at: 0)), try XCTUnwrap(list.row(at: 1)))
        func shown(_ row: MessageRow) -> Bool { app.list?.position(where: { $0.key == row.key }) != nil }
        await mailbox.fileNow(.archive, rows: [listed])
        try await until("the first gone") { !shown(listed) }
        let opens = try XCTUnwrap(mailbox.opensWindow)
        var asked: [MailCopy] = []
        mailbox.opensWindow = {
            asked.append($0)
            opens($0)
        }
        defer { mailbox.opensWindow = opens }
        opens(MailCopy(own))
        try await until("the other in a window of its own") { Self.messageWindow()?.shows.acting == true }
        let opened = try XCTUnwrap(Self.messageWindow()).window
        defer { Self.messageWindow()?.window.performClose(nil) }
        try await settle()
        try RealKeys.press(UInt16(kVK_ANSI_E), layout: .us, in: opened)
        try await until("its window closed") { !opened.isVisible }
        try await until("the other gone, with Undo") { !shown(own) && self.mailbox.toast?.undo != nil }
        try await frontAndKey()

        // What there was to undo, and what the window said, from ⌘Z on: a toast is gone long before a wait gives up.
        // It ends by itself, as XCTest would name a cancelled sleep in place of what failed.
        let heard = Heard()
        func stands() -> String {
            let offered = mailbox.offered.map { $0.undo.group + ($0.manager === window.undoManager ? "" : " elsewhere") }
            return "said \(mailbox.toast?.text ?? "nothing"), answering \(mailbox.isAnswering), offered \(offered),"
                + " windows asked for \(asked.count), back \(shown(own)), the first \(shown(listed))"
        }
        Task {
            while !heard.enough {
                let now = stands()
                if heard.said.last != now { heard.said.append(now) }
                try? await Task.sleep(for: .milliseconds(20))
            }
        }
        defer { heard.enough = true }
        do {
            try commandZ(in: window)
            try await until("its window in front again") { Self.messageWindow()?.shows.acting == true }
            try await until("its message back in the list") { shown(own) }
            try await settle()
            let again = try XCTUnwrap(Self.messageWindow()).window
            try commandZ(in: again)
            try await until("the first back too") { shown(listed) }
        } catch {
            let item = NSApp.mainMenu?.item(withTitle: "Edit")?.submenu?.items.first
            let does = item?.action.map(NSStringFromSelector) ?? "nothing"
            throw KitError("\(error); Edit's first item: \(item?.title ?? "none"), which does \(does);"
                + " from ⌘Z on: \(heard.said.joined(separator: " → ")); \(Self.whereFocusIs(window))")
        }
    }

    /// How things stood, each time they changed, until that is enough.
    @MainActor private final class Heard {
        var said: [String] = []
        var enough = false
    }

    /// ⌘Z as the window server hands it over: the menu bar matches one with no keyboard behind it as ⇧⌘Z, Redo.
    private func commandZ(in window: NSWindow) throws {
        try RealKeys.press(try RealKeys.event(CGKeyCode(kVK_ANSI_Z), .maskCommand), in: window)
        XCTAssertEqual(RealKeys.route, .app)
    }

    /// The message's own window that is key, and what it shows.
    private static func messageWindow() -> (window: NSWindow, shows: MessageWindowVerbs)? {
        guard let window = NSApp.keyWindow, let shows = KeyWindow.shared.message else { return nil }
        return (window, shows)
    }

    /// What a key goes through from the window's first responder on, for a failure to say.
    private func chain() -> String {
        guard let first = window.firstResponder else { return "none" }
        return sequence(first: first, next: { $0.nextResponder }).prefix(40)
            .map { String(describing: type(of: $0)) }.joined(separator: " → ")
    }

    /// Under Arabic, e and d in the list archive and delete, as the list's single keys, and never reach Edit's Emoji &
    /// Symbols and Start Dictation, the real items AppKit adds to the Edit menu, which a menu matches on e and d alone.
    func testUnderArabicEAndDReachTheListAndNotTheEditMenu() async throws {
        let close = try readUnderArabic()
        defer { close() }
        let edit = try XCTUnwrap(NSApp.mainMenu?.item(withTitle: "Edit")?.submenu, "no Edit menu")
        let dictation = try XCTUnwrap(edit.items.first { $0.action == NSSelectorFromString("startDictation:") },
                                      "no Start Dictation in Edit: \(edit.items.map(\.title))")
        let emoji = try XCTUnwrap(
            edit.items.first { $0.action == #selector(NSApplication.orderFrontCharacterPalette(_:)) },
            "no Emoji & Symbols in Edit: \(edit.items.map(\.title))")
        // What they would do is said to `taken`, so a key that reached them shows and no palette or dictation opens.
        let taken = RealKeys.Taken()
        let targets = (dictation.target, emoji.target)
        dictation.target = taken
        emoji.target = taken
        defer {
            dictation.target = targets.0
            emoji.target = targets.1
        }

        for (code, said) in [(kVK_ANSI_E, "Archived"), (kVK_ANSI_D, "Trashed")] {
            try await clickFirstRow()
            XCTAssertTrue(window.firstResponder === table)
            mailbox.dismissToast()
            try RealKeys.press(UInt16(code), layout: .arabic, in: window)
            XCTAssertEqual(RealKeys.route, .app)
            try await until("\(said) said") { self.mailbox.toast != nil }
            let toast = try XCTUnwrap(mailbox.toast)
            XCTAssertTrue(toast.text.hasPrefix(said), "\(said): \(toast.text)")
            XCTAssertEqual(taken.keys, [], "the Edit menu took it")
            try await settle()
        }
    }

    /// Single keys read as typed on Arabic, with US as the ASCII-capable layout beside it, until the returned close:
    /// the app's seam, never the Mac's own input source.
    private func readUnderArabic() throws -> () -> Void {
        let arabic = try KeyboardLayout.arabic.source()
        let us = try KeyboardLayout.us.source()
        let was = SingleKey.layouts
        SingleKey.layouts = { (arabic, us) }
        return { SingleKey.layouts = was }
    }
}
