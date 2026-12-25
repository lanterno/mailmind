import Foundation
import XCTest

/// The iPhone's and iPad's mailbox, which runs here with no simulator: the list each place and search shows, held as
/// the core's view, what a person does to a row, as one of the core's commands, and what the app says of it.
@MainActor
final class MobileMailboxTests: XCTestCase {
    private nonisolated static let rows = (1...4).map { Fixture.row($0, unread: $0 == 1, subject: $0 == 3 ? "" : nil) }
    private nonisolated static let inboxes = MailList.inboxes(grouped: false, only: nil)

    /// A window on every account's Inbox, its first rows come.
    private func window(_ core: FakeCore = Fixture.server(rows: rows)) async -> MobileMailbox {
        let mailbox = MobileMailbox()
        mailbox.show(core)
        await until { mailbox.list?.total == Self.rows.count }
        return mailbox
    }

    private func subjects(_ mailbox: MobileMailbox) -> [String] {
        guard let list = mailbox.list else { return [] }
        return (0..<list.total).compactMap { list.row(at: $0)?.subject }
    }

    // MARK: The lists

    func testEachPlaceAndEachSearchIsAListOfItsOwnOneRowAMessage() async {
        let core = FakeCore()
        core.lists { _ in FakeCore.Listed(Self.rows) }
        let mailbox = await window(core)
        mailbox.go(to: .folder(account: Fixture.ada, folder: "Archive"))
        mailbox.show(core)
        for stack in VirtualFolder.allCases {
            mailbox.go(to: .virtual(stack, account: Fixture.ada))
            mailbox.show(core)
        }
        mailbox.query = "  "
        mailbox.show(core)
        mailbox.query = " receipts "
        mailbox.show(core)
        mailbox.show(core)
        await until { core.viewsOpen == 1 && core.listReads == 7 }
        let opened = core.listCalls.compactMap { if case .open(let list, _, _) = $0 { list } else { nil } }
        XCTAssertEqual(opened.count, 7, "a list on screen isn't opened again, and nothing typed searches for nothing")
        XCTAssertEqual(Set(opened), [
            Self.inboxes, .folder(account: Fixture.ada, folder: "Archive", grouped: false, only: nil),
            .replyLater(account: Fixture.ada), .waiting(account: Fixture.ada), .snoozed(account: Fixture.ada),
            .muted(account: Fixture.ada), .search(q: "receipts", account: nil, thread: nil, lane: nil),
        ])
    }

    /// The brief lists what needs you as the core lists it, and with nothing that does the newest mail there is, and
    /// keeps no list open.
    func testTheBriefListsWhatNeedsYouAndElseTheNewestMail() async throws {
        let core = FakeCore()
        core.lists { list in FakeCore.Listed(list == .needsYou ? [Self.rows[2]] : Self.rows) }
        let needing = try await BriefMail.read(core)
        XCTAssertEqual(needing, BriefMail(needsYou: true, rows: [Self.rows[2]]))
        core.lists { list in FakeCore.Listed(list == .inboxes(grouped: true, only: nil) ? Self.rows : []) }
        let newest = try await BriefMail.read(core)
        XCTAssertEqual(newest, BriefMail(needsYou: false, rows: Self.rows))
        XCTAssertEqual(core.viewsOpen, 0)
    }

    func testAPlaceChosenLeavesTheSearchAndTheMessageOpen() async {
        let mailbox = await window()
        mailbox.query = "receipts"
        mailbox.path = [MailCopy(Self.rows[0])]
        XCTAssertEqual(mailbox.selection.copy, MailCopy(Self.rows[0]), "an iPhone's one step past the list")
        mailbox.go(to: .virtual(.snoozed, account: Fixture.work))
        XCTAssertEqual(mailbox.wanted, .virtual(.snoozed, account: Fixture.work))
        XCTAssertEqual(mailbox.path, [])
    }

    func testAnAccountGoneTakesItsPlaceAndItsMessageWithIt() async {
        let mailbox = await window()
        mailbox.place = .folder(account: Fixture.work, folder: "INBOX")
        mailbox.selection.copy = MailCopy(Fixture.row(9, account: Fixture.work))
        mailbox.keep(to: [Fixture.ada, Fixture.work])
        XCTAssertEqual(mailbox.place, .folder(account: Fixture.work, folder: "INBOX"))
        mailbox.keep(to: [Fixture.ada])
        XCTAssertEqual(mailbox.place, .allInboxes)
        XCTAssertNil(mailbox.selection.copy)
    }

