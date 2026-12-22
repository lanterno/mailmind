import Foundation
import XCTest

/// Read only, as a person meets it: the status's note while it is on, and the same plain words wherever the server
/// turned down, up front, something that would have reached a mail server (a 409 with `read_only`), asked ahead of a
/// busy 409's words. A send it turned down keeps the message, and a draft kept on this Mac says so.
@MainActor
final class ReadOnlyTests: XCTestCase {
    /// A test's run has no switch for read only, so its words name none: the page's.
    private static let refused = "Read only is on, so nothing was changed."
    /// Send's: what didn't happen is the message going.
    private static let notSent = "Read only is on, so nothing was sent."
    nonisolated private static let detail = "MailMind is running read-only"

    /// The read-only 409 as both servers answer it.
    nonisolated private static var problem: Problem { FakeCore.problem(409, detail, more: ["read_only": .bool(true)]) }

    func testTheWordsAreThePagesAndNameTheSwitchOnlyWhereThereIsOne() {
        let note = """
            Read only is on: MailMind changes nothing on your mail servers, so sending, filing and starring are turned \
            off.
            """
        XCTAssertEqual(ReadOnlyWords.note(switchable: true), note + " Turn it off in Settings › General.")
        XCTAssertEqual(ReadOnlyWords.note(switchable: false), note)
        XCTAssertEqual(ReadOnlyWords.refused(switchable: true), Self.refused + " Turn it off in Settings › General.")
        XCTAssertEqual(ReadOnlyWords.refused(switchable: false), Self.refused)
        XCTAssertEqual(ReadOnlyWords.notSent(switchable: true), Self.notSent + " Turn it off in Settings › General.")
        XCTAssertEqual(ReadOnlyWords.notSent(switchable: false), Self.notSent)
        XCTAssertEqual(ReadOnlyWords.notSent, Self.notSent)
        XCTAssertFalse(ReadOnlyRun.switchable, "a test's run has no switch in Settings")
        XCTAssertEqual(ReadOnlyWords.note, note, "so its words name none")
        XCTAssertEqual(ReadOnlyWords.refused, Self.refused)
        XCTAssertTrue(Self.problem.isReadOnly)
        XCTAssertFalse(FakeCore.problem(409, "busy", more: ["busy": .bool(true)]).isReadOnly)
        XCTAssertEqual(ReadOnlyWords.said(Self.problem, else: "other"), Self.refused)
        XCTAssertEqual(ReadOnlyWords.said(URLError(.timedOut), else: "other"), "other")
    }

    /// An Undo of a group read only kept part of on the stack says those wait for it to be off, never to press ⌘Z
    /// again, which would only be refused again.
    func testAnUndoOnlyPartlyDoneSaysWhatReadOnlyKeptWaitsForItToBeOff() {
        let all = "2 couldn’t be restored while read only is on — undo again once it’s off"
        XCTAssertEqual(ReadOnlyWords.undoWaits(failed: 2, waiting: 2, switchable: false), all)
        XCTAssertEqual(ReadOnlyWords.undoWaits(failed: 2, waiting: 2, switchable: true),
                       all + ". Turn it off in Settings › General.")
        XCTAssertEqual(ReadOnlyWords.undoWaits(failed: 3, waiting: 1, switchable: false),
                       "3 couldn’t be restored — 1 of them wait until read only is off")
        XCTAssertEqual(ReadOnlyWords.undoWaits(failed: 2, waiting: 2), all, "a test's run has no switch to name")
    }

    // MARK: The mailbox

    private func opened(_ server: FakeCore) async -> MailApp {
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        await until { app.list?.row(at: 0) != nil }
        return app
    }

    /// A core that turns down every change to mail.
    private func refusing(rows: [MessageRow] = Fixture.inbox) -> FakeCore {
        let server = Fixture.server(rows: rows, grouped: false)
        server.runs { _ in throw Self.problem }
        return server
    }

