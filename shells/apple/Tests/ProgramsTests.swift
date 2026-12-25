import AppKit
import SwiftUI
import XCTest

private typealias F = StatusFixtures

/// Settings' Programs: which programs may read the mail, and where they are answered. What it shows is what the core
/// said last, a refusal changes nothing and is told in the core's words, and a token is copied and never printed.
@MainActor
final class ProgramsTests: XCTestCase {
    /// A fictional token: it opens nothing.
    private static let token = "fixture-token-5f1d"
    private static let now = F.at("2026-11-14T15:00:00Z")

    private static func state(on: Bool = true, open: Bool = true, port: Int = 8722,
                              programs: [API.AProgram] = []) -> API.Programs
    {
        API.Programs(on: on, open: open, port: port, programs: programs, url: "http://127.0.0.1:\(port)/mcp")
    }

    private static let watcher = API.AProgram(
        accounts: ["ada@example.test", "home@example.test"], created: "2026-11-01T09:00:00+00:00", drafts: false,
        lastAsked: "2026-11-14T14:30:00+00:00", marks: false, moves: false, name: "watcher", trash: true)

    private static func change(_ id: Int, standing: String = "kept", subject: String? = "Plans",
                               undoable: Bool = true) -> API.AProgramChange
    {
        API.AProgramChange(account: "ada@example.test", at: "2026-11-14T14:30:00+00:00", id: id, kind: "draft",
                           program: "watcher", standing: standing, subject: subject, undoable: undoable)
    }

    private static func marks(_ messages: Int = 1, read: Bool? = nil, starred: Bool? = nil, standing: String = "kept",
                              subject: String? = nil) -> API.AProgramChange
    {
        API.AProgramChange(account: "ada@example.test", at: "2026-11-14T14:30:00+00:00", id: 1, kind: "marks",
                           messages: messages, program: "watcher", read: read, standing: standing, starred: starred,
                           subject: subject, undoable: standing == "kept")
    }

    private static func moves(_ messages: Int = 1, to folder: String? = nil, standing: String = "kept",
                              subject: String? = nil) -> API.AProgramChange
    {
        API.AProgramChange(account: "ada@example.test", at: "2026-11-14T14:30:00+00:00", folder: folder, id: 1,
                           kind: "moves", messages: messages, program: "watcher", standing: standing, subject: subject,
                           undoable: standing == "kept")
    }

    private static func added() -> API.ProgramAdded {
        API.ProgramAdded(name: "watcher", programs: state(programs: [watcher]), token: token)
    }