    /// A row far down comes on screen: the view is asked for those around it, and only once those held run out.
    func testScrollingAsksForTheRowsAroundTheOneThatCame() async throws {
        let core = FakeCore()
        core.lists { _ in FakeCore.Listed(total: 5000) { Fixture.row($0 + 1) } }
        let mailbox = MobileMailbox()
        mailbox.show(core)
        await until { mailbox.list?.total == 5000 }
        let list = try XCTUnwrap(mailbox.list)
        list.appeared(12)
        list.appeared(4000)
        await until { list.row(at: 4000) != nil }
        XCTAssertEqual(core.listCalls, [.open(Self.inboxes, shown: .rows(0, 50)), .show(.rows(3976, 49))])
        list.appeared(5000)
        list.appeared(4999)
        await until { list.row(at: 4999) != nil }
        XCTAssertEqual(core.listCalls.last, .show(.rows(4975, 25)), "a row past the end is none")
    }

    /// Rows in order of their dates alone say their day by the calendar; any other list's say what the core says of
    /// them: when a snoozed message wakes, what a waiting one waits for.
    func testARowSaysItsDayWhereTheListIsInOrderOfItsDates() async {
        let core = FakeCore(), day = Fixture.noon("2024-03-05")
        core.lists { _ in FakeCore.Listed([Fixture.row(1, date: day, when: "Mar 5")]) }
        let mailbox = MobileMailbox()
        mailbox.show(core)
        XCTAssertEqual(mailbox.when(Fixture.row(1, date: day, when: "Mar 5")), RowDate.text(day))
        XCTAssertEqual(mailbox.when(Fixture.row(1, date: 0, when: "no date")), "no date")
        XCTAssertFalse(mailbox.saysWhy)
        for (stack, why) in [(.snoozed, true), (.waiting, true), (.replyLater, true), (.muted, false)] as [(VirtualFolder, Bool)] {
            mailbox.go(to: .virtual(stack, account: Fixture.ada))
            mailbox.show(core)
            XCTAssertEqual(mailbox.when(Fixture.row(1, date: day, when: "wakes Mon")), "wakes Mon")
            XCTAssertEqual(mailbox.saysWhy, why, "\(stack): the words take a line of their own where they say why")
        }
    }

    /// What is typed is searched for a moment after the last key: until then the list on screen is the one before,
    /// which says nothing of those words.
    func testTheListIsBehindUntilWhatIsTypedIsSearchedFor() async {
        let core = FakeCore()
        core.lists { _ in FakeCore.Listed(Self.rows) }
        let mailbox = await window(core)
        XCTAssertFalse(mailbox.isBehind)
        mailbox.query = "receipts"
        XCTAssertTrue(mailbox.isBehind)
        mailbox.show(core)
        XCTAssertFalse(mailbox.isBehind)
        mailbox.query = ""
        XCTAssertTrue(mailbox.isBehind, "the Inbox is on its way back")
    }

    // MARK: What a person does to a row