    /// A row leaves at the click, before the server says no: the no brings it back, and the reader to it.
    func testFilingAMessageSaysReadOnlyAndTheReaderStays() async throws {
        let app = await opened(refusing())
        app.mailbox.chose([try XCTUnwrap(app.list?.row(at: 0))])
        await app.mailbox.fileNow(.archive)
        XCTAssertEqual(app.mailbox.toast?.text, Self.refused)
        XCTAssertNil(app.mailbox.toast?.undo, "nothing was done, so nothing undoes")
        await eventually("the reader back on it") { app.selection.copy?.key == 1 }
        XCTAssertEqual(app.list?.row(at: 0)?.key, 1, "the message didn't go, so its row is back")
    }

    func testMovingSaysReadOnly() async throws {
        let app = await opened(refusing())
        app.mailbox.chose([try XCTUnwrap(app.list?.row(at: 0))])
        await app.mailbox.moveNow(to: "Receipts", label: "Receipts")
        XCTAssertEqual(app.mailbox.toast?.text, Self.refused)
    }

    func testManyRowsAskOnceAndSayReadOnly() async {
        let rows = (1...1200).map { Fixture.row($0) }
        let server = refusing(rows: rows)
        let app = await opened(server)
        await app.mailbox.fileNow(.trash, rows: rows)
        XCTAssertEqual(server.commands, [.file(verb: .trash, rows: rows.map { MailCopy($0).alone })],
                       "one command for them all, and its one no")
        XCTAssertEqual(app.mailbox.toast?.text, Self.refused)
    }

    func testStarringAndMarkingSayReadOnlyAndAskOnce() async throws {
        let server = refusing()
        let app = await opened(server)
        let first = try XCTUnwrap(app.list?.row(at: 0)), second = try XCTUnwrap(app.list?.row(at: 1))
        await app.mailbox.starNow(rows: [first])
        XCTAssertEqual(app.mailbox.toast?.text, Self.refused)
        await app.mailbox.setSeenNow(false, rows: [first])
        XCTAssertEqual(app.mailbox.toast?.text, Self.refused)
        await app.mailbox.starNow(rows: [first, second])
        XCTAssertEqual(app.mailbox.toast?.text, Self.refused)
        let (one, two) = (MailCopy(first).alone, MailCopy(second).alone)
        XCTAssertEqual(server.commands, [.flag(flag: .flagged, on: true, rows: [one]),
                                         .flag(flag: .seen, on: false, rows: [one]),
                                         .flag(flag: .flagged, on: true, rows: [one, two])], "each asked once")
    }

    func testAnUndoThatWouldReachAServerSaysReadOnly() async {
        let app = await opened(refusing())
        await app.mailbox.undoNow()
        XCTAssertEqual(app.mailbox.toast?.text, Self.refused)
    }

    // MARK: Opening mail

    /// Opening mail marks it read only once the digest says MailMind runs with its writes on, as the page does: read
    /// only would turn each one down with its 409, and before the profile is known nothing is asked either. Both the
    /// reader's message and a conversation's members go this way.
    func testOpeningMailAsksNoServerToMarkItReadWhileReadOnlyOrBeforeTheProfileIsKnown() async {
        let member = API.ThreadMessage(answered: false, draft: false, flagged: false, folder: "INBOX", hasAttach: false,
                                       isJunk: false, key: 22, seen: false, sentTo: [], sentToMore: 0,
                                       snippet: "", subject: "Plans", uid: 22,
                                       when: "")
        let copy = MailCopy(member, account: Fixture.ada)
        for (profile, marks) in [(nil, false), ("read-only", false), ("full", true)] as [(String?, Bool)] {
            XCTAssertEqual(MarksOpened.marks(profile), marks, "\(profile ?? "not known yet")")
            let core = FakeCore()
            let conversation = ConversationModel(routes: core, account: Fixture.ada, id: "t1", profile: { profile })
            await conversation.markRead(member)
            await MarksOpened.mark(copy, routes: core, profile: profile)
            let read = Command.opened(rows: [copy.alone])
            XCTAssertEqual(core.commands, marks ? [read, read] : [], "\(profile ?? "not known yet")")
        }
    }