    func testTurningItOnOrMovingItShowsWhatTheCoreSaysThenAndARefusalChangesNothing() async {
        let routes = DeskRoutes(), programs = LetInPrograms()
        routes.answer("GET", API.Get.Programs.path, Self.state(on: false, open: false))
        await programs.read(calls: routes)
        XCTAssertEqual(programs.state?.on, false)
        XCTAssertFalse(programs.waiting)

        routes.answer("POST", API.Post.ProgramsDoor.path, Self.state(open: false))
        let on = await programs.door(on: true, calls: routes)
        XCTAssertNil(on)
        XCTAssertTrue(programs.waiting, "on, with its port another program's")
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsDoor.path).last?.body, .object(["on": .bool(true)]),
                       "the port isn't named, so it stays")

        let refusing = DeskRoutes()
        refusing.refuse("POST", API.Post.ProgramsDoor.path, status: 409, type: "conflict",
                        detail: "Another program is using port 9001. Choose another port.")
        let moved = await programs.door(port: 9001, calls: refusing)
        XCTAssertEqual(moved, "Another program is using port 9001. Choose another port.")
        XCTAssertEqual(programs.state, Self.state(open: false), "as it was")
        XCTAssertFalse(programs.working)
    }

    func testOnlyAListNeverReadIsSaidToBeUnread() async {
        let routes = DeskRoutes(), programs = LetInPrograms()
        routes.refuse("GET", API.Get.Programs.path, status: 500, detail: "request failed")
        await programs.read(calls: routes)
        XCTAssertTrue(programs.unread)
        let held = LetInPrograms(state: Self.state())
        await held.read(calls: routes)
        XCTAssertFalse(held.unread, "what was read last still shows")
        XCTAssertEqual(held.state, Self.state())
    }

    /// The token reaches the pasteboard, marked to be left out of a clipboard's history, and no description of it.
    func testAProgramLetInGivesItsTokenToThePasteboardAlone() async throws {
        let seams = TestSeams()
        defer { seams.restore() }
        let routes = DeskRoutes(), programs = LetInPrograms(state: Self.state(on: false, open: false))
        routes.answer("POST", API.Post.ProgramsAdd.path, Self.added())
        var draft = ProgramDraft(accounts: ["ada@example.test", "home@example.test"])
        XCTAssertFalse(draft.ready, "with several accounts none is chosen for a person")
        draft.name = " watcher "
        draft.accounts = ["home@example.test", "ada@example.test"]
        draft.trash = true
        draft.drafts = true
        draft.moves = true
        XCTAssertTrue(draft.ready)
        let added = await programs.add(draft, among: ["ada@example.test", "home@example.test"], calls: routes)
        let token = try added.get()
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsAdd.path).map(\.body), [.object([
            "name": .string("watcher"), "trash": .bool(true), "drafts": .bool(true), "marks": .bool(false),
            "moves": .bool(true), "accounts": .array([.string("ada@example.test"), .string("home@example.test")]),
        ])])
        XCTAssertEqual(programs.state?.programs, [Self.watcher])

        var dumped = ""
        dump(token, to: &dumped)
        for words in ["\(token)", String(reflecting: token), dumped] {
            XCTAssertFalse(words.contains(Self.token), words)
            XCTAssertTrue(words.contains("watcher"), words)
        }
        token.copy(to: AppSeams.pasteboard)
        XCTAssertEqual(seams.pasteboard.string(forType: .string), Self.token)
        XCTAssertNotNil(seams.pasteboard.string(forType: ProgramToken.concealed))
    }

    func testANameRefusedIsToldInTheCoresWordsAndLetsNobodyIn() async {
        let routes = DeskRoutes(), programs = LetInPrograms(state: Self.state())
        routes.refuse("POST", API.Post.ProgramsAdd.path, status: 400, detail: "There is a program of that name already.")
        var draft = ProgramDraft(accounts: ["ada@example.test"])
        XCTAssertEqual(draft.accounts, ["ada@example.test"], "an only account is chosen")
        draft.name = "watcher"
        let added = await programs.add(draft, among: ["ada@example.test"], calls: routes)
        XCTAssertEqual(added, .failure(.init(words: "There is a program of that name already.")))
        XCTAssertEqual(programs.state?.programs, [])
    }

    func testRemovingOneNamesItAlone() async {
        let routes = DeskRoutes(), programs = LetInPrograms(state: Self.state(programs: [Self.watcher]))
        routes.answer("POST", API.Post.ProgramsRevoke.path, Self.state())
        let refused = await programs.revoke("watcher", calls: routes)
        XCTAssertNil(refused)
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsRevoke.path).map(\.body), [.object(["name": .string("watcher")])])
        XCTAssertEqual(programs.state?.programs, [])
    }

    func testLettingOneWriteDraftsNamesItAndSaysWhichWay() async {
        let routes = DeskRoutes(), programs = LetInPrograms(state: Self.state(programs: [Self.watcher]))
        var writer = Self.watcher
        writer.drafts = true
        routes.answer("POST", API.Post.ProgramsAllow.path, Self.state(programs: [writer]))
        let refused = await programs.allow("watcher", drafts: true, calls: routes)
        XCTAssertNil(refused)
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsAllow.path).map(\.body),
                       [.object(["name": .string("watcher"), "drafts": .bool(true)])])
        XCTAssertEqual(programs.state?.programs, [writer])
    }

    func testLettingOneMarkMessagesLeavesItsDraftsAsTheyWere() async {
        let routes = DeskRoutes(), programs = LetInPrograms(state: Self.state(programs: [Self.watcher]))
        var marker = Self.watcher
        marker.marks = true
        routes.answer("POST", API.Post.ProgramsAllow.path, Self.state(programs: [marker]))
        let refused = await programs.allow("watcher", marks: true, calls: routes)
        XCTAssertNil(refused)
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsAllow.path).map(\.body),
                       [.object(["name": .string("watcher"), "marks": .bool(true)])], "drafts isn't named, so it stays")
        XCTAssertEqual(programs.state?.programs, [marker])
    }

    func testLettingOneMoveMessagesNamesThatAlone() async {
        let routes = DeskRoutes(), programs = LetInPrograms(state: Self.state(programs: [Self.watcher]))
        var mover = Self.watcher
        mover.moves = true
        routes.answer("POST", API.Post.ProgramsAllow.path, Self.state(programs: [mover]))
        let refused = await programs.allow("watcher", moves: true, calls: routes)
        XCTAssertNil(refused)
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsAllow.path).map(\.body),
                       [.object(["name": .string("watcher"), "moves": .bool(true)])])
        XCTAssertEqual(programs.state?.programs, [mover])
    }

    func testUndoingAChangeNamesItAloneAndARefusalShowsHowItStandsNow() async {
        let routes = DeskRoutes(), programs = LetInPrograms(state: Self.state())
        routes.answer("GET", API.Get.ProgramsChanges.path, API.ProgramChanges(changes: [Self.change(2), Self.change(1)]))
        await programs.readChanges(calls: routes)
        XCTAssertEqual(programs.changes.map(\.id), [2, 1])
        let gone = Self.change(2, standing: "gone", subject: nil, undoable: false)
        routes.answer("POST", API.Post.ProgramsChangesUndo.path, API.ProgramChanges(changes: [gone, Self.change(1)]))
        let refused = await programs.undo(Self.change(2), calls: routes)
        XCTAssertNil(refused)
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsChangesUndo.path).map(\.body), [.object(["id": .number(2)])])
        XCTAssertEqual(programs.changes, [gone, Self.change(1)])

        let later = DeskRoutes(), changed = Self.change(1, standing: "changed", undoable: false)
        later.refuse("POST", API.Post.ProgramsChangesUndo.path, status: 409, type: "conflict",
                     detail: "You have changed this draft since.")
        later.answer("GET", API.Get.ProgramsChanges.path, API.ProgramChanges(changes: [gone, changed]))
        let said = await programs.undo(Self.change(1), calls: later)
        XCTAssertEqual(said, "You have changed this draft since.")
        XCTAssertEqual(programs.changes, [gone, changed])
        XCTAssertFalse(programs.working)
    }

    func testWhatADraftsLineSays() {
        let kept = Self.change(1), changed = Self.change(1, standing: "changed", undoable: false)
        XCTAssertEqual(ProgramsWords.did(kept), "Draft: Plans")
        XCTAssertEqual(ProgramsWords.by(kept, now: Self.now), "watcher in ada@example.test, 30m ago")
        XCTAssertEqual(ProgramsWords.by(changed, now: Self.now),
                       "watcher in ada@example.test, 30m ago. You have changed it since.")
        XCTAssertEqual(ProgramsWords.did(Self.change(1, subject: "")), "A draft with no subject")
        XCTAssertEqual(ProgramsWords.did(Self.change(1, standing: "gone", subject: nil)),
                       "A draft that was sent or deleted")
    }

    func testWhatALineOfMarksSays() {
        XCTAssertEqual(ProgramsWords.did(Self.marks(12, read: true)), "Marked 12 messages read")
        XCTAssertEqual(ProgramsWords.did(Self.marks(read: false, starred: true)), "Marked a message unread and starred")
        XCTAssertEqual(ProgramsWords.did(Self.marks(starred: false, subject: "Plans")), "Marked not starred: Plans")
        XCTAssertEqual(ProgramsWords.by(Self.marks(read: true), now: Self.now), "watcher in ada@example.test, 30m ago")
        XCTAssertEqual(ProgramsWords.by(Self.marks(read: true, standing: "changed"), now: Self.now),
                       "watcher in ada@example.test, 30m ago. Undone, or marked again since.")
        XCTAssertEqual(ProgramsWords.by(Self.marks(read: true, standing: "gone"), now: Self.now),
                       "watcher in ada@example.test, 30m ago. No longer here.")
    }

    func testWhatALineOfMovesSays() {
        XCTAssertEqual(ProgramsWords.did(Self.moves(12)), "Archived 12 messages")
        XCTAssertEqual(ProgramsWords.did(Self.moves()), "Archived a message")
        XCTAssertEqual(ProgramsWords.did(Self.moves(subject: "Plans")), "Archived: Plans")
        XCTAssertEqual(ProgramsWords.did(Self.moves(3, to: "Receipts")), "Moved 3 messages to Receipts")
        XCTAssertEqual(ProgramsWords.did(Self.moves(to: "Receipts")), "Moved a message to Receipts")
        XCTAssertEqual(ProgramsWords.did(Self.moves(5, to: "INBOX")), "Moved 5 messages to Inbox")
        XCTAssertEqual(ProgramsWords.did(Self.moves(to: "Receipts", subject: "Tickets")), "Moved to Receipts: Tickets")
        XCTAssertEqual(ProgramsWords.by(Self.moves(), now: Self.now), "watcher in ada@example.test, 30m ago")
        XCTAssertEqual(ProgramsWords.by(Self.moves(standing: "changed"), now: Self.now),
                       "watcher in ada@example.test, 30m ago. Undone, moved again since, or refused by the mail server.")
        XCTAssertEqual([Self.change(1), Self.marks(), Self.moves()].map(ProgramsWords.drafted), [true, false, false])
    }

    func testWhatEachLineSays() {
        XCTAssertEqual(ProgramsWords.standing(Self.state()).words, "Answering at http://127.0.0.1:8722/mcp")
        let taken = ProgramsWords.standing(Self.state(open: false))
        XCTAssertFalse(taken.well)
        XCTAssertEqual(taken.words,
                       "Port 8722 is another program’s now. MailMind keeps trying it, or choose another port.")
        var program = Self.watcher
        XCTAssertEqual(ProgramsWords.reads(program), "Reads ada@example.test and home@example.test, and the Trash")
        XCTAssertEqual(ProgramsWords.asked(program, now: Self.now), "Last asked 30m ago")
        program.accounts = []
        program.lastAsked = nil
        XCTAssertEqual(ProgramsWords.reads(program), "Reads no account: the ones it had were removed")
        XCTAssertEqual(ProgramsWords.asked(program, now: Self.now), "Hasn’t asked yet", "let in two weeks ago")
        program.created = "2026-09-01T09:00:00+00:00"
        XCTAssertEqual(ProgramsWords.asked(program, now: Self.now), "Hasn’t asked in the last 30 days")
        XCTAssertEqual([ProgramsWords.port(" 9001 "), ProgramsWords.port(""), ProgramsWords.port("a")], [9001, nil, nil])
    }

    /// The core as the Mac app opens it lets a program in, says so, and opens a port only once it is turned on.
    func testTheCoreInThisProcessAnswersTheseRoutes() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let core = try await Core.open(CoreHome(
            folder: folder.path(percentEncoded: false),
            variables: ["MAILMIND_NOSYNC": "1", "MAILMIND_DB_KEY": String(repeating: "1a", count: 32)],
            standIn: folder.appending(path: "keychain.json").path(percentEncoded: false)))
        let programs = LetInPrograms()
        await programs.read(calls: core)
        XCTAssertEqual(programs.state, Self.state(on: false, open: false))
        await programs.readChanges(calls: core)
        XCTAssertEqual(programs.changes, [])
        let allowed = await programs.allow("watcher", drafts: true, calls: core)
        XCTAssertEqual(allowed, "There is no program of that name.")
        let undone = await programs.undo(Self.change(1), calls: core)
        XCTAssertEqual(undone, "This MailMind only reads mail, so it can’t undo this.", "it was opened to sync nothing")
        var draft = ProgramDraft()
        draft.name = "watcher"
        draft.accounts = ["ada@example.test"]
        let added = await programs.add(draft, among: ["ada@example.test"], calls: core)
        XCTAssertEqual(added, .failure(.init(words: "ada@example.test isn’t an account MailMind reads.")))
        await core.close()
    }
}