    /// A filed row leaves the list, and the reader beside it, at the tap; what was done is said, and Undo names the
    /// group the core gave it.
    func testAFiledRowLeavesAtTheTapAndUndoNamesWhatTheCoreDid() async throws {
        let core = Fixture.server(rows: Self.rows), gate = Gate()
        let mailbox = await window(core)
        let copy = MailCopy(Self.rows[1])
        mailbox.selection.copy = copy
        core.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command, group: "command:a1")
        }
        let filing = Task { await mailbox.file(.archive, Self.rows[1]) }
        await until { core.commands.count == 1 }
        XCTAssertEqual(subjects(mailbox), ["Message 1", "", "Message 4"], "before the core has answered")
        XCTAssertNil(mailbox.selection.copy)
        XCTAssertNil(mailbox.notice)
        core.lists { _ in FakeCore.Listed(Self.rows.filter { $0.key != 2 }) }
        gate.open()
        await filing.value
        XCTAssertEqual(core.commands, [.file(verb: .archive, rows: [copy.alone])])
        let notice = try XCTUnwrap(mailbox.notice)
        XCTAssertEqual([notice.text, notice.subject], ["Archived", "Message 2"])
        XCTAssertEqual(notice.undo, Undoable(name: "Archive", group: "command:a1"))
        XCTAssertFalse(notice.refused)

        await mailbox.undo(notice)
        XCTAssertEqual(core.commands.last, .undo(group: "command:a1"))
        XCTAssertEqual(mailbox.notice?.text, "Archived undone")
        XCTAssertNil(mailbox.notice?.undo)
        await mailbox.undo(notice)
        XCTAssertEqual(core.commands.count, 2, "a notice gone offers nothing")
    }

    func testARefusedFilingBringsTheRowAndItsMessageBackAndSaysWhy() async {
        let core = Fixture.server(rows: Self.rows)
        let mailbox = await window(core)
        let copy = MailCopy(Self.rows[2])
        mailbox.selection.copy = copy
        core.runs { _ in throw FakeCore.problem(409, "Archive isn’t there any more.") }
        await mailbox.file(.trash, Self.rows[2])
        XCTAssertEqual(core.commands, [.file(verb: .trash, rows: [copy.alone])])
        await until { mailbox.list?.total == 4 }
        XCTAssertEqual(mailbox.selection.copy, copy)
        XCTAssertEqual(mailbox.issue, "Archive isn’t there any more.")
        XCTAssertNil(mailbox.notice)
    }

    /// The sheet that asked for a move stays to say why it was refused, so nothing is said over the window.
    func testAMoveSaysWhereToAndHandsItsRefusalToTheSheetThatAsked() async {
        let core = Fixture.server(rows: Self.rows)
        let mailbox = await window(core)
        do { try await mailbox.move(Self.rows[2], to: "Receipts") } catch { XCTFail("\(error)") }
        XCTAssertEqual(core.commands, [.move(to: "Receipts", rows: [MailCopy(Self.rows[2]).alone])])
        XCTAssertEqual(mailbox.notice?.text, "Moved to Receipts")
        XCTAssertEqual(mailbox.notice?.subject, "No subject")
        core.runs { _ in throw FakeCore.problem(404, "That message isn’t there any more.") }
        do {
            try await mailbox.move(Self.rows[3], to: "Receipts")
            XCTFail("the refusal is the sheet's to say")
        } catch {
            XCTAssertEqual(said(error), "That message isn’t there any more.")
        }
        XCTAssertNil(mailbox.issue)
    }

    func testAMarkIsACommandAndItsRefusalIsSaid() async {
        let core = Fixture.server(rows: Self.rows)
        let mailbox = await window(core)
        await mailbox.flag(Self.rows[0], .seen, on: true)
        await mailbox.flag(Self.rows[1], .flagged, on: true)
        XCTAssertEqual(core.commands, [.flag(flag: .seen, on: true, rows: [MailCopy(Self.rows[0]).alone]),
                                       .flag(flag: .flagged, on: true, rows: [MailCopy(Self.rows[1]).alone])])
        XCTAssertNil(mailbox.issue)
        core.runs { _ in throw FakeCore.problem(409, "Read only is on.", more: ["read_only": .bool(true)]) }
        await mailbox.flag(Self.rows[1], .flagged, on: false)
        XCTAssertEqual(mailbox.issue, "Read only is on.")
    }

    /// What a mail server kept from going back can be asked for again; what there was nothing left of can't.
    func testAnUndoThatCouldntGoWholeIsOfferedAgain() async {
        let core = Fixture.server(rows: Self.rows)
        let mailbox = await window(core)
        let undo = Undoable(name: "Archive", group: "command:a1")
        let notice = MobileNotice("Archived 3 messages", undo: undo)

        core.comesTo { ($0.count, $0.failed) = (1, 2) }
        mailbox.notice = notice
        await mailbox.undo(notice)
        XCTAssertEqual(mailbox.notice?.text, "2 couldn’t be restored — try Undo again")
        XCTAssertEqual(mailbox.notice?.undo, undo)
        XCTAssertEqual(mailbox.notice?.refused, true)

        core.runs { _ in throw FakeCore.problem(502, "Couldn’t undo: the mail server didn’t answer in time.") }
        mailbox.notice = notice
        await mailbox.undo(notice)
        XCTAssertEqual(mailbox.notice?.text, "Couldn’t undo: the mail server didn’t answer in time.")
        XCTAssertEqual(mailbox.notice?.undo, undo)
        XCTAssertEqual(mailbox.notice?.refused, true)

        core.runs { _ in throw FakeCore.problem(404, "nothing to undo", more: ["empty": .bool(true)]) }
        mailbox.notice = notice
        await mailbox.undo(notice)
        XCTAssertEqual(mailbox.notice?.text, "Nothing to undo")
        XCTAssertNil(mailbox.notice?.undo)
        XCTAssertNil(mailbox.issue, "said where the Undo was offered, not in an alert")
    }

    /// The notice of what the core says has nothing left to take back keeps its words and loses its Undo, whichever app
    /// saw to it; and so does one whose answer is read after.
    func testAnUndoWithNothingLeftToTakeBackIsOfferedNoMore() async {
        let core = Fixture.server(rows: Self.rows), gate = Gate(shut: false)
        let mailbox = await window(core)
        core.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command)
        }
        await mailbox.file(.archive, Self.rows[0])
        XCTAssertEqual(mailbox.notice?.undo?.group, "command:1")
        mailbox.heard(CoreEvent(id: "1", name: "undo-gone", data: #"{"group": "command:0"}"#))
        XCTAssertNotNil(mailbox.notice?.undo, "another's")
        mailbox.heard(CoreEvent(id: "2", name: "undo-gone", data: #"{"group": "command:1"}"#))
        XCTAssertEqual(mailbox.notice?.text, "Archived")
        XCTAssertNil(mailbox.notice?.undo)

        core.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command, group: "command:2")
        }
        gate.shut()
        let filing = Task { await mailbox.file(.archive, Self.rows[1]) }
        await until { core.commands.count == 2 }
        mailbox.heard(CoreEvent(id: "3", name: "undo-gone", data: #"{"group": "command:2"}"#))
        gate.open()
        await filing.value
        XCTAssertEqual(mailbox.notice?.text, "Archived")
        XCTAssertNil(mailbox.notice?.undo)
    }

    /// An Undo answered once something else was filed leaves that filing's notice, whose own Undo is the only way back:
    /// that it went is seen in the list, and that it didn't is said in the alert.
    func testAnUndoAnsweredAfterAnotherFilingLeavesThatOnesNotice() async throws {
        for goes in [true, false] {
            let core = Fixture.server(rows: Self.rows), gate = Gate()
            let mailbox = await window(core)
            core.runs { command in
                guard case .undo = command else { return FakeCore.wentWell(command, group: "command:later") }
                await gate.passes()
                guard goes else { throw FakeCore.problem(502, "Couldn’t undo: the mail server didn’t answer in time.") }
                return FakeCore.wentWell(command)
            }
            let notice = MobileNotice("Archived", undo: Undoable(name: "Archive", group: "command:earlier"))
            mailbox.notice = notice
            let undoing = Task { await mailbox.undo(notice) }
            await until { core.commands == [.undo(group: "command:earlier")] }
            await mailbox.file(.trash, Self.rows[1])
            gate.open()
            await undoing.value
            XCTAssertEqual(mailbox.notice?.text, "Trashed")
            XCTAssertEqual(mailbox.notice?.undo, Undoable(name: "Delete", group: "command:later"))
            XCTAssertEqual(mailbox.issue, goes ? nil : "Couldn’t undo: the mail server didn’t answer in time.")
        }
    }

    /// An Undo of thousands takes its server a while: that it is under way is said after a second, until what came of it.
    func testALongUndoIsSaidToBeUnderWayUntilItIsAnswered() async {
        let core = Fixture.server(rows: Self.rows), gate = Gate()
        let mailbox = await window(core)
        core.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command)
        }
        let seams = TestSeams()
        defer { seams.restore() }
        let notice = MobileNotice("Archived", undo: Undoable(name: "Archive", group: "command:1"))
        mailbox.notice = notice
        let undoing = Task { await mailbox.undo(notice) }
        await until { !core.commands.isEmpty && seams.clock.pending.contains { $0.setFor == .seconds(1) } }
        XCTAssertNil(mailbox.notice)
        await seams.clock.advance(by: .seconds(1))
        await until { mailbox.notice != nil }
        XCTAssertEqual(mailbox.notice?.text, "Undoing…")
        XCTAssertEqual(mailbox.notice?.symbol, "arrow.uturn.backward.circle.fill")
        gate.open()
        await undoing.value
        XCTAssertEqual(mailbox.notice?.text, "Archived undone")
        XCTAssertEqual(mailbox.notice?.symbol, "checkmark.circle.fill")
    }

    /// So does what a mail server refused, heard while the Undo is being answered: nothing else says why that message
    /// is back.
    func testARefusalHeardAsAnUndoIsAnsweredStands() async {
        let core = Fixture.server(rows: Self.rows), gate = Gate()
        let mailbox = await window(core)
        core.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command)
        }
        let notice = MobileNotice("Archived", undo: Undoable(name: "Archive", group: "command:1"))
        mailbox.notice = notice
        let undoing = Task { await mailbox.undo(notice) }
        await until { !core.commands.isEmpty }
        mailbox.heard(CoreEvent(id: "1", name: "commands-changed",
                                data: #"{"given_back": {"op": "trash", "why": "refused"}}"#))
        let refused = mailbox.notice?.text
        gate.open()
        await undoing.value
        XCTAssertEqual(refused, "Couldn’t delete — the server refused it")
        XCTAssertEqual(mailbox.notice?.text, refused)
        XCTAssertNil(mailbox.issue)
    }

    /// An Undo its mail server kept is offered again all the same, as nothing but the notice asks for it, and what the
    /// refusal said is said over it.
    func testAnUndoThatDidntGoIsOfferedAgainThoughARefusalWasHeard() async {
        let core = Fixture.server(rows: Self.rows), gate = Gate()
        let mailbox = await window(core)
        core.runs { _ in
            await gate.passes()
            throw FakeCore.problem(502, "Couldn’t undo: the mail server didn’t answer in time.")
        }
        let notice = MobileNotice("Archived", undo: Undoable(name: "Archive", group: "command:1"))
        mailbox.notice = notice
        let undoing = Task { await mailbox.undo(notice) }
        await until { !core.commands.isEmpty }
        mailbox.heard(CoreEvent(id: "1", name: "commands-changed",
                                data: #"{"given_back": {"op": "trash", "why": "refused"}}"#))
        gate.open()
        await undoing.value
        XCTAssertEqual(mailbox.notice?.text, "Couldn’t undo: the mail server didn’t answer in time.")
        XCTAssertEqual(mailbox.notice?.undo, notice.undo)
        XCTAssertEqual(mailbox.issue, "Couldn’t delete — the server refused it")
    }

    /// A message read for its moment is marked read where it is unread, whether or not the list holds it, and never in
    /// a read-only run.
    func testAMessageReadForItsMomentIsMarkedReadOnce() async {
        let core = Fixture.server(rows: Self.rows)
        let mailbox = await window(core)
        await mailbox.markOpenedRead(MailCopy(Self.rows[0]))
        await mailbox.markOpenedRead(MailCopy(Self.rows[1]))
        XCTAssertEqual(core.commands, [.opened(rows: [MailCopy(Self.rows[0]).alone])])
        XCTAssertEqual(core.sought, [], "the list knew")

        let away = Fixture.row(9, folder: "Archive", unread: true)
        core.lists { _ in FakeCore.Listed([away]) }
        await mailbox.markOpenedRead(MailCopy(away))
        XCTAssertEqual(core.sought, [FakeCore.Sought(account: Fixture.ada, folder: "Archive", uid: 9, key: 9)])
        XCTAssertEqual(core.commands.count, 2)

        core.on("GET", API.Get.Digest.path, Fixture.digest(readOnly: true))
        await mailbox.markOpenedRead(MailCopy(away))
        XCTAssertEqual(core.commands.count, 2, "a read-only run marks nothing")
    }

    // MARK: What is heard

    func testAChangeAndAStreamOpenedAgainReadTheListAgain() async {
        let core = Fixture.server(rows: Self.rows)
        let mailbox = await window(core)
        mailbox.heard(CoreEvent(id: "1", name: "outbox", data: "{}"))
        XCTAssertEqual(core.listReads, 1)
        core.lists { _ in FakeCore.Listed(Array(Self.rows.dropFirst())) }
        mailbox.heard(CoreEvent(id: "2", name: "flags-changed", data: "{}"))
        await until { mailbox.list?.total == 3 }
        core.lists { _ in FakeCore.Listed(Self.rows) }
        mailbox.heard(CoreEvent(id: "3", name: "hello", data: "{}"))
        await until { mailbox.list?.total == 4 }
        XCTAssertNil(mailbox.notice)
    }

    /// A mail server's refusal can be heard before the core's own answer to the filing: the row is back once both are,
    /// and so it is where the refusal comes after.
    func testARefusalByTheMailServerIsSaidAndItsRowIsBackWhicheverComesFirst() async {
        for refusalFirst in [true, false] {
            let core = Fixture.server(rows: Self.rows), gate = Gate(shut: refusalFirst)
            let mailbox = await window(core)
            core.runs { command in
                await gate.passes()
                return FakeCore.wentWell(command)
            }
            let refusal = CoreEvent(id: "4", name: "commands-changed",
                                    data: #"{"given_back": {"op": "archive", "why": "refused"}}"#)
            let filing = Task { await mailbox.file(.archive, Self.rows[1]) }
            await until { core.commands.count == 1 }
            if refusalFirst {
                mailbox.heard(refusal)
                XCTAssertEqual(mailbox.notice?.text, "Couldn’t archive — the server refused it")
                gate.open()
                await filing.value
            } else {
                await filing.value
                mailbox.heard(refusal)
                XCTAssertEqual(mailbox.notice?.text, "Couldn’t archive — the server refused it")
                XCTAssertEqual(mailbox.notice?.refused, true)
                XCTAssertNil(mailbox.notice?.undo)
            }
            await until { mailbox.list?.total == 4 }
        }
    }
}