    func testAMemberAlreadyReadIsntMarkedAgain() async {
        let core = FakeCore()
        let conversation = ConversationModel(routes: core, account: Fixture.ada, id: "t1", profile: { "full" })
        await conversation.markRead(API.ThreadMessage(answered: false, draft: false, flagged: false, folder: "INBOX",
                                                      hasAttach: false,
                                                      isJunk: false, key: 21, seen: true, sentTo: [], sentToMore: 0,
                                                      snippet: "", subject: "Plans",
                                                      uid: 21, when: ""))
        XCTAssertEqual(core.commands, [])
    }

    // MARK: The outbox's tray

    /// The tray over a core that turns down whatever it asks with `problem`, that core, and what the tray says.
    private func tray(refusing problem: Problem = ReadOnlyTests.problem) -> (OutboxTray, FakeRoutes, () -> [String]) {
        let routes = FakeRoutes()
        routes.runs { _ in throw problem }
        for path in [API.Post.OutboxSendnow.path, API.Post.OutboxRetry.path] {
            routes.answer(path) { _ in throw problem }
        }
        var said: [String] = []
        let tray = OutboxTray(routes: routes) { said.append($0) }
        return (tray, routes, { said })
    }

    func testTheTraysRetryAndSendNowSayReadOnlyBeforeABusyNo() async {
        let (tray, core, said) = tray()
        await tray.retryChange(3)
        await tray.sendNow(4)
        await tray.retry(5)
        XCTAssertEqual(said(), [Self.refused, Self.refused, Self.refused])
        XCTAssertEqual(core.commands, [.retryChange(id: 3)])

        let (other, _, saidOther) = self.tray(refusing: FakeCore.problem(409, "it is being tried", more: ["busy": .bool(true)]))
        await other.retryChange(3)
        XCTAssertEqual(saidOther(), ["It’s being tried now. Try again in a moment"], "a busy 409 keeps its words")
    }

    /// A change that couldn't be tried again or dropped is said to have settled only when the core knows of none, and
    /// says why it couldn't where the core does: one its server may have taken waits still.
    func testTheTraySaysWhyAChangeCouldntBeTriedAgainOrDropped() async {
        let why = "the change may have reached the server, which couldn’t put it back now"
        for (no, retried, dropped) in [
            (FakeCore.problem(404, "no such change"), "It has already settled", "It has already settled"),
            (FakeCore.problem(409, why), "Couldn’t retry it: \(why)", "Couldn’t discard it: \(why)"),
            (FakeCore.problem(502, why), "Couldn’t retry it: \(why)", "Couldn’t discard it: \(why)"),
        ] {
            let (tray, _, said) = tray(refusing: no)
            await tray.retryChange(3)
            await tray.discardChange(3)
            XCTAssertEqual(said(), [retried, dropped], "\(no.status)")
        }
    }

    func testADraftKeptOnThisMacSaysSoAndOnlyEarlierRowsWaitForAFullRun() {
        func draft(kept: Bool) -> API.WaitingDraft {
            API.WaitingDraft(account: Fixture.ada, attempts: 0, discarding: false, id: 1, kept: kept, savedAt: 0,
                             subject: "Plans")
        }
        XCTAssertEqual(OutboxTray.why(draft(kept: true), readOnly: true), "Kept on this Mac")
        XCTAssertEqual(OutboxTray.why(draft(kept: true), readOnly: false), "Kept on this Mac",
                       "until it is saved again with read only off")
        XCTAssertEqual(OutboxTray.why(draft(kept: false), readOnly: true), "reaches the server on a full run",
                       "a draft a full run queued earlier waits for the next")
        XCTAssertEqual(OutboxTray.why(draft(kept: false), readOnly: false), "reaches the server once it’s back")
    }

