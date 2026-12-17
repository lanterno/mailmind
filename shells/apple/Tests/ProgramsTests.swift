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
        accounts: ["ada@example.test", "home@example.test"], created: "2026-11-01T09:00:00+00:00",
        lastAsked: "2026-11-14T14:30:00+00:00", name: "watcher", trash: true)

    private static func added() -> API.ProgramAdded {
        API.ProgramAdded(name: "watcher", programs: state(programs: [watcher]), token: token)
    }

    func testTurningItOnOrMovingItShowsWhatTheCoreSaysThenAndARefusalChangesNothing() async {
        let routes = DeskRoutes(), programs = LetInPrograms()
        routes.answer("GET", API.Get.Programs.path, Self.state(on: false, open: false))
        await programs.read(routes: routes)
        XCTAssertEqual(programs.state?.on, false)
        XCTAssertFalse(programs.waiting)

        routes.answer("POST", API.Post.ProgramsDoor.path, Self.state(open: false))
        let on = await programs.door(on: true, routes: routes)
        XCTAssertNil(on)
        XCTAssertTrue(programs.waiting, "on, with its port another program's")
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsDoor.path).last?.body, .object(["on": .bool(true)]),
                       "the port isn't named, so it stays")

        let refusing = DeskRoutes()
        refusing.refuse("POST", API.Post.ProgramsDoor.path, status: 409, type: "conflict",
                        detail: "Another program is using port 9001. Choose another port.")
        let moved = await programs.door(port: 9001, routes: refusing)
        XCTAssertEqual(moved, "Another program is using port 9001. Choose another port.")
        XCTAssertEqual(programs.state, Self.state(open: false), "as it was")
        XCTAssertFalse(programs.working)
    }

    func testOnlyAListNeverReadIsSaidToBeUnread() async {
        let routes = DeskRoutes(), programs = LetInPrograms()
        routes.refuse("GET", API.Get.Programs.path, status: 500, detail: "request failed")
        await programs.read(routes: routes)
        XCTAssertTrue(programs.unread)
        let held = LetInPrograms(state: Self.state())
        await held.read(routes: routes)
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
        XCTAssertTrue(draft.ready)
        let added = await programs.add(draft, among: ["ada@example.test", "home@example.test"], routes: routes)
        let token = try added.get()
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsAdd.path).map(\.body), [.object([
            "name": .string("watcher"), "trash": .bool(true),
            "accounts": .array([.string("ada@example.test"), .string("home@example.test")]),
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
        let added = await programs.add(draft, among: ["ada@example.test"], routes: routes)
        XCTAssertEqual(added, .failure(.init(words: "There is a program of that name already.")))
        XCTAssertEqual(programs.state?.programs, [])
    }

    func testRemovingOneNamesItAlone() async {
        let routes = DeskRoutes(), programs = LetInPrograms(state: Self.state(programs: [Self.watcher]))
        routes.answer("POST", API.Post.ProgramsRevoke.path, Self.state())
        let refused = await programs.revoke("watcher", routes: routes)
        XCTAssertNil(refused)
        XCTAssertEqual(routes.sent("POST", API.Post.ProgramsRevoke.path).map(\.body), [.object(["name": .string("watcher")])])
        XCTAssertEqual(programs.state?.programs, [])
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
        await programs.read(routes: core)
        XCTAssertEqual(programs.state, Self.state(on: false, open: false))
        var draft = ProgramDraft()
        draft.name = "watcher"
        draft.accounts = ["ada@example.test"]
        let added = await programs.add(draft, among: ["ada@example.test"], routes: core)
        XCTAssertEqual(added, .failure(.init(words: "ada@example.test isn’t an account MailMind reads.")))
        await core.close()
    }
}