    /// A change given back says why in the page's words: a folder another app deleted is not the server refusing it.
    func testAChangeGivenBackSaysWhyAsThePageDoes() {
        func change(_ error: String) -> API.PendingChange {
            API.PendingChange(account: Fixture.ada, attempts: 1, dest: "Plans", error: error, folder: "INBOX", id: 1,
                              nextAttemptAt: 0, op: "move", state: "error")
        }
        XCTAssertEqual(OutboxTray.why(change("folder_gone"), readOnly: false),
                       "its folder was deleted or renamed in another app")
        XCTAssertEqual(OutboxTray.why(change("refused"), readOnly: false), "the server refused it")
        XCTAssertEqual(OutboxTray.why(change("something else"), readOnly: false), "couldn’t reach the server")
    }

    // MARK: Sending

    private func readOnlySend(_ composing: Composing, digest: API.Digest) -> (FakeRoutes, () -> [UUID]) {
        let routes = FakeRoutes()
        routes.answer(API.Post.Send.path) { _ in throw ReadOnlyTests.problem }
        composing.use(routes, digest: digest)
        var windows: [UUID] = []
        composing.openWindow = { windows.append($0) }
        return (routes, { windows })
    }

    private var reply: ComposeSeed {
        var seed = ComposeSeed()
        seed.mode = .reply
        seed.to = ["bo@example.test"]
        seed.subject = "Re: Plans"
        seed.origKey = 7
        seed.body = "Yes, Thursday."
        return seed
    }

    /// Send, read only: the composer stays open as it is, saying why in itself, and nothing is asked to go.
    func testASendReadOnlyKeepsTheComposerOpenWithTheWordsInIt() async throws {
        let composing = Composing()
        let (routes, windows) = readOnlySend(composing, digest: Fixture.digest(readOnly: true))
        let composer = try XCTUnwrap(composing.open(reply))
        composer.send()
        composer.send()
        XCTAssertFalse(composer.closed, "it stays open")
        XCTAssertEqual(windows().count, 1, "and no window opens again")
        XCTAssertEqual(composer.subject, "Re: Plans")
        XCTAssertEqual(composer.body, "Yes, Thursday.")
        XCTAssertEqual(composer.to.map(\.address), ["bo@example.test"])
        XCTAssertEqual(composer.notice, Self.notSent, "said in the composer: it wasn't sent")
        XCTAssertNil(composing.notice, "not in the main window")
        XCTAssertNil(composing.float, "no countdown and no Sent")
        XCTAssertTrue(routes.calls(to: API.Post.Send.path).isEmpty, "nothing was asked to go")
        composer.close(force: true)
    }

    /// The server's no to a send, from a run the composer didn't know was read only yet: the message comes back as it
    /// was, saying why in its composer, and the next Send is turned down where it is.
    func testASendTheServerTurnsDownReadOnlyComesBackSayingSoInItsComposer() async throws {
        let composing = Composing()
        let (routes, windows) = readOnlySend(composing, digest: Fixture.digest())
        let now = try XCTUnwrap(String(data: JSONEncoder().encode(Fixture.digest(readOnly: true)), encoding: .utf8))
        routes.answer(API.Get.Digest.path, now)
        let composer = try XCTUnwrap(composing.open(reply))
        composer.send()
        XCTAssertTrue(composer.closed)
        await eventually("the message to come back") { windows().count == 2 }
        let back = try XCTUnwrap(composing.composers[windows()[1]])
        XCTAssertEqual(back.subject, "Re: Plans")
        XCTAssertEqual(back.body, "Yes, Thursday.")
        XCTAssertEqual(back.to.map(\.address), ["bo@example.test"])
        XCTAssertEqual(back.notice, Self.notSent, "said in its composer: it wasn't sent")
        XCTAssertNil(composing.notice, "not in the main window")
        XCTAssertNil(composing.float, "no countdown and no Sent: nothing was queued")
        await eventually("the run read again") { composing.readOnly }
        back.send()
        XCTAssertFalse(back.closed, "the next Send is turned down where it is")
        XCTAssertEqual(routes.calls(to: API.Post.Send.path).count, 1)
        back.close(force: true)
    }

    /// A draft closed while read only is on was kept on this Mac, where no Drafts folder shows it: closing says so in
    /// the tray's words, and the outbox's tray is read again, so the draft shows there at once, as after a relaunch.
    func testADraftClosedReadOnlySaysItIsKeptOnThisMacAndShowsInTheOutbox() async throws {
        XCTAssertEqual(Composing.keptWords, "Draft saved · Kept on this Mac")
        // Closed with words not saved yet, which its close saves; and closed once saved, with nothing new in it.
        for savedFirst in [false, true] {
            let composing = Composing()
            let routes = FakeRoutes()
            routes.answer(API.Post.Draft.path,
                          #"{"ok": true, "draft_id": 41, "version": 1, "message_id": "<d@example.test>", "pushed": false}"#)
            composing.use(routes, digest: Fixture.digest(readOnly: true))
            composing.openWindow = { _ in }
            // The tray's reads, not the scheduled sends' (`readScheduled`, 200 at a time).
            let trayReads = { routes.calls(to: API.Get.Outbox.path).filter { $0.query["limit"] == "50" }.count }
            await eventually("the tray read as it opened") { trayReads() == 1 }

            var seed = ComposeSeed()
            seed.to = ["bo@example.test"]
            seed.subject = "Plans"
            let composer = try XCTUnwrap(composing.open(seed))
            composer.setBody("Thursday works.", selection: NSRange(location: 15, length: 0))
            if savedFirst {
                _ = await composer.save(silent: true, autosave: true).value
                XCTAssertFalse(composer.dirty)
            }
            let before = trayReads()
            composer.close()

            await eventually("where it is kept said") { composing.notice?.text == Composing.keptWords }
            await eventually("the tray read again, which shows it") { trayReads() > before }
            XCTAssertNotEqual(composing.notice?.text, "Saved to Drafts", "no Drafts folder holds it")
        }
    }

    /// Closed with stray text left in To, which isn't an address and won't save: the toast says why, and that the
    /// autosave before it is kept on this Mac; that save holds all of it but the stray text, so the toast goes by
    /// itself. Edit brings back the message as it was typed, the stray text and all.
    func testACloseThatCantSaveSaysWhyAndWhatTheAutosaveKept() async throws {
        let composing = Composing()
        let routes = FakeRoutes()
        routes.answer(API.Post.Draft.path) { body in
            if body["to"]?.strings?.contains("bo") == true { throw FakeRoutes.problem(400, "Invalid address: bo") }
            return #"{"ok": true, "draft_id": 41, "version": 1, "message_id": "<d@example.test>", "pushed": false}"#
        }
        composing.use(routes, digest: Fixture.digest(readOnly: true))
        var windows: [UUID] = []
        composing.openWindow = { windows.append($0) }
        var seed = ComposeSeed()
        seed.to = ["cy@example.test"]
        seed.subject = "Plans"
        let composer = try XCTUnwrap(composing.open(seed))
        composer.setBody("Thursday works.", selection: NSRange(location: 15, length: 0))
        _ = await composer.save(silent: true, takeTyped: false, autosave: true).value
        let at = try XCTUnwrap(composer.savedAt).formatted(date: .omitted, time: .shortened)
        composer.setTyped(.to, "bo")
        composer.close()

        await eventually("the close's failure said") { composing.float != nil }
        XCTAssertEqual(composing.float, .failed("Your message couldn’t be saved",
                                                detail: "“bo” isn’t a valid address. What was saved at \(at) is kept on this Mac."))
        XCTAssertEqual(composing.floatLife, Composing.offersSeconds, "the autosave holds the rest: it goes by itself")

        composing.editFailed()
        XCTAssertNil(composing.float)
        let back = try XCTUnwrap(windows.last.flatMap { composing.composers[$0] })
        XCTAssertEqual(back.to.map(\.value), ["cy@example.test", "bo"], "as typed, the stray text a chip to fix")
        XCTAssertTrue(back.to.last?.bad == true)
        XCTAssertTrue(back.body.hasPrefix("Thursday works."))
        XCTAssertEqual(back.subject, "Plans")
        back.close(force: true)
    }

    /// A close that can't save, with words no save kept: the toast says nothing was kept and stays until Edit or
    /// Dismiss, as the page's does. Out of read only, what was kept is in Drafts.
    func testACloseThatCantSaveAndKeptNothingStays() async throws {
        let composing = Composing()
        let routes = FakeRoutes()
        routes.answer(API.Post.Draft.path) { _ in throw FakeRoutes.problem(502, "The server is away") }
        composing.use(routes, digest: Fixture.digest())
        composing.openWindow = { _ in }
        var seed = ComposeSeed()
        seed.to = ["cy@example.test"]
        let composer = try XCTUnwrap(composing.open(seed))
        composer.setBody("Thursday works.", selection: NSRange(location: 15, length: 0))
        composer.close()

        await eventually("the close's failure said") { composing.float != nil }
        XCTAssertEqual(composing.float, .failed("Your message couldn’t be saved",
                                                detail: "The server is away. Nothing of it was kept yet: Edit brings it back."))
        XCTAssertEqual(composing.floatLife, 0, "nothing kept: it stays")
        composing.dismissFloat()

        let earlier = Date(timeIntervalSince1970: 1_800_000_000)
        let time = earlier.formatted(date: .omitted, time: .shortened)
        XCTAssertEqual(Composing.unsavedWords(.init(why: nil, keptAt: earlier, keptAllBut: false), readOnly: false),
                       "What was saved at \(time) is in Drafts.")
    }

    func testADiscardReadOnlyTurnsDownKeepsTheComposerOpenWithItsWords() async {
        let routes = FakeRoutes()
        routes.answer(API.Post.Draft.path) { body in
            if body["delete"] == .bool(true) { throw ReadOnlyTests.problem }   // its copy may be on the server
            return #"{"ok": true, "draft_id": 41, "version": 2, "message_id": "<d@example.test>", "pushed": false}"#
        }
        let host = FakeHost(routes: routes)
        var seed = ComposeSeed()
        seed.to = ["bo@example.test"]
        seed.subject = "Plans"
        seed.draftId = 41   // opened from Drafts
        seed.version = 1
        let composer = Composer(seed, host: host)
        composer.setBody("Thursday works.", selection: NSRange(location: 15, length: 0))

        await composer.discard()

        XCTAssertEqual(routes.calls(to: API.Post.Draft.path).last?.body["delete"], .bool(true))
        XCTAssertFalse(composer.closed, "the draft is still there, so its composer stays")
        XCTAssertEqual(host.closedCount, 0)
        XCTAssertTrue(composer.dirty, "its words are still to save")
        XCTAssertEqual(composer.body, "Thursday works.")
        XCTAssertEqual(composer.notice, Self.refused)
        XCTAssertEqual(host.announced.last, Self.refused)
        composer.close(force: true)
    }

    // MARK: Attention

    func testMutingSeveralSaysReadOnlyAndAsksOnce() async {
        let core = refusing(), notices = DeskNotices()
        let model = AttentionModel(link: CoreLink(core), notices: notices)

        await model.mute([DeskFixture.ada, DeskFixture.grace])

        XCTAssertEqual(notices.shown?.text, Self.refused, "not \"Muted 0 threads\"")
        XCTAssertNil(notices.shown?.undo)
        XCTAssertEqual(core.commands, [.mute(rows: [DeskFixture.ada.alone, DeskFixture.grace.alone])],
                       "one command for both, and its one no")
    }

    // MARK: The desk, curation and folders

    func testTheDeskCurationAndFoldersSayReadOnly() {
        XCTAssertEqual(DeskRefusal.words(Self.problem, else: "Couldn’t change that."), Self.refused)
        XCTAssertEqual(CurateModel.sweepFailed(Self.problem, planning: false), Self.refused)
        XCTAssertEqual(CurateModel.sweepFailed(Self.problem, planning: true), Self.refused)
        XCTAssertEqual(FolderWords.refusal(Self.problem), .refused(Self.refused))
    }
}
