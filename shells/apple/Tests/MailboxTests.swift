import Foundation
import SwiftUI
import XCTest

/// The mailbox's words, places and rows say what the page says of them.
final class MailboxWordsTests: XCTestCase {
    func testFilingIsToldInThePagesWords() {
        /// How many messages it took, how many stayed, and how many of its rows there was nothing left of.
        func took(_ count: UInt32, stayed: UInt32 = 0, gone: UInt32 = 0) -> CommandDone {
            var done = FakeCore.wentWell(.file(verb: .archive, rows: []))
            (done.count, done.failed, done.partial, done.rowsFailed) = (count, stayed, stayed > 0, gone)
            return done
        }
        XCTAssertEqual(Words.filed("Archived", took(1)), "Archived")
        XCTAssertEqual(Words.filed("Archived", took(3)), "Archived 3 messages")
        XCTAssertEqual(Words.filed("Moved", took(2, stayed: 1), to: "Archive"),
                       "Moved 2 of 3 to Archive — the rest stayed")
        XCTAssertEqual(Words.rows("Moved", 3, took(7), to: "Receipts"), "Moved 3 to Receipts", "it counts the rows")
        XCTAssertEqual(Words.rows("Archived", 3, took(5, gone: 1)), "Archived 2, 1 failed")
        XCTAssertEqual(Words.rows("Archived", 3, took(6, stayed: 1)), "Archived 3 — some messages stayed")
    }

    func testAListIsCountedAsItsHeadCountsIt() {
        XCTAssertEqual(Words.count(1, more: false, noun: "message"), "1 message")
        XCTAssertEqual(Words.count(1, more: true, noun: "result"), "1+ results")
        XCTAssertEqual(Words.count(0, more: false, noun: "conversation"), "0 conversations")
    }

    func testASenderAndAFileAreSaidShortly() {
        XCTAssertEqual(Words.sender(count: 12, replied: 3, firstAgo: "2y"), "12 emails · replied 3× · first 2y ago")
        XCTAssertEqual(Words.sender(count: 1, replied: 0, firstAgo: "3d"), "1 email · replied 0× · first 3d ago")
        XCTAssertEqual(Words.sender(count: 2, replied: 0, firstAgo: nil), "2 emails · replied 0×")
        XCTAssertEqual(Words.size(0), "")
        XCTAssertEqual(Words.size(512), "512 B")
        XCTAssertEqual(Words.size(2048), "2 KB")
        XCTAssertEqual(Words.size(3_670_016), "3.5 MB")
        XCTAssertEqual(Words.short("ada@example.test"), "ada")
    }

    func testAPersonIsCalledByTheirFirstNameAndAnOrganisationWhole() {
        let people = [("Lin Mori", "lin@example.test"), ("Renée Lefèvre", "renee@atelier.example.test"),
                      ("Ivo Brandt", "ivo@harbor.example.test"), ("Grace Hopper", "grace.hopper@example.test"),
                      ("Ren Takeda", "rtakeda@example.test"), ("Ren Takeda", "takeda.r@example.test")]
        for (name, address) in people {
            XCTAssertEqual(Words.calling(name, address: address), String(name.split(separator: " ")[0]), name)
        }
        let organisations = [("Parcel Service", "tracking@parcels.example.test"),
                             ("Prize Desk", "winner@prizes.example.test"), ("Café Lumière", "hello@cafe.example.test"),
                             ("Old Mailer", "legacy@mailer.example.test"), ("Spindle Deals", "deals@spindle.example.test"),
                             ("The Weekly Loom", "news@loom.example.test"), ("Thimble & Co", "orders@thimble.example.test"),
                             ("Build Bot", "noreply@ci.example.test"), ("Example Bank", "alerts@bank.example.test"),
                             ("Riverside School", "school@example.test"), ("Northwind Traders", "sales@example.test"),
                             ("Takeda, Ren", "ren@example.test"), ("Guild Gazette", "gazette@example.test"),
                             ("Guild Gazette", "gazette@guild.example.test")]
        for (name, address) in organisations {
            XCTAssertEqual(Words.calling(name, address: address), name, "\(name) is said whole")
        }
        // The last name alone in the address is no sign of a person, as gazette@ for "Guild Gazette" isn't: said whole.
        XCTAssertEqual(Words.calling("Ren Takeda", address: "takeda@example.test"), "Ren Takeda")
        XCTAssertEqual(Words.calling("Ren Takeda"), "Ren", "with no address, a person's name by its shape")
        XCTAssertEqual(Words.calling("Parcel Service"), "Parcel Service")
        XCTAssertEqual(Words.calling("Lin"), "Lin")
        XCTAssertNil(Words.calling("ren@example.test", address: "ren@example.test"), "an address is no name")
        XCTAssertNil(Words.calling("  ", address: nil))

        // Where the window says it short.
        let parcel = ("Parcel Service", "tracking@parcels.example.test")
        XCTAssertEqual(SummaryCard.foot(parcel.0, address: parcel.1),
                       "Not Parcel Service’s words — the message is the source.")
        XCTAssertEqual(ReplyBoxWords(name: parcel.0, address: parcel.1, following: false).placeholder,
                       "Reply to Parcel Service…")
        XCTAssertEqual(ComposerForm.heading(.reply, to: [Recipient("Parcel Service <tracking@parcels.example.test>")]),
                       "Reply to Parcel Service")
        XCTAssertEqual(ContactCard.heading(API.ContactCard(accounts: [], addr: parcel.1, count: 1, known: false,
                                                           name: parcel.0, ok: true, recent: [], replied: 0)),
                       "About Parcel Service")
        XCTAssertEqual(SummaryCard.foot("Lin Mori", address: "lin@example.test"),
                       "Not Lin’s words — the message is the source.")
        let gazette = ("Guild Gazette", "gazette@example.test")
        XCTAssertEqual(ReplyBoxWords(name: gazette.0, address: gazette.1, following: false).placeholder,
                       "Reply to Guild Gazette…")
        XCTAssertEqual(ComposerForm.heading(.reply, to: [Recipient("Guild Gazette <gazette@example.test>")]),
                       "Reply to Guild Gazette")
    }

    func testAFolderIsNamedByItsRole() {
        XCTAssertEqual(Words.role(Fixture.folder("INBOX", role: "inbox")), "Inbox")
        XCTAssertEqual(Words.role(Fixture.folder("[Gmail]/All Mail", role: "all")), "All mail")
        XCTAssertEqual(Words.role(Fixture.folder("Receipts", role: "custom")), "Receipts")
    }

    func testAMonogramIsTheNamesCapitalsAndAHueTheAddressAlwaysGets() {
        XCTAssertEqual(Monogram.initials(name: "Library of Ash Hollow", address: nil), "LA")
        XCTAssertEqual(Monogram.initials(name: "grace hopper", address: nil), "GH")
        XCTAssertEqual(Monogram.initials(name: "Zoë Ångström", address: nil), "ZÅ")
        XCTAssertEqual(Monogram.initials(name: "ada@example.test", address: "ada@example.test"), "A")
        XCTAssertEqual(Monogram.initials(name: nil, address: "7up@example.test"), "7")
        XCTAssertEqual(Monogram.hue("ada@example.test"), Monogram.hue("ada@example.test"))
        XCTAssert((0..<360).contains(Monogram.hue("ada@example.test")))
    }
}

final class MailboxPlacesTests: XCTestCase {
    func testAPlaceSaysItsAccountAndWhetherItIsAnInbox() {
        XCTAssertTrue(Place.allInboxes.isInbox)
        XCTAssertTrue(Place.folder(account: Fixture.ada, folder: "INBOX").isInbox)
        XCTAssertFalse(Place.folder(account: Fixture.ada, folder: "Archive").isInbox)
        XCTAssertFalse(Place.virtual(.snoozed, account: nil).isInbox)
        XCTAssertEqual(Place.virtual(.waiting, account: Fixture.ada).account, Fixture.ada)
        XCTAssertNil(Place.search(Search(q: "x")).account, "a search from no account is every account's")
        XCTAssertEqual(Place.search(Search(q: "x", account: Fixture.work)).account, Fixture.work)
        XCTAssertFalse(Place.folder(account: Fixture.ada, folder: "INBOX").showsAccount, "one account's folder needs no account")
        XCTAssertTrue(Place.allInboxes.showsAccount)
    }

    func testAPlaceIsTitledAsThePageTitlesIt() {
        XCTAssertEqual(Place.allInboxes.title(folders: []), "Inbox")
        XCTAssertEqual(Place.folder(account: Fixture.ada, folder: "Receipts").title(folders: Fixture.adaFolders), "Receipts")
        XCTAssertEqual(Place.virtual(.replyLater, account: nil).title(folders: []), "Reply later")
        // As the rail names it (the servers' view, "Paper trail"), not a second way.
        XCTAssertEqual(Place.search(Search(q: "x", lane: .papertrail)).title(folders: []), "Paper trail")
        XCTAssertEqual(Place.documents.title(folders: []), "Documents")
    }

    /// The paper trail with no receipts says none yet; once its last receipt is filed or deleted, it had some, so it
    /// says what the page's emptied places say. Feed says it is clear either way.
    @MainActor
    func testThePaperTrailEmptiedSaysNothingIsLeftNotNoneYet() async {
        XCTAssertEqual(Words.emptyLane(.papertrail, emptied: false), "No receipts or invoices yet.")
        XCTAssertEqual(Words.emptyLane(.papertrail, emptied: true), "Nothing left here.")
        XCTAssertEqual(Words.emptyLane(.feed, emptied: true), "Your Feed is clear — no newsletters waiting.")

        let server = FakeCore(), receipts = Locked<[MessageRow]>([])
        server.lists { _ in FakeCore.Listed(receipts.value) }
        let trail = MailList.search(q: "category:receipt", account: nil, thread: nil, lane: .papertrail)
        let none = LaneModel(.papertrail, list: trail, calls: server)
        none.refresh()
        await until { none.loaded }
        XCTAssertFalse(none.emptied, "never had any: none yet")

        receipts.value = [Fixture.hit(41, subject: "Your receipt")]
        let lane = LaneModel(.papertrail, list: trail, calls: server)
        lane.refresh()
        await until { !lane.hits.isEmpty }
        XCTAssertFalse(lane.emptied)
        receipts.value = []
        lane.refresh()
        await until { lane.hits.isEmpty }
        XCTAssertTrue(lane.emptied, "its last receipt went")
        receipts.value = [Fixture.hit(42, subject: "Another receipt")]
        lane.refresh()
        await until { !lane.hits.isEmpty }
        XCTAssertFalse(lane.emptied)
    }

    func testSnoozedIsListedEmptyAndTheOthersOnlyWithSomethingIn() {
        XCTAssertTrue(VirtualFolder.snoozed.shown(count: 0))
        XCTAssertFalse(VirtualFolder.muted.shown(count: 0))
        XCTAssertTrue(VirtualFolder.waiting.shown(count: 2))
        XCTAssertEqual(VirtualFolder.waiting.count(muted: 1, replylater: 2, snoozed: 3, waiting: 4), 4)
    }

    func testALabelAndAViewAreSearchesInThePagesGrammar() {
        XCTAssertEqual(labelQuery("Travel"), #"label:"Travel""#)
        XCTAssertEqual(labelQuery(#"Say "hi" \ there"#), #"label:"Say \"hi\" \\ there""#)
        let view = API.ListedView(builtin: true, dynamic: "last7", id: "__last7__", name: "Last 7 days", q: "__LAST7__")
        let now = ISO8601DateFormatter().date(from: "2026-11-15T12:00:00Z")!
        XCTAssertEqual(viewQuery(view, now: now), "after:2026-11-08")
        XCTAssertEqual(MailLane(view: "__lane_feed__"), .feed)
        XCTAssertNil(MailLane(view: "v1"))
    }

    func testATabIsHeldAsTheViewsOwnTab() {
        XCTAssertEqual(InboxTab.allCases.map(\.only), [.needsYou, .everything, .unread])
    }
}

final class MailboxRowsTests: XCTestCase {
    func testARowNamesItsCopyAndItsGistIsTheSnippetWithNoSummary() {
        var row = Fixture.hit(7, subject: "Your receipt")
        row.uid = 70
        XCTAssertEqual(MailCopy(row), MailCopy(key: 7, folder: "INBOX", uid: 70, account: Fixture.ada))
        XCTAssertEqual(row.gist, "Thanks for your order.", "with no summary the snippet is the gist")
        row.summary = "The shop has your order."
        XCTAssertEqual(row.gist, "The shop has your order.")
    }

    /// A command names a row with the conversation it stands for, so all of it files. The core says which rows stand
    /// for one, a draft's never, and a person who lists messages has each for itself alone.
    @MainActor
    func testAConversationFilesWholeButADraftNever() async {
        let mailbox = Mailbox(), row = Fixture.row(1, count: 3), copy = MailCopy(row)
        XCTAssertEqual(mailbox.name(row), copy.whole("t1"))
        XCTAssertEqual(mailbox.name(Fixture.row(1, count: 1)), copy.alone)
        var draft = row
        (draft.folder, draft.whole) = ("Drafts", false)
        XCTAssertEqual(mailbox.name(draft), MailCopy(draft).alone)
        XCTAssertEqual(row.conversationCount, 3)
        XCTAssertNil(Fixture.row(1).conversationCount)

        mailbox.standIn = Fixture.server(grouped: false)
        await mailbox.readPreferences()
        XCTAssertEqual(mailbox.name(row), copy.alone)
    }

    func testJunkIsTaggedWithItsBucket() {
        XCTAssertEqual(Fixture.row(1, junk: true).junkTag, "promo")
        XCTAssertNil(Fixture.row(1).junkTag)
    }
}

/// The palette's match and the Paper Trail's money read as the page's do (lib/fuzzy.test.ts, discovery/model.test.ts).
final class MailboxDiscoveryTests: XCTestCase {
    func testTheLettersMatchInOrderPreferringARunAndAWordsStart() throws {
        XCTAssertNotNil(Fuzzy.score("arc", "Archive"))
        XCTAssertNil(Fuzzy.score("cra", "Archive"))
        XCTAssertEqual(Fuzzy.score("", "Archive"), 0)
        XCTAssertGreaterThan(try XCTUnwrap(Fuzzy.score("ad", "Ada / Inbox")), try XCTUnwrap(Fuzzy.score("ad", "Bread")))
        XCTAssertGreaterThan(try XCTUnwrap(Fuzzy.score("inb", "Ada / Inbox")), try XCTUnwrap(Fuzzy.score("inb", "Ada in my bag")))
        XCTAssertGreaterThan(try XCTUnwrap(Fuzzy.score("star", "Star")), try XCTUnwrap(Fuzzy.score("star", "Star this one")))
    }

    func testRankingKeepsTheOrderWithNoQueryAndDropsWhatDoesntMatch() {
        let entries = ["Mark junk", "Archive", "Undo last action"]
        XCTAssertEqual(Fuzzy.rank("", entries, label: { $0 }), entries)
        XCTAssertEqual(Fuzzy.rank("a", entries, label: { $0 }).first, "Archive")
        XCTAssertEqual(Fuzzy.rank("arch", entries, label: { $0 }), ["Archive"])
    }

    func testMoneyReadsEitherWayOfWritingIt() {
        let cases: [(String, String, Double)] = [
            ("$1,234.50", "$", 1234.5), ("€1.234,50", "€", 1234.5), ("£12,50", "£", 12.5), ("1,234 USD", "$", 1234),
            ("99.00 EGP", "E£", 99), ("45 chf", "CHF", 45),
        ]
        for (text, currency, value) in cases {
            let read = Ledger.parse(text)
            XCTAssertEqual(read.currency, currency, text)
            XCTAssertEqual(read.value, value, text)
        }
        XCTAssertEqual(Ledger.amount(subject: "Paid $12.00", snippet: "Tax $2.00, total $14.00"), Ledger.Amount(currency: "$", value: 14))
        XCTAssertNil(Ledger.amount(subject: "Your order 1042", snippet: "shipped today"))
        XCTAssertTrue(Ledger.isRefund("Your refund is on its way"))
        XCTAssertTrue(Ledger.isRefund("Credit note 22"))
        XCTAssertFalse(Ledger.isRefund("Refundable deposit"))
        XCTAssertEqual(Ledger.money("$", -3.5, locale: Locale(identifier: "en_US")), "−$3.50")
        XCTAssertEqual(Ledger.monthName("2026-03"), "March 2026")
        XCTAssertEqual(Ledger.monthName(""), "Undated")
    }

    func testTheLedgerGroupsByMonthWithASubtotalForEachCurrency() {
        let hits = [Fixture.hit(1, subject: "Paid $20.00"), Fixture.hit(2, subject: "Refund of $5.00"),
                    Fixture.hit(3, subject: "Paid €10.00"), Fixture.hit(4, subject: "No amount"),
                    Fixture.hit(5, subject: "Paid $1.50", day: "2026-10-30")]
        let months = Ledger.months(hits)
        XCTAssertEqual(months.map(\.yearMonth), ["2026-11", "2026-10"])
        XCTAssertEqual(months[0].lines.map(\.shown), [20, -5, 10, nil])
        XCTAssertEqual(months[0].totals.map(\.currency), ["$", "€"])
        XCTAssertEqual(months[0].totals.map(\.value), [15, 10])
        XCTAssertEqual(months[1].totals.map(\.value), [1.5])
        XCTAssertTrue(Ledger.months([]).isEmpty)
    }

    /// A receipt is in the month it came in by the clock here: a night's last hour in one zone is the next month in
    /// another.
    func testAReceiptIsInTheMonthItCameInHere() throws {
        // 31 October 2026, 23:30 in London.
        let late = Fixture.row(1, subject: "Paid $20.00", date: 1_793_489_400)
        for (zone, month) in [("Europe/London", "2026-10"), ("Europe/Zurich", "2026-11")] {
            let here = try XCTUnwrap(TimeZone(identifier: zone))
            XCTAssertEqual(Ledger.months([late], in: here).map(\.yearMonth), [month], zone)
        }
    }
}

/// Each place shows the list the page holds for it (`heldListOf` in data.ts).
final class MailboxListsTests: XCTestCase {
    private func held(_ place: Place, tab: InboxTab = .needs, scope: API.SearchScope = .account) -> MailList? {
        Lists.held(place, grouped: true, scope: scope, tab: tab)
    }

    func testAnInboxIsHeldToItsTabAndAnyOtherFolderWhole() {
        XCTAssertEqual(held(.allInboxes), .inboxes(grouped: true, only: .needsYou))
        XCTAssertEqual(held(.folder(account: Fixture.ada, folder: "INBOX"), tab: .unread),
                       .folder(account: Fixture.ada, folder: "INBOX", grouped: true, only: .unread))
        XCTAssertEqual(held(.allInboxes, tab: .all), .inboxes(grouped: true, only: .everything),
                       "Everything is a tab too, which counts the others")
        XCTAssertEqual(held(.folder(account: Fixture.ada, folder: "Archive")),
                       .folder(account: Fixture.ada, folder: "Archive", grouped: true, only: nil))
    }

    func testAViewThatIsntAFolderIsHeldOverItsAccountOrEveryOne() {
        XCTAssertEqual(held(.virtual(.snoozed, account: Fixture.ada)), .snoozed(account: Fixture.ada))
        XCTAssertEqual(VirtualFolder.allCases.map { held(.virtual($0, account: nil)) }, [
            .replyLater(account: nil), .waiting(account: nil), .snoozed(account: nil), .muted(account: nil),
        ])
    }

    /// The Inbox's tabs and a search hold the copy open in the reader as they hear a change, so a message read from
    /// `is:unread` stays until the reader moves on; no other list does.
    func testATabAndASearchHoldTheCopyOpenAndNoOtherList() throws {
        XCTAssertTrue(try XCTUnwrap(held(.search(Search(q: "is:unread")))).holdsOpen)
        XCTAssertFalse(try XCTUnwrap(held(.folder(account: Fixture.ada, folder: "Archive"))).holdsOpen)
        XCTAssertFalse(try XCTUnwrap(held(.virtual(.waiting, account: nil))).holdsOpen)
        XCTAssertTrue(try XCTUnwrap(held(.folder(account: Fixture.ada, folder: "INBOX"), tab: .unread)).holdsOpen)
    }

    func testASearchIsHeldInTheScopeItAsksAndAConversationsInItsAccount() {
        let mine = Search(q: "invoice", account: Fixture.ada)
        let every = MailList.search(q: "invoice", account: nil, thread: nil, lane: nil)
        XCTAssertEqual(held(.search(mine)), .search(q: "invoice", account: Fixture.ada, thread: nil, lane: nil))
        XCTAssertEqual(held(.search(mine), scope: .all), every)
        XCTAssertEqual(held(.search(Search(q: "invoice"))), every, "asked from no account: every one")
        XCTAssertEqual(held(.search(Search(q: "", account: Fixture.ada, thread: "t1")), scope: .all),
                       .search(q: "", account: Fixture.ada, thread: "t1", lane: nil))
        XCTAssertEqual(held(.search(Search(q: "category:receipt", lane: .papertrail))),
                       .search(q: "category:receipt", account: nil, thread: nil, lane: .papertrail),
                       "a lane is asked for by name")
        XCTAssertNil(held(.documents))
        XCTAssertNil(held(.desk(.brief)))
    }
}

/// Each verb is one of the core's commands, whatever it is about: a message, a conversation or every row marked. How
/// it went is told in the page's words, a refusal with the core's reason, and Undo names the group the core gave it.
@MainActor
final class MailboxVerbsTests: XCTestCase {
    private func opened(_ server: FakeCore,
                        place: Place = .folder(account: Fixture.ada, folder: "INBOX")) async -> MailApp
    {
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        app.place = place
        await until { app.list?.row(at: 0) != nil }
        return app
    }

    /// How the list on screen was last read: opened, or told that it may have changed.
    private func lastRead(_ server: FakeCore) -> FakeCore.ListCall? {
        server.listCalls.last { $0 != .close }
    }

    func testACopyIsInTrashByItsFoldersRoleOnItsOwnAccount() async {
        let app = await opened(Fixture.server())
        let mailbox = app.mailbox
        XCTAssertTrue(mailbox.inTrash(MailCopy(key: 1, folder: "Trash", uid: 1, account: Fixture.ada)))
        XCTAssertTrue(mailbox.inTrash(MailCopy(key: 1, folder: "[Gmail]/Trash", uid: 1, account: Fixture.work)))
        XCTAssertFalse(mailbox.inTrash(MailCopy(key: 1, folder: "INBOX", uid: 1, account: Fixture.ada)))
        XCTAssertFalse(mailbox.inTrash(MailCopy(key: 1, folder: "Trash", uid: 1, account: Fixture.work)),
                       "a name is only Trash where its account says so")
    }

    func testOneMessageFilesAndTheReaderMovesOnToTheNext() async throws {
        let server = Fixture.server(grouped: false)
        let app = await opened(server)
        let mailbox = app.mailbox
        mailbox.chose([try XCTUnwrap(app.list?.row(at: 0))])
        let open = try XCTUnwrap(app.selection.copy)
        XCTAssertEqual(open.key, 1)
        await mailbox.fileNow(.archive)
        XCTAssertEqual(server.commands, [.file(verb: .archive, rows: [open.alone])])
        XCTAssertEqual(mailbox.toast?.text, "Archived")
        XCTAssertEqual(mailbox.toast?.undo, Undoable(name: "Archive", group: "command:1"),
                       "the core said it can be undone")
        XCTAssertEqual(app.selection.copy?.key, 2, "the reader moves on to the next row")
    }

    /// A draft saved or a message sent has the list on screen hear a change, as the page's does: the core stores the new
    /// copy itself, so nothing opens the list again for it.
    func testMailWrittenHasTheListHearAChangeAndOpensNothingAgain() async {
        let server = Fixture.server(grouped: false)
        let app = await opened(server)
        let read = server.listReads
        app.mailbox.mailWritten()
        await until { server.listReads == read + 1 }
        XCTAssertEqual(lastRead(server), .hear())
    }

    /// A list whose folder couldn't be read opens again for what a person wrote, which tries the read once more, and not
    /// for what the event stream says, or it would be asked again for as long as its server says no.
    func testMailWrittenOpensAgainAListWhoseFolderCouldntBeRead() async {
        let server = Fixture.server(grouped: false)
        server.lists { _ in FakeCore.Listed([], sync: .failed) }
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.place = .folder(account: Fixture.ada, folder: "Drafts")
        await until { app.list?.facts.sync == .failed }
        let read = server.listReads
        app.heard(CoreEvent(id: "1", name: "flags-changed", data: "{}"))
        await until { server.listReads == read + 1 }
        XCTAssertEqual(lastRead(server), .hear())
        app.mailbox.mailWritten()
        await until { server.listReads == read + 2 }
        let drafts = MailList.folder(account: Fixture.ada, folder: "Drafts", grouped: false, only: nil)
        XCTAssertEqual(lastRead(server), .open(drafts, shown: .rows(0, MailListModel.firstShown)))
    }

    /// A message opened from the Unread tab keeps its row once it is read: the tab's view holds the copy open in the
    /// reader where it stands as it hears the change. Once the reader moves on, the next change heard lets it go.
    func testAMessageOpenedFromTheUnreadTabStaysUntilTheReaderMovesOn() async throws {
        let inbox = Locked((1...5).map { Fixture.row($0, unread: true) })
        let server = Fixture.server(grouped: false)
        server.lists { _ in FakeCore.Listed(inbox.value) }
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.mailbox.tab = .unread
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        await until { app.list?.total == 5 }
        let list = try XCTUnwrap(app.list)
        func hear(_ id: String) async {
            var read = false
            list.onceRead = { read = true }
            app.heard(CoreEvent(id: id, name: "flags-changed", data: "{}"))
            await until { read }
        }

        let first = try XCTUnwrap(list.row(at: 0))
        app.mailbox.chose([first])
        inbox.change { $0[0].unread = false }
        await hear("1")
        XCTAssertEqual(list.total, 5, "read, it stays while it is open")
        XCTAssertEqual(list.position(of: MailCopy(first)), 0)
        XCTAssertEqual(app.mailbox.facts.counts?.unread, 4, "the tab counts it read")

        app.mailbox.chose([try XCTUnwrap(list.row(at: 1))])
        await hear("2")
        XCTAssertEqual(list.total, 4, "the reader moved on: it leaves the tab")
        XCTAssertNil(list.position(of: MailCopy(first)))
    }

    /// The gate and the paper trail are pages across the window only while no message is open: arriving at one closes
    /// the message left open in the place before, which would otherwise keep it in the list's room beside that message.
    /// A place with a list of its own beside the pane, a lane among them, leaves the message open as before.
    func testAPageAcrossTheWindowClosesTheMessageLeftOpenWhereAListKeepsIt() async throws {
        let app = await opened(Fixture.server(grouped: false))
        let mailbox = app.mailbox
        let inbox = Place.folder(account: Fixture.ada, folder: "INBOX")
        func openTheFirst() async throws {
            app.place = inbox
            await until { app.list?.row(at: 0) != nil }
            mailbox.chose([try XCTUnwrap(app.list?.row(at: 0))])
            XCTAssertNotNil(app.selection.copy)
        }
        for page in [Place.desk(.screener(account: Fixture.ada)),
                     .search(Search(q: "category:receipt", lane: .papertrail))] {
            try await openTheFirst()
            app.place = page
            XCTAssertNil(app.selection.copy, "\(page) spans the window")
        }
        try await openTheFirst()
        let open = app.selection.copy
        app.place = .search(Search(q: "category:newsletter", lane: .feed))
        XCTAssertEqual(app.selection.copy, open, "a lane's list stands beside the pane: the message stays")
        XCTAssertNil(app.list, "a lane reads its own")
    }

    func testAConversationFilesWhole() async throws {
        let server = Fixture.server()
        server.comesTo { $0.count = 3 }
        let app = await opened(server)
        let conversation = try XCTUnwrap(app.list?.row(at: 1))
        await app.mailbox.fileNow(.trash, rows: [conversation])
        XCTAssertEqual(server.commands, [.file(verb: .trash, rows: [MailCopy(conversation).whole("t2")])])
        XCTAssertEqual(app.mailbox.toast?.text, "Trashed 3 messages")
    }

    func testManyRowsFileAsOneCommandUnderOneUndo() async throws {
        let rows = (1...1200).map { Fixture.row($0) }
        let server = Fixture.server(rows: rows, grouped: false)
        server.comesTo { ($0.count, $0.rowsFailed) = (3000, 2) }
        let app = await opened(server)
        await app.mailbox.fileNow(.archive, rows: rows)
        XCTAssertEqual(server.commands, [.file(verb: .archive, rows: rows.map { MailCopy($0).alone })])
        XCTAssertEqual(app.mailbox.toast?.undo, Undoable(name: "Archive", group: "command:1"),
                       "one Undo reverses all of it")
        XCTAssertEqual(app.mailbox.toast?.text, "Archived 1198, 2 failed", "it counts the rows, not their messages")
    }

    /// A link in the run of a sentence (the empty Inbox tab's "in Everything.") takes no more room than its words, so
    /// no space stands before the full stop after it; one on a line of its own keeps room at its sides.
    func testALinkInASentenceKeepsNoRoomAtItsSides() {
        func width(_ view: some View) -> CGFloat { NSHostingView(rootView: view.meadowLight(.day)).fittingSize.width }
        let words = width(Text("Everything").font(.meadow(.ui, 12.5, .bold)).underline())
        let inline = width(Button("Everything") {}.meadowLink(inline: true))
        let alone = width(Button("Everything") {}.meadowLink())
        XCTAssertEqual(inline, words, accuracy: 0.5)
        XCTAssertEqual(alone, words + 8, accuracy: 0.5)
    }

    func testTheBulkBarsRestoreAndSnoozeTakeEveryRowChosenHeldOrNot() async throws {
        let rows = (1...450).map { Fixture.row($0, folder: "Trash") }
        let server = Fixture.server(rows: rows, grouped: false)
        let app = await opened(server, place: .folder(account: Fixture.ada, folder: "Trash"))
        let mailbox = app.mailbox
        // Select All in a long list: the rows held, and the positions its view holds none of.
        mailbox.chose((0..<100).compactMap { app.list?.row(at: $0) }, unheld: IndexSet(100..<450))
        XCTAssertEqual(mailbox.chosenRows.count + mailbox.unheld.count, 450, "the bulk bar says 450 selected")
        await until { mailbox.unheld.isEmpty }
        XCTAssertEqual(mailbox.chosenRows, rows, "each a row, once they have been read")
        var snoozed: [MessageRow] = []
        mailbox.snoozes = { snoozed = $0 }
        mailbox.snoozeChosen()
        await until { !snoozed.isEmpty }
        XCTAssertEqual(snoozed, rows)
        mailbox.restore()
        await until { !server.commands.isEmpty }
        XCTAssertEqual(server.commands, [.move(to: "INBOX", rows: rows.map { MailCopy($0).alone })])
    }

    /// Select All in a long list, then Snooze or Mute: every row chosen goes, each named as its list shows it, a
    /// conversation's for all of it, whether or not the window holds the row.
    func testSnoozeAndMuteAfterSelectAllNameEveryRowAsItsListShowsIt() async throws {
        let rows = (1...450).map { Fixture.row($0, count: $0.isMultiple(of: 50) ? 3 : nil) }
        let names = rows.map { $0.whole ? MailCopy($0).whole($0.thread) : MailCopy($0).alone }
        let server = Fixture.server(rows: rows)
        let app = await opened(server), mailbox = app.mailbox, desk = Desk()
        desk.use(app, calls: server)
        func chooseAll() async {
            await until { app.list?.leaving.isEmpty == true && app.list?.row(at: 99) != nil }
            XCTAssertNil(app.list?.row(at: 399), "a conversation the window doesn't hold")
            mailbox.chose((0..<100).compactMap { app.list?.row(at: $0) }, unheld: IndexSet(100..<450))
        }

        func nothingIsMarked(after verb: String) {
            XCTAssertEqual(mailbox.marked, [], verb)
            XCTAssertTrue(mailbox.unheld.isEmpty, "\(verb): no place is still marked, where other mail stands now")
            XCTAssertFalse(mailbox.marking, verb)
        }

        await chooseAll()
        let custom = await desk.attention.about(mailbox.marked).copies
        XCTAssertEqual(custom, rows.map(MailCopy.init), "a time of one's own is asked for every one")
        desk.askWhen(mailbox.marked)
        await until { desk.sheet != nil }
        guard case .snoozeUntil(let copies, _)? = desk.sheet else { return XCTFail("nothing asks when") }
        await desk.attention.snooze(copies, .preset(.tomorrow))
        XCTAssertEqual(server.commands, [.snooze(rows: names, when: .preset(.tomorrow))])
        nothingIsMarked(after: "Snooze")

        await chooseAll()
        await desk.attention.mute(mailbox.marked)
        XCTAssertEqual(server.commands.last, .mute(rows: names))
        nothingIsMarked(after: "Mute")

        await chooseAll()
        await mailbox.fileNow(.archive)
        XCTAssertEqual(server.commands.last, .file(verb: .archive, rows: names))
        nothingIsMarked(after: "Archive")
    }

    /// Rows marked are of the list they were marked in: another folder's, or another tab's, begins with none, so no
    /// verb there takes what stands at the same places.
    func testMarksGoWithTheListTheyWereMadeIn() async throws {
        let server = Fixture.server(rows: (1...450).map { Fixture.row($0, unread: $0 < 20) }, grouped: false)
        let app = await opened(server), mailbox = app.mailbox
        for go in [{ mailbox.tab = .unread }, { app.place = .folder(account: Fixture.ada, folder: "Archive") }] {
            await until { app.list?.row(at: 0) != nil }
            mailbox.chose((0..<10).compactMap { app.list?.row(at: $0) }, unheld: IndexSet(10..<19))
            XCTAssertTrue(mailbox.marking)
            go()
            XCTAssertFalse(mailbox.marking)
            XCTAssertEqual(mailbox.marked, [])
            await mailbox.fileNow(.trash)
            XCTAssertEqual(mailbox.toast?.text, "Choose a message first")
        }
        XCTAssertEqual(server.commands, [])
    }

    /// Marks past the rows the window holds are read as they are made, so each stays the message it was marked as
    /// however the list changes after: rows read off a tab, new mail above them, one filed from another client. No verb
    /// takes what stands at their places since.
    func testMarksStayTheMessagesTheyWereMadeOnAsTheListChanges() async throws {
        let rows = (1...450).map { Fixture.row($0, unread: true) }, listed = Locked(rows)
        let server = Fixture.server(rows: rows, grouped: false)
        server.lists { _ in FakeCore.Listed(listed.value) }
        let app = await opened(server), mailbox = app.mailbox, desk = Desk()
        desk.use(app, calls: server)
        app.mailbox.tab = .unread
        await until { app.list?.row(at: 0) != nil }
        mailbox.chose((0..<100).compactMap { app.list?.row(at: $0) }, unheld: IndexSet(100..<300))
        await until { mailbox.unheld.isEmpty }
        let marked = rows.prefix(300).map { MailCopy($0).alone }

        await mailbox.setSeenNow(true)
        listed.value = [Fixture.row(900, unread: true)] + rows.dropFirst(300)
        app.list?.refresh()
        await until { app.list?.total == 151 }
        desk.askWhen(mailbox.marked)
        await until { desk.sheet != nil }
        guard case .snoozeUntil(let copies, _)? = desk.sheet else { return XCTFail("nothing asks when") }
        XCTAssertEqual(copies.map(\.alone), marked)
        await mailbox.fileNow(.trash)
        XCTAssertEqual(server.commands, [.flag(flag: .seen, on: true, rows: marked), .file(verb: .trash, rows: marked)])
        XCTAssertFalse(mailbox.marking)
    }

    /// Where the list changes before the rows marked past those held have been read, their places are let go: the bulk
    /// bar counts the rows it holds, and a verb takes no other.
    func testPlacesMarkedInAListThatChangedMeanwhileAreLetGo() async throws {
        let rows = (1...450).map { Fixture.row($0) }, listed = Locked(rows), gate = Gate(shut: false)
        let server = Fixture.server(rows: rows, grouped: false)
        server.lists { _ in
            await gate.passes()
            return FakeCore.Listed(listed.value)
        }
        let app = await opened(server), mailbox = app.mailbox
        let held = (0..<100).compactMap { app.list?.row(at: $0) }
        gate.shut()
        app.list?.refresh()
        mailbox.chose(held, unheld: IndexSet(100..<450))
        listed.change { $0.insert(Fixture.row(900), at: 0) }
        gate.open()
        await mailbox.fileNow(.trash)
        XCTAssertEqual(server.commands, [.file(verb: .trash, rows: held.map { MailCopy($0).alone })])
    }

    /// The marks go with their list, and the message open beside them stays chosen, so the arrow keys go on from it.
    func testTheMessageOpenBesideMarksStaysChosenAsTheirListGoes() async throws {
        let app = await opened(Fixture.server(rows: (1...20).map { Fixture.row($0, unread: true) }, grouped: false))
        let mailbox = app.mailbox, list = try XCTUnwrap(app.list)
        mailbox.chose([1, 2].compactMap { list.row(at: $0) })
        mailbox.openBeside(try XCTUnwrap(list.row(at: 5)))
        mailbox.tab = .unread
        XCTAssertEqual(mailbox.marked.map(\.key), [6])
        XCTAssertFalse(mailbox.marking)
        XCTAssertEqual(app.selection.copy?.key, 6)
    }

    func testARefusalSaysTheServersReason() async throws {
        let server = Fixture.server(grouped: false)
        server.runs { _ in throw FakeCore.problem(409, "That message moved on the server.") }
        let app = await opened(server)
        await app.mailbox.fileNow(.junk, rows: [try XCTUnwrap(app.list?.row(at: 0))])
        XCTAssertEqual(app.mailbox.toast?.text, "Couldn’t mark junk")
        XCTAssertEqual(app.mailbox.toast?.detail, "That message moved on the server.")
        XCTAssertNil(app.mailbox.toast?.undo)
    }

    /// A move is answered once it is accepted, so its server may refuse it after: the event stream says so, and the
    /// window says it then, as the page's toast does, as a refusal with no Undo, while the list is read again.
    func testAMoveItsServerRefusesAfterTheAnswerIsSaidAsTheEventComes() async throws {
        let server = Fixture.server(grouped: false)
        let app = await opened(server), read = server.listReads
        await app.mailbox.fileNow(.archive, rows: [try XCTUnwrap(app.list?.row(at: 0))])
        XCTAssertEqual(app.mailbox.toast?.text, "Archived")
        // The list hears the filing twice: as its row's going is settled, and as all a verb changes is read again.
        await until { server.listReads == read + 2 }
        app.heard(CoreEvent(id: "1", name: "commands-changed",
                            data: #"{"given_back": {"op": "archive", "why": "refused"}}"#))
        XCTAssertEqual(app.mailbox.toast?.text, "Couldn’t archive — the server refused it")
        XCTAssertEqual(app.mailbox.toast?.refused, true)
        XCTAssertNil(app.mailbox.toast?.undo)
        await until { server.listReads == read + 3 }
        // One that landed says nothing more.
        app.mailbox.dismissToast()
        app.heard(CoreEvent(id: "2", name: "commands-changed", data: "{}"))
        XCTAssertNil(app.mailbox.toast)
    }

    /// A program saved a draft, or a save the person made earlier reached the server: the Drafts on screen hears it in
    /// place, as any other list does, and as it hears of a change elsewhere.
    func testADraftThatCameIsHeardByTheDraftsOnScreen() async {
        let server = Fixture.server(grouped: false)
        let app = await opened(server, place: .folder(account: Fixture.ada, folder: "Drafts"))
        for data in [#"{"account": "ada@example.test", "folder": "Drafts", "pruned": 1}"#,
                     #"{"account": "ada@example.test", "folder": "INBOX", "pruned": 1}"#,
                     #"{"account": "ada@example.test", "pruned": 1}"#] {
            let read = server.listReads
            app.heard(CoreEvent(id: "1", name: "reconcile", data: data))
            await until { server.listReads == read + 1 }
            XCTAssertEqual(lastRead(server), .hear(), data)
        }
    }

    func testAMoveOffersOnlyTheAccountsOwnFoldersThatTakeFiling() async throws {
        let server = Fixture.server()
        let app = await opened(server)
        let names = app.mailbox.destinations(MoveAsk(account: Fixture.ada, from: "INBOX")).map(\.name)
        XCTAssertEqual(names, ["Sent", "Archive", "Junk", "Trash", "Receipts"], "not Drafts, which takes no filing, nor the Inbox")
        app.mailbox.chose([Fixture.row(1), Fixture.row(2, account: Fixture.work)])
        app.mailbox.askMove()
        await until { app.mailbox.toast != nil }
        let several = "Those are in different accounts — mark one account’s mail to move it"
        XCTAssertEqual(app.mailbox.toast?.text, several)
        XCTAssertNil(app.mailbox.moving)
        // A move of the marks asked without Move To, as a row's menu asks it: said before any row leaves.
        app.mailbox.dismissToast()
        let moved = await app.mailbox.moveNow(to: "Archive", label: "Archive")
        XCTAssertFalse(moved)
        XCTAssertEqual(app.mailbox.toast?.text, several)
        XCTAssertEqual(app.list?.leaving, [])
        XCTAssertEqual(server.commands, [])
    }

    func testUndoSaysWhatWasUndoneOrThatThereWasNothing() async throws {
        let server = Fixture.server()
        let app = await opened(server)
        await app.mailbox.undoNow()
        XCTAssertEqual(server.commands, [.undo(group: nil)], "nothing standing is offered: the last thing done")
        XCTAssertEqual(app.mailbox.toast?.text, "Archived undone")
        server.comesTo { ($0.count, $0.failed) = (0, 2) }
        await app.mailbox.undoNow()
        XCTAssertEqual(app.mailbox.toast?.text, "2 couldn’t be restored — press ⌘Z to try again")
        server.comesTo { ($0.failed, $0.waitingForFullRun) = (2, 2) }
        await app.mailbox.undoNow()
        XCTAssertEqual(app.mailbox.toast?.text,
                       "2 couldn’t be restored while read only is on — undo again once it’s off",
                       "read only kept them for a full run, so ⌘Z again would only be refused")
        server.runs { _ in throw FakeCore.problem(404, "", more: ["empty": .bool(true)]) }
        await app.mailbox.undoNow()
        XCTAssertEqual(app.mailbox.toast?.text, "Nothing to undo")
    }

    /// Thousands of messages take their server a while to put back: once the core has been at it a second, that is said,
    /// and stands until what came of it is.
    func testALongUndoIsSaidToBeUnderWayUntilItIsAnswered() async throws {
        let server = Fixture.server(), gate = Gate()
        let app = await opened(server), mailbox = app.mailbox
        server.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command)
        }
        let seams = TestSeams()
        defer { seams.restore() }
        let undoing = Task { await mailbox.undoNow() }
        await until { !server.commands.isEmpty && seams.clock.pending.contains { $0.setFor == .seconds(1) } }
        XCTAssertNil(mailbox.toast)
        await seams.clock.advance(by: .seconds(1))
        await until { mailbox.toast != nil }
        XCTAssertEqual(mailbox.toast?.text, "Undoing…")
        await seams.clock.advance(by: .seconds(30))
        XCTAssertEqual(mailbox.toast?.text, "Undoing…", "it goes on")
        gate.open()
        await undoing.value
        XCTAssertEqual(mailbox.toast?.text, "Archived undone")
    }

    /// What a mail server refused is said while an Undo of something else is being answered, and stays: nothing else
    /// says why that message is back.
    func testARefusalHeardAsAnUndoIsAnsweredStandsOverItsWords() async throws {
        let server = Fixture.server(grouped: false), gate = Gate()
        let app = await opened(server), mailbox = app.mailbox
        server.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command)
        }
        let undoing = Task { await mailbox.undoNow() }
        await until { !server.commands.isEmpty }
        app.heard(CoreEvent(id: "1", name: "commands-changed",
                            data: #"{"given_back": {"op": "trash", "why": "refused"}}"#))
        gate.open()
        await undoing.value
        XCTAssertEqual(mailbox.toast?.text, "Couldn’t delete — the server refused it")
        await mailbox.undoNow()
        XCTAssertEqual(mailbox.toast?.text, "Archived undone")
    }

    /// Only a mail server's no stands over an Undo's words: not what the window says of itself. And it stands over an
    /// Undo that found nothing, as the change it was of has been given back.
    func testOnlyARefusalStandsOverWhatAnUndoCameTo() async throws {
        let server = Fixture.server(grouped: false), gate = Gate()
        let app = await opened(server), mailbox = app.mailbox
        server.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command)
        }
        var undoing = Task { await mailbox.undoNow() }
        await until { !server.commands.isEmpty }
        mailbox.chose([try XCTUnwrap(app.list?.row(at: 0))])
        mailbox.move(by: -1)
        XCTAssertEqual(mailbox.toast?.text, "No more messages above")
        gate.open()
        await undoing.value
        XCTAssertEqual(mailbox.toast?.text, "Archived undone")

        gate.shut()
        server.runs { _ in
            await gate.passes()
            throw FakeCore.problem(404, "", more: ["empty": .bool(true)])
        }
        undoing = Task { await mailbox.undoNow(Undoable(name: "Delete", group: "command:1")) }
        await until { server.commands.count == 2 }
        app.heard(CoreEvent(id: "1", name: "commands-changed",
                            data: #"{"given_back": {"op": "trash", "why": "refused"}}"#))
        gate.open()
        await undoing.value
        XCTAssertEqual(mailbox.toast?.text, "Couldn’t delete — the server refused it")
    }

    /// Something done while an Undo is being answered is the last thing done: its own Undo stays the one offered and
    /// the pane where it moved on to, whether the Undo asked before it comes to anything or not.
    func testAnUndoAnsweredLateLeavesWhatWasDoneSinceTheLastThingDone() async throws {
        for goes in [true, false] {
            let server = Fixture.server(rows: (1...4).map { Fixture.row($0) }, grouped: false), gate = Gate()
            let app = await opened(server), mailbox = app.mailbox, undo = UndoManager()
            undo.groupsByEvent = false
            mailbox.undoManager = undo
            server.runs { command in
                guard case .undo(let group) = command else {
                    return FakeCore.wentWell(command, group: command.rows.first?.copy.key == 1 ? "first" : "second")
                }
                await gate.passes()
                guard goes || group == "second" else { throw FakeCore.problem(502, "Couldn’t undo: the mail server didn’t answer in time.") }
                return FakeCore.wentWell(command)
            }
            mailbox.chose([try XCTUnwrap(app.list?.row(at: 0))])
            undo.beginUndoGrouping()
            await mailbox.fileNow(.archive)
            undo.endUndoGrouping()
            mailbox.undo()
            await until { server.commands.count == 2 }
            undo.beginUndoGrouping()
            await mailbox.fileNow(.trash)
            undo.endUndoGrouping()
            let open = app.selection.copy
            gate.open()
            await until { mailbox.toast?.text == (goes ? "Trashed" : "Couldn’t undo: the mail server didn’t answer in time.") && !mailbox.isAnswering }
            try await Task.sleep(for: .milliseconds(50))
            XCTAssertEqual(mailbox.toast?.text, goes ? "Trashed" : "Couldn’t undo: the mail server didn’t answer in time.")
            XCTAssertEqual(app.selection.copy, open, "goes: \(goes)")
            mailbox.undo()
            await until { server.commands.count == 4 }
            XCTAssertEqual(server.commands.last, .undo(group: "second"), "goes: \(goes)")
        }
    }

    /// z, or ⌘Z, before the last verb has been answered takes that one back once it has been, by the group its answer
    /// names; and nothing where it was refused, never what was done before it. The undo manager groups by event here, as
    /// a window's does: the app's Undo runs right as the verb's is offered, which no group the test held open allows.
    func testAnUndoAskedBeforeAVerbIsAnsweredTakesThatOneBack() async throws {
        for (refused, byMenu) in [(false, false), (false, true), (true, false), (true, true)] {
            let server = Fixture.server(rows: (1...4).map { Fixture.row($0) }, grouped: false), gate = Gate(shut: false)
            let app = await opened(server), mailbox = app.mailbox, undo = UndoManager()
            mailbox.undoManager = undo
            server.runs { command in
                if case .file(.trash, _) = command {
                    await gate.passes()
                    if refused { throw FakeCore.problem(409, "It moved on the server.") }
                    return FakeCore.wentWell(command, group: "second")
                }
                return FakeCore.wentWell(command, group: "first")
            }
            await mailbox.fileNow(.archive, rows: [try XCTUnwrap(app.list?.row(at: 0))])
            gate.shut()
            mailbox.file(.trash, rows: [try XCTUnwrap(app.list?.row(at: 0))])
            await until { server.commands.count == 2 }
            if byMenu {
                undo.undo()
                await until { mailbox.offers == 2 }
                XCTAssertEqual(undo.undoActionName, "Archive", "what the menu took is offered again, under the last")
            } else {
                mailbox.undo()
            }
            try await Task.sleep(for: .milliseconds(20))
            XCTAssertEqual(server.commands.count, 2, "it waits for the answer")
            gate.open()
            await until { !mailbox.isAnswering }
            if refused {
                try await Task.sleep(for: .milliseconds(50))
                XCTAssertEqual(server.commands.count, 2)
                XCTAssertEqual(mailbox.toast?.text, "Couldn’t delete")
                XCTAssertEqual(undo.undoActionName, "Archive")
            } else {
                await until { server.commands.count == 3 }
                XCTAssertEqual(server.commands.last, .undo(group: "second"), "by the menu: \(byMenu)")
            }
        }
    }

    /// The answer may come just as ⌘Z is pressed, before what it starts has run: ⌘Z is still about the verb it was
    /// pressed over, and the one before stays to undo.
    func testAnUndoPressedJustBeforeTheAnswerIsOfTheVerbThatWaitedForIt() async throws {
        for refused in [false, true] {
            let server = Fixture.server(grouped: false)
            let app = await opened(server), mailbox = app.mailbox, undo = UndoManager()
            mailbox.undoManager = undo
            await mailbox.fileNow(.archive, rows: [try XCTUnwrap(app.list?.row(at: 0))])
            mailbox.verbAsked()
            undo.undo()
            if !refused { mailbox.say("Trashed", undo: Undoable(name: "Delete", group: "second")) }
            mailbox.verbAnswered(refused: refused)
            if refused {
                try await Task.sleep(for: .milliseconds(50))
                XCTAssertEqual(server.commands.count, 1, "nothing is taken back")
            } else {
                await until { server.commands.count == 2 }
                XCTAssertEqual(server.commands.last, .undo(group: "second"))
            }
            XCTAssertEqual(undo.undoActionName, "Archive", "refused: \(refused)")
            mailbox.dismissToast()
            undo.undo()
            await until { server.commands.last == .undo(group: "command:1") }
            XCTAssertFalse(undo.canUndo, "refused: \(refused)")
        }
    }

    /// ⌘Z on an Undo that didn't go, its mail server away, asks for that one again rather than take back what was done
    /// before it. One with nothing left to take back is no longer offered.
    func testAnUndoThatDidntGoIsTheOneAskedForAgain() async throws {
        let server = Fixture.server(grouped: false)
        let app = await opened(server), mailbox = app.mailbox
        let rows = try [0, 1].map { try XCTUnwrap(app.list?.row(at: $0)) }
        await mailbox.fileNow(.archive, rows: [rows[0]])
        await mailbox.fileNow(.trash, rows: [rows[1]])
        let last = Undoable(name: "Delete", group: "command:2")
        XCTAssertEqual(mailbox.toast?.undo, last)

        server.runs { _ in throw FakeCore.problem(502, "Couldn’t undo: the mail server didn’t answer in time.") }
        for asked in 3...4 {
            mailbox.undo()
            await until { server.commands.count == asked && mailbox.toast != nil }
            XCTAssertEqual(server.commands.last, .undo(group: "command:2"))
            XCTAssertEqual(mailbox.toast?.text, "Couldn’t undo: the mail server didn’t answer in time.")
            XCTAssertEqual(mailbox.toast?.undo, last, "offered again")
        }

        server.runs { _ in throw FakeCore.problem(404, "", more: ["empty": .bool(true)]) }
        mailbox.undo()
        await until { server.commands.count == 5 && mailbox.toast != nil }
        XCTAssertEqual(mailbox.toast?.text, "Nothing to undo")
        XCTAssertNil(mailbox.toast?.undo)
    }

    // MARK: Through a lane

    /// j and k go through a lane's rows, and more are read at the last one read. From the paper trail across the window
    /// j opens the first receipt of the month shown.
    func testJAndKGoThroughALanesRows() async throws {
        let hits = (1...250).map { Fixture.row($0, unread: $0 == 4, date: 1_793_000_000 - Int64($0) * 86_400) }
        let server = Fixture.server(rows: hits, grouped: false)
        server.lists { _ in FakeCore.Listed(hits) }
        let app = await opened(server), mailbox = app.mailbox
        mailbox.chose([])
        app.place = .search(Search(q: "category:receipt", lane: .papertrail))
        await until { mailbox.lane?.loaded == true }
        let lane = try XCTUnwrap(mailbox.lane)
        XCTAssertNil(app.list)
        XCTAssertEqual(PaneEmptyWords.of(app).title, "Pick a message to read")
        func open() -> Int? { app.selection.copy?.key }
        mailbox.move(by: 1)
        XCTAssertEqual(open(), 1)
        mailbox.move(by: 1)
        mailbox.move(by: 1)
        XCTAssertEqual(open(), 3)
        mailbox.move(by: -1)
        XCTAssertEqual(open(), 2)
        XCTAssertTrue(mailbox.moveUnread(by: 1))
        XCTAssertEqual(open(), 4)

        XCTAssertEqual(lane.hits.count, 200)
        mailbox.chose([lane.hits[199]])
        mailbox.move(by: 1)
        await until { open() == 201 }
        XCTAssertEqual(lane.hits.count, 250)
        mailbox.chose([lane.hits[249]])
        mailbox.move(by: 1)
        XCTAssertEqual(open(), 250)
        XCTAssertEqual(mailbox.toast?.text, "No more messages below")

        app.open(nil)
        let month = Ledger.yearMonth(lane.hits[90])
        lane.month = month
        mailbox.move(by: 1)
        XCTAssertEqual(open(), Int(try XCTUnwrap(lane.hits.first { Ledger.yearMonth($0) == month }).key))
    }

    func testEditUndoUndoesWhatTheMailboxDid() async throws {
        let server = Fixture.server(grouped: false)
        let app = await opened(server)
        let undo = UndoManager()
        undo.groupsByEvent = false
        app.mailbox.undoManager = undo
        undo.beginUndoGrouping()
        await app.mailbox.fileNow(.archive, rows: [try XCTUnwrap(app.list?.row(at: 0))])
        undo.endUndoGrouping()
        XCTAssertEqual(undo.undoActionName, "Archive")
        app.mailbox.undo()
        await until { server.commands.count == 2 }
        XCTAssertEqual(server.commands.last, .undo(group: "command:1"), "what was done, by the group the core gave it")
        XCTAssertFalse(undo.canUndo, "the undo went through Edit ▸ Undo")
    }

    /// z after several verbs takes them back from the last to the first, each through Edit ▸ Undo, so nothing taken
    /// back stays there: ⌘Z after goes on to the one before.
    func testZThenCommandZTakeBackOneVerbAfterAnother() async throws {
        let server = Fixture.server(grouped: false)
        let app = await opened(server), mailbox = app.mailbox, undo = UndoManager()
        undo.groupsByEvent = false
        mailbox.undoManager = undo
        for verb in [FilingVerb.archive, .archive, .trash] {
            undo.beginUndoGrouping()
            await mailbox.fileNow(verb, rows: [try XCTUnwrap(app.list?.row(at: 0))])
            undo.endUndoGrouping()
        }
        for (asked, group) in [(4, "command:3"), (5, "command:2")] {
            mailbox.undo()
            await until { server.commands.count == asked }
            XCTAssertEqual(server.commands.last, .undo(group: group), "z")
        }
        undo.undo()
        await until { server.commands.count == 6 }
        XCTAssertEqual(server.commands.last, .undo(group: "command:1"), "⌘Z")
        XCTAssertFalse(undo.canUndo)
    }

    /// What the core says has nothing left to take back is offered no more, whichever app saw to it: its Undo goes from
    /// the toast and from Edit ▸ Undo, and the others stay there.
    func testAnUndoWithNothingLeftToTakeBackIsOfferedNoMore() async throws {
        let server = Fixture.server(grouped: false)
        let app = await opened(server), mailbox = app.mailbox, undo = UndoManager()
        undo.groupsByEvent = false
        mailbox.undoManager = undo
        for verb in [FilingVerb.archive, .trash, .junk] {
            undo.beginUndoGrouping()
            await mailbox.fileNow(verb, rows: [try XCTUnwrap(app.list?.row(at: 0))])
            undo.endUndoGrouping()
        }
        app.heard(CoreEvent(id: "1", name: "undo-gone", data: #"{"group": "command:2"}"#))
        XCTAssertEqual(mailbox.toast?.undo?.group, "command:3", "the last still stands")
        app.heard(CoreEvent(id: "2", name: "undo-gone", data: #"{"group": "command:3"}"#))
        XCTAssertNil(mailbox.toast?.undo)
        XCTAssertEqual(undo.undoActionName, "Archive")
        mailbox.undo()
        await until { server.commands.count == 4 }
        XCTAssertEqual(server.commands.last, .undo(group: "command:1"))
        XCTAssertFalse(undo.canUndo)
    }

    /// Each window has an undo manager of its own: an Undo goes from the one it was put on, whichever window came
    /// since.
    func testAnUndoGoesFromTheMenuOfTheWindowItWasDoneIn() async throws {
        let server = Fixture.server(grouped: false)
        let app = await opened(server), mailbox = app.mailbox, undo = UndoManager()
        undo.groupsByEvent = false
        mailbox.undoManager = undo
        undo.beginUndoGrouping()
        await mailbox.fileNow(.archive, rows: [try XCTUnwrap(app.list?.row(at: 0))])
        undo.endUndoGrouping()
        let next = UndoManager()
        mailbox.undoManager = next
        app.heard(CoreEvent(id: "1", name: "undo-gone", data: #"{"group": "command:1"}"#))
        XCTAssertFalse(undo.canUndo)
        XCTAssertTrue(mailbox.offered.isEmpty)
        withExtendedLifetime(next) {}
    }

    /// Two mail windows on the one mailbox: each one's Undo is of what was done in it, whichever did something last.
    /// The toast shows in both, and its Undo takes back what it says.
    func testEachWindowsUndoTakesBackWhatWasDoneInIt() async throws {
        let server = Fixture.server(rows: (1...6).map { Fixture.row($0) }, grouped: false)
        let app = await opened(server), mailbox = app.mailbox, top = UndoManager(), bottom = UndoManager()
        for (window, verb) in [(top, FilingVerb.archive), (bottom, .trash), (top, .archive), (bottom, .trash)] {
            window.groupsByEvent = false
            mailbox.undoManager = window
            window.beginUndoGrouping()
            await mailbox.fileNow(verb, rows: [try XCTUnwrap(app.list?.row(at: 0))])
            window.endUndoGrouping()
        }
        XCTAssertEqual([top.undoActionName, bottom.undoActionName], ["Archive", "Delete"])

        mailbox.undoManager = top
        mailbox.undo()
        await until { server.commands.count == 5 }
        XCTAssertEqual(server.commands.last, .undo(group: "command:4"), "the toast's, done in the other window")
        await until { mailbox.toast?.text.hasSuffix("undone") == true }
        mailbox.undo()
        await until { server.commands.count == 6 }
        XCTAssertEqual(server.commands.last, .undo(group: "command:3"), "none stands: this window's last")
        top.undo()
        await until { server.commands.count == 7 }
        XCTAssertEqual(server.commands.last, .undo(group: "command:1"), "⌘Z goes on to the one before it here")
        XCTAssertFalse(top.canUndo)
        XCTAssertTrue(bottom.canUndo)
    }

    /// A mail server may refuse a filing before the core's answer to it was read: its Undo is never offered then.
    func testAnUndoGoneBeforeItsAnswerIsReadIsNeverOffered() async throws {
        let server = Fixture.server(grouped: false), gate = Gate()
        let app = await opened(server), mailbox = app.mailbox
        server.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command)
        }
        mailbox.file(.archive, rows: [try XCTUnwrap(app.list?.row(at: 0))])
        await until { !server.commands.isEmpty }
        app.heard(CoreEvent(id: "1", name: "undo-gone", data: #"{"group": "command:1"}"#))
        gate.open()
        await until { !mailbox.isAnswering && mailbox.toast != nil }
        XCTAssertEqual(mailbox.toast?.text, "Archived")
        XCTAssertNil(mailbox.toast?.undo)
    }

    /// A cleanup undone from the toast floods the Inbox again: Curate, open, reads its senders again once the Undo
    /// lands, rather than go on saying no sender is flooding you until it is opened again. Closed, it reads nothing:
    /// it reads them as it opens.
    func testCurateOpenReadsItsSendersAgainOnceAnUndoLands() async throws {
        let server = Fixture.server()
        server.on("GET", API.Get.CleanupSenders.path,
                  API.NoisySenders(generated: "2026-11-15T09:00:00Z", ok: true, senders: []))
        let app = await opened(server)
        let desk = Desk()
        desk.use(app, calls: server)
        desk.sheet = .curate
        await desk.curate.load()
        XCTAssertEqual(desk.curate.flood?.senders.count, 0, "no sender is flooding you, the cleanup done")

        server.on("GET", API.Get.CleanupSenders.path, DeskFixture.flood)
        await app.mailbox.undoNow()
        await until { desk.curate.flood?.senders.count == DeskFixture.flood.senders.count }

        desk.sheet = nil
        let reads = server.asked(API.Get.CleanupSenders.path).count
        await app.mailbox.undoNow()
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(server.asked(API.Get.CleanupSenders.path).count, reads, "Curate closed reads nothing")
        withExtendedLifetime(desk) {}
    }

    /// A mark names the row, and the conversation it stands for: the core works out which of its messages make it so.
    func testReadAndStarGoByTheRowAndTheConversation() async throws {
        let server = Fixture.server()
        let app = await opened(server)
        let conversation = try XCTUnwrap(app.list?.row(at: 1)), whole = MailCopy(conversation).whole("t2")
        await app.mailbox.setSeenNow(true, rows: [conversation])
        XCTAssertEqual(app.mailbox.toast?.text, "Marked read")
        await app.mailbox.starNow(rows: [conversation])
        XCTAssertEqual(app.mailbox.toast?.text, "Unstarred", "any of it starred, it reads as starred")
        XCTAssertEqual(server.commands, [.flag(flag: .seen, on: true, rows: [whole]),
                                         .flag(flag: .flagged, on: false, rows: [whole])])
    }

    func testTheReaderMovesOnPastTheRowsThatLeave() async throws {
        let server = Fixture.server(rows: (1...4).map { Fixture.row($0) }, grouped: false)
        let app = await opened(server)
        let list = try XCTUnwrap(app.list)
        let rows = (0..<4).compactMap { list.row(at: $0) }
        app.mailbox.chose([rows[1]])
        XCTAssertEqual(app.mailbox.nextOpen(leaving: [rows[1], rows[2]]), .some(.some(MailCopy(rows[3]))),
                       "the next row is leaving too, so the one after it")
        XCTAssertEqual(app.mailbox.nextOpen(leaving: [rows[1], rows[2], rows[3]]), .some(.some(MailCopy(rows[0]))),
                       "nothing after stays, so the one before")
        XCTAssertEqual(app.mailbox.nextOpen(leaving: rows), .some(nil), "nothing is left to open")
        XCTAssertTrue(app.mailbox.nextOpen(leaving: [rows[0]]) == nil, "what is open stays")
    }
}

/// Ways about: a chord goes to a folder by its role, the search field reads what is typed as the page reads it.
@MainActor
final class MailboxGoingTests: XCTestCase {
    private func mailbox() async -> (MailApp, Mailbox) {
        let app = MailApp()
        app.mailbox.standIn = Fixture.server()
        await app.mailbox.refresh()
        return (app, app.mailbox)
    }

    func testAChordGoesToTheFolderPlayingThatRole() async {
        let (app, mailbox) = await mailbox()
        app.place = .folder(account: Fixture.work, folder: "INBOX")
        mailbox.go(chord: "a")
        XCTAssertEqual(app.place, .folder(account: Fixture.work, folder: "[Gmail]/All Mail"), "Gmail archives into All Mail")
        mailbox.go(chord: "d")
        XCTAssertEqual(mailbox.toast?.text, "No drafts folder on this account")
        mailbox.go(chord: "z")
        XCTAssertEqual(app.place, .virtual(.snoozed, account: Fixture.work))
        app.place = .allInboxes
        mailbox.go(chord: "w")
        XCTAssertEqual(app.place, .virtual(.waiting, account: nil), "from All Inboxes, over every account")
    }

    func testTheSearchFieldReadsWhatIsTypedAsThePageReadsIt() async {
        let (app, mailbox) = await mailbox()
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        XCTAssertEqual(mailbox.submitted("  from:grace "), .search(Search(q: "from:grace", account: Fixture.ada)))
        XCTAssertEqual(mailbox.submitted("?what did Grace say"), .question("what did Grace say"))
        XCTAssertEqual(mailbox.submitted("!archive all receipts"), .command("archive all receipts"))
        XCTAssertEqual(mailbox.submitted("?"), .leave)
        XCTAssertEqual(mailbox.submitted(""), .leave)
        app.place = .search(Search(q: "budget", account: Fixture.work, thread: "t2"))
        XCTAssertEqual(mailbox.submitted("figures"), .search(Search(q: "figures", account: Fixture.work, thread: "t2")),
                       "a search held to a conversation stays held")
        app.place = .allInboxes
        XCTAssertEqual(mailbox.submitted("x"), .search(Search(q: "x")))
    }

    func testLeavingASearchGoesBackToItsInbox() async {
        let (app, mailbox) = await mailbox()
        app.place = .search(Search(q: "x", account: Fixture.ada))
        mailbox.leaveSearch()
        XCTAssertEqual(app.place, .folder(account: Fixture.ada, folder: "INBOX"))
        app.place = .search(Search(q: "x"))
        mailbox.leaveSearch()
        XCTAssertEqual(app.place, .allInboxes)
    }

    func testThePaletteListsEveryPlaceAndTheVerbsOnlyWithSomethingChosen() async {
        let (app, mailbox) = await mailbox()
        app.place = .allInboxes
        let ids = Set(mailbox.commands().map(\.id))
        XCTAssertTrue(ids.isSuperset(of: ["all-inboxes", "acct:\(Fixture.ada)", "fold:\(Fixture.work):[Gmail]/All Mail", "docs",
                                          "view:v1", "undo", "grouping"]))
        XCTAssertFalse(ids.contains("archive"))
        mailbox.chose([Fixture.row(1)])
        XCTAssertTrue(Set(mailbox.commands().map(\.id)).contains("archive"))
        mailbox.more.append { _ in [MailCommand(id: "snooze", group: .actions, label: "Snooze…") {}] }
        XCTAssertTrue(mailbox.commands().contains { $0.id == "snooze" }, "another area's command joins the palette")
    }

    func testThePalettesPlacesShowTheKeysThatGoThereFromHere() async {
        let (app, mailbox) = await mailbox()
        func hints() -> [String: String] {
            Dictionary(mailbox.commands().compactMap { command in command.hint.map { (command.id, $0) } },
                       uniquingKeysWith: { first, _ in first })
        }
        app.place = .allInboxes
        var shown = hints()
        XCTAssertEqual(shown["fold:\(Fixture.ada):INBOX"], "g i", "from every inbox, the first account's folders")
        XCTAssertEqual(shown["acct:\(Fixture.ada)"], "g i")
        XCTAssertEqual(shown["fold:\(Fixture.ada):Trash"], "g t")
        XCTAssertEqual(shown["across:\(VirtualFolder.waiting.rawValue)"], "g w", "and the stacks over every account")
        XCTAssertNil(shown["fold:\(Fixture.ada):\(VirtualFolder.waiting.rawValue)"])
        XCTAssertNil(shown["fold:\(Fixture.work):INBOX"], "another account's folder is no chord away")
        XCTAssertNil(shown["all-inboxes"])
        XCTAssertNil(shown["fold:\(Fixture.ada):Receipts"], "a folder of a person's own has no key")

        let work = Place.folder(account: Fixture.work, folder: "INBOX")
        app.place = work
        shown = hints()
        XCTAssertEqual(shown["fold:\(Fixture.work):[Gmail]/All Mail"], "g a", "Gmail archives into All Mail")
        XCTAssertEqual(shown["fold:\(Fixture.work):\(VirtualFolder.waiting.rawValue)"], "g w")
        XCTAssertNil(shown["across:\(VirtualFolder.waiting.rawValue)"])
        XCTAssertNil(shown["fold:\(Fixture.ada):INBOX"])
        // Each key shown goes where its command goes.
        for command in mailbox.commands() {
            guard let hint = command.hint, hint.hasPrefix("g "), let key = hint.last else { continue }
            command.run()
            let there = app.place
            app.place = work
            mailbox.go(chord: key)
            XCTAssertEqual(app.place, there, command.id)
            app.place = work
        }
    }

    func testThePaletteShowsNoChordWhileSingleKeysAreOff() async {
        let app = MailApp()
        app.mailbox.standIn = Fixture.server(singleKeys: false)
        await app.mailbox.refresh()
        app.place = .allInboxes
        XCTAssertFalse(app.mailbox.commands().contains { $0.hint?.hasPrefix("g ") == true })
    }

    func testAnAreaHangsItsHooksOnce() async {
        let (_, mailbox) = await mailbox()
        var joins = 0
        for _ in 0..<3 {
            mailbox.join("desk") { mailbox in
                joins += 1
                mailbox.more.append { _ in [MailCommand(id: "brief", group: .commands, label: "Today’s brief") {}] }
            }
        }
        mailbox.join("compose") { _ in joins += 1 }
        XCTAssertEqual(joins, 2, "each area once, however often its view appears")
        XCTAssertEqual(mailbox.commands().filter { $0.id == "brief" }.count, 1)
    }

    func testAWindowThatClosesLetsGoOfItsHooksAndTheNextJoinsAfresh() async {
        let (_, mailbox) = await mailbox()
        var heard: [String] = []
        func hang(_ window: String) {
            for area in ["desk", "compose", "status", "meadow"] {
                mailbox.join(area) { mailbox in
                    mailbox.keys[Character(String(area.first!))] = { heard.append(window) }
                    mailbox.more.append { _ in [MailCommand(id: area, group: .commands, label: area) {}] }
                    mailbox.rowMenu.append { _ in [] }
                    mailbox.asks = { _ in heard.append(window) }
                    mailbox.plans = { _ in }
                    mailbox.composeTo = { _ in }
                    mailbox.snoozes = { _ in }
                    mailbox.opensBrief = { _ in }
                    mailbox.translates = { _ in nil }
                    mailbox.keepsLiteral = { _ in }
                    mailbox.translating = { nil }
                    mailbox.stopsTranslating = {}
                }
            }
        }
        hang("first")
        let round = mailbox.joinRound
        mailbox.leave()
        XCTAssertEqual(mailbox.joinRound, round + 1, "a window still open hears it, and joins again")
        XCTAssertTrue(mailbox.keys.isEmpty && mailbox.more.isEmpty && mailbox.rowMenu.isEmpty)
        XCTAssertTrue(mailbox.asks == nil && mailbox.plans == nil && mailbox.composeTo == nil && mailbox.snoozes == nil)
        XCTAssertTrue(mailbox.opensBrief == nil && mailbox.translates == nil && mailbox.keepsLiteral == nil)
        XCTAssertTrue(mailbox.translating == nil && mailbox.stopsTranslating == nil)
        XCTAssertFalse(mailbox.commands().contains { $0.id == "desk" }, "the closed window's commands are gone")

        // The window opened again from the Dock: its areas join, each once, and theirs are the hooks.
        hang("second")
        hang("second")
        mailbox.keys["d"]?()
        mailbox.asks?("when is the dentist")
        XCTAssertEqual(heard, ["second", "second"])
        XCTAssertEqual(mailbox.commands().filter { $0.id == "desk" }.count, 1)
        XCTAssertEqual(mailbox.rowMenu.count, 4)
    }

    func testASentenceSearchedForGivesWayToTheSearchItMeans() async {
        let (app, mailbox) = await mailbox()
        let sentence = "mail from grace about the figures"
        var asked: [String] = []
        mailbox.translates = { typed in
            asked.append(typed)
            return typed == sentence ? "from:grace figures" : nil
        }
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        mailbox.submit(sentence)
        XCTAssertEqual(app.place, .search(Search(q: sentence, account: Fixture.ada)), "as typed, until the meaning comes")
        await until { app.place?.search?.asked != nil }
        XCTAssertEqual(app.place, .search(Search(q: "from:grace figures", account: Fixture.ada, asked: sentence)))

        // A search held to one conversation stays as typed.
        app.place = .search(Search(q: "x", account: Fixture.work, thread: "t2"))
        mailbox.submit(sentence)
        XCTAssertEqual(app.place, .search(Search(q: sentence, account: Fixture.work, thread: "t2")))
        XCTAssertEqual(asked, [sentence])
    }

    func testLeavingASearchDropsATranslationStillOnItsWay() async {
        let (app, mailbox) = await mailbox()
        var stopped = 0
        mailbox.stopsTranslating = { stopped += 1 }
        app.place = .search(Search(q: "mail from grace about the figures", account: Fixture.ada))
        mailbox.leaveSearch()
        XCTAssertEqual(stopped, 1)
        XCTAssertEqual(app.place, .folder(account: Fixture.ada, folder: "INBOX"))
    }

    func testTheDesksScreensStandInTheListsPlaceUnderTheirOwnTitles() async {
        let (app, mailbox) = await mailbox()
        app.place = .desk(.brief)
        XCTAssertNil(app.list, "the desk's screens read what they show themselves")
        XCTAssertEqual(mailbox.title, "Today’s Brief")
        app.place = .desk(.screener(account: Fixture.ada))
        XCTAssertEqual(mailbox.title, "At the gate")
    }

    func testTheSidebarReadsTheAccountsFoldersLabelsAndViews() async {
        let (_, mailbox) = await mailbox()
        XCTAssertEqual(mailbox.accounts, [Fixture.ada, Fixture.work])
        XCTAssertEqual(mailbox.name(of: Fixture.ada), "Ada")
        XCTAssertEqual(mailbox.name(of: Fixture.work), "work", "no alias: the address's local part")
        XCTAssertEqual(mailbox.folders(of: Fixture.ada).count, Fixture.adaFolders.count)
        XCTAssertEqual(mailbox.labels[Fixture.work]?.map(\.name), ["Projects", "Travel \"2026\""])
        XCTAssertEqual(mailbox.across?.waiting, 3)
        XCTAssertEqual(mailbox.views.map(\.id), ["__lane_feed__", "__lane_papertrail__", "v1"])
        XCTAssertTrue(mailbox.aiOn)
    }
}

/// An account added or removed reads the window again at once: the rail shows it, and its Inbox says it is being read
/// for the first time, without waiting for the end of its first sync.
@MainActor
final class MailboxAccountsTests: XCTestCase {
    /// The server over `accounts`, each Inbox empty.
    private func server(accounts: [String]) -> FakeCore {
        let server = Fixture.server()
        changeTo(server, accounts: accounts)
        return server
    }

    /// The server now names `accounts`, and every Inbox says whether one is on its first read.
    private func changeTo(_ server: FakeCore, accounts: [String], syncing: Bool = false) {
        server.on("GET", API.Get.Digest.path, Fixture.digest(accounts: accounts))
        server.lists { _ in FakeCore.Listed([], sync: syncing ? .syncing : .done) }
    }

    private func opened(_ server: FakeCore) async -> MailApp {
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        app.openList()
        await until { app.list?.firstRowsAt != nil }
        return app
    }

    /// An account removed leaves every other account's colour as it was, and one added after takes the colour left
    /// free; the places outlive the window, kept in the Mac's preferences.
    func testAnAccountRemovedLeavesTheOthersColoursAsTheyWere() async throws {
        let suite = "AccountPlaces-\(UUID().uuidString)"
        let kept = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { kept.removePersistentDomain(forName: suite) }
        let (ada, bea, cy, dee) = ("ada@example.test", "bea@example.test", "cy@example.test", "dee@example.test")
        func read(_ accounts: [String]) async -> Mailbox {
            let server = Fixture.server()
            server.on("GET", API.Get.Digest.path, Fixture.digest(accounts: accounts))
            let mailbox = Mailbox()
            mailbox.placesKept = kept
            mailbox.standIn = server
            await mailbox.readDigest()
            return mailbox
        }
        let three = await read([ada, bea, cy])
        XCTAssertEqual([ada, bea, cy].map(three.colourPlace), [0, 1, 2], "first seen, in the accounts' order")
        let two = await read([ada, cy])
        XCTAssertEqual([ada, cy].map(two.colourPlace), [0, 2], "Cy keeps its colour once Bea is removed")
        let added = await read([ada, cy, dee])
        XCTAssertEqual([ada, cy, dee].map(added.colourPlace), [0, 2, 1], "an account added takes the colour left free")
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: added.accounts, places: added.places)
        XCTAssertEqual(look.colour(of: cy), look.inks.account(2), "the rows colour it so")
        XCTAssertEqual(AccountPlaces.place(of: cy, among: [ada, cy, dee], in: kept), 2, "so do Settings and the desk")
    }

    /// The core keeps each account's place, so the page and the Mac colour an account the same: the digest's places
    /// stand over any this Mac kept, and are kept here for what reads them before the digest comes.
    func testTheCoresPlacesStandOverTheOnesThisMacKept() async throws {
        let suite = "AccountPlaces-\(UUID().uuidString)"
        let kept = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { kept.removePersistentDomain(forName: suite) }
        let (ada, bea, cy) = ("ada@example.test", "bea@example.test", "cy@example.test")
        kept.set([ada: 0, bea: 1, cy: 2], forKey: AccountPlaces.key)
        let server = Fixture.server()
        server.on("GET", API.Get.Digest.path, Fixture.digest(accounts: [ada, bea, cy], colours: [ada: 4, bea: 0, cy: 2]))
        let mailbox = Mailbox()
        mailbox.placesKept = kept
        mailbox.standIn = server
        await mailbox.readDigest()
        XCTAssertEqual([ada, bea, cy].map(mailbox.colourPlace), [4, 0, 2], "the core's, not the order or this Mac's")
        XCTAssertEqual(AccountPlaces.place(of: ada, among: [ada, bea, cy], in: kept), 4, "kept for Settings and the desk")
        XCTAssertEqual(AccountPlaces.placed([ada, bea, cy], kept: [ada: 0, bea: 1, cy: 2], core: [ada: 1]),
                       [ada: 1, bea: 0, cy: 2], "one the core names takes its place; a place kept here it holds goes free")
    }

    /// Every account's Inbox unread, for the brief's line: counted only once each account's Inbox is read, never a
    /// part of it.
    func testTheInboxesUnreadIsCountedOnceEveryAccountsInboxIsRead() async {
        let mailbox = Mailbox()
        mailbox.standIn = Fixture.server()
        XCTAssertNil(mailbox.inboxesUnread, "no account read yet")
        await mailbox.readDigest()
        XCTAssertNil(mailbox.inboxesUnread, "the accounts, not yet their folders")
        await mailbox.readCounts()
        XCTAssertEqual(mailbox.inboxesUnread, 5, "Ada's 4 and Work's 1; Junk's 2 aren't the Inbox's")

        let server = Fixture.server()
        server.on("GET", API.Get.Folders.path) { asked in
            let account = asked.query["account"] ?? ""
            let folders = account == Fixture.work ? [] : Fixture.adaFolders
            return FakeCore.ok(API.Folders(account: account, folders: folders, muted: 0, ok: true, replylater: 0,
                                           snoozed: 0, waiting: 0))
        }
        let partial = Mailbox()
        partial.standIn = server
        await partial.refresh()
        XCTAssertNil(partial.inboxesUnread, "an account with no Inbox listed yet leaves the count unknown")
    }

    func testAnAccountAddedShowsInTheRailAndItsInboxSaysItIsReadForTheFirstTime() async {
        let server = server(accounts: [])
        let app = await opened(server)
        XCTAssertEqual(app.mailbox.accounts, [])
        XCTAssertEqual(app.mailbox.facts.sync, .done)

        changeTo(server, accounts: [Fixture.ada], syncing: true)
        await app.accountsChanged().value
        XCTAssertEqual(app.mailbox.accounts, [Fixture.ada], "the rail shows it at once")
        XCTAssertEqual(app.mailbox.folders(of: Fixture.ada).count, Fixture.adaFolders.count)
        await until { app.mailbox.facts.sync != .done }
        XCTAssertEqual(app.mailbox.facts.sync, .syncing, "the list says its Inbox is being read for the first time")
        XCTAssertEqual(app.place, .allInboxes)
    }

    func testAnAccountRemovedLeavesTheRailAndAPlaceOfItsGivesWayToEveryInbox() async {
        let server = server(accounts: [Fixture.ada, Fixture.work])
        let app = await opened(server)
        app.place = .folder(account: Fixture.work, folder: "INBOX")
        changeTo(server, accounts: [Fixture.ada])
        await app.accountsChanged().value
        XCTAssertEqual(app.mailbox.accounts, [Fixture.ada])
        XCTAssertEqual(app.place, .allInboxes, "its folder isn't there to show")
    }

    /// The brief names no account, but the list beside it can be the removed account's Inbox: that goes too, rather
    /// than the list reading an account that isn't there again and again.
    func testTheBriefBesideARemovedAccountsInboxGivesWayToEveryInbox() async {
        let server = server(accounts: [Fixture.ada, Fixture.work])
        let app = await opened(server)
        app.place = .folder(account: Fixture.work, folder: "INBOX")
        await until { app.list?.firstRowsAt != nil }
        app.place = .desk(.brief)
        XCTAssertEqual(app.listed, .folder(account: Fixture.work, folder: "INBOX"), "the brief keeps its Inbox listed")
        changeTo(server, accounts: [Fixture.ada])
        let before = server.listCalls.count
        await app.accountsChanged().value
        await until { app.list?.firstRowsAt != nil }
        XCTAssertEqual(app.place, .allInboxes)
        XCTAssertEqual(app.listed, .allInboxes, "every account's Inbox is listed in its place")
        let every = MailList.inboxes(grouped: true, only: .needsYou)
        XCTAssertEqual(server.listCalls.dropFirst(before).filter { $0 != .close }, [.open(every, shown: .rows(0, 50))],
                       "every account's Inbox is read, and the removed account's isn't again")
    }

    /// A removed account's Screener, open across the window, gives way to every account's Inbox: the Screener names
    /// its account apart from the place's own.
    func testARemovedAccountsScreenerGivesWayToEveryInbox() async {
        let server = server(accounts: [Fixture.ada, Fixture.work])
        let app = await opened(server)
        app.place = .desk(.screener(account: Fixture.work))
        changeTo(server, accounts: [Fixture.ada])
        await app.accountsChanged().value
        XCTAssertEqual(app.place, .allInboxes)
    }

    /// A new account's folders are read live from its server, which can take a while: the sheet that added it isn't
    /// held on them, and the rail names the account and the list says its Inbox is being read before they come.
    func testAnAccountAddedShowsBeforeItsFoldersAreReadFromItsServer() async {
        let server = server(accounts: [])
        let app = await opened(server)
        let folders = Gate()
        server.on("GET", API.Get.Folders.path) { asked in
            await folders.passes()
            return FakeCore.ok(API.Folders(account: asked.query["account"] ?? "", folders: Fixture.adaFolders, muted: 0,
                                           ok: true, replylater: 0, snoozed: 0, waiting: 0))
        }
        changeTo(server, accounts: [Fixture.ada], syncing: true)
        let reading = app.accountsChanged()
        await until { app.mailbox.facts.sync == .syncing }
        XCTAssertEqual(app.mailbox.accounts, [Fixture.ada], "the rail names it")
        XCTAssertTrue(app.mailbox.folders(of: Fixture.ada).isEmpty, "its folders haven't come yet")
        folders.open()
        await reading.value
        XCTAssertEqual(app.mailbox.folders(of: Fixture.ada).count, Fixture.adaFolders.count, "then its folders come")
    }

    /// An account the rail doesn't list yet syncs: who the accounts are is read first, so its folders are read with the
    /// rest rather than after the next round.
    func testAnEventOfAnAccountTheRailDoesntListReadsTheAccountsBeforeTheirCounts() async {
        let server = server(accounts: [Fixture.ada])
        let app = await opened(server)
        XCTAssertTrue(app.mailbox.folders(of: Fixture.work).isEmpty)
        changeTo(server, accounts: [Fixture.ada, Fixture.work])
        let before = server.asked.count
        app.mailbox.heard(CoreEvent(id: "1", name: "sync-done",
                                    data: #"{"account": "work@example.test", "kept": 3, "junk": 0}"#))
        await until { !app.mailbox.folders(of: Fixture.work).isEmpty }
        XCTAssertEqual(app.mailbox.accounts, [Fixture.ada, Fixture.work])
        let since = server.asked.dropFirst(before).map(\.path)
        let digest = since.firstIndex(of: API.Get.Digest.path), folders = since.firstIndex(of: API.Get.Folders.path)
        XCTAssertNotNil(digest)
        XCTAssertLessThan(digest ?? .max, folders ?? .max, "the accounts first, then their folders")
    }

    /// An event of an account the rail lists, after which the digest names another: its folders are read too.
    func testAnAccountTheDigestNamesAnewHasItsFoldersRead() async {
        let server = server(accounts: [Fixture.ada])
        let app = await opened(server)
        changeTo(server, accounts: [Fixture.ada, Fixture.work])
        app.mailbox.heard(CoreEvent(id: "1", name: "new-mail", data: #"{"account": "ada@example.test", "count": 1}"#))
        await until { !app.mailbox.folders(of: Fixture.work).isEmpty }
        XCTAssertEqual(app.mailbox.folders(of: Fixture.work).count, Fixture.workFolders.count)
    }

    /// A first sync ends, and the older-mail lane then says folder-synced at each step, for minutes, with no mail
    /// changing that a person sees: the rail reads the digest again while the steps go on, not once they stop, and
    /// the folders the digest names come with it.
    func testTheRailFillsInAfterAFirstSyncWhileTheOlderMailLaneGoesOn() async {
        let server = server(accounts: [Fixture.ada])
        let app = await opened(server)
        changeTo(server, accounts: [Fixture.ada, Fixture.work])
        app.mailbox.heard(CoreEvent(id: "1", name: "sync-done",
                                    data: #"{"account": "ada@example.test", "kept": 40, "junk": 0}"#))
        let started = ContinuousClock.now
        var step = 1
        while app.mailbox.folders(of: Fixture.work).isEmpty {
            guard ContinuousClock.now - started < .seconds(3) else {
                return XCTFail("the rail waited out \(step) steps of the lane")
            }
            step += 1
            app.mailbox.heard(CoreEvent(id: String(step), name: "folder-synced",
                                        data: #"{"account": "ada@example.test", "folder": "INBOX", "ok": true, "new": 50}"#))
            try? await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertEqual(app.mailbox.accounts, [Fixture.ada, Fixture.work])
        XCTAssertEqual(app.mailbox.folders(of: Fixture.work).count, Fixture.workFolders.count)
    }
}

/// Summaries land with no mail changing (`summarized`): the Inbox's Needs you tab, the rail and the brief's line over
/// the list read again and count the same mail, as the page's do; and a change of tab reads the brief's line with the
/// list, so neither says what the other no longer does.
@MainActor
final class MailboxSummariesTests: XCTestCase {
    private static let landed = CoreEvent(id: "1", name: "summarized", data: #"{"count": 2}"#)

    /// Every account's Inbox before the round: two messages, neither summarized, so nothing needs you yet.
    private func server() -> FakeCore {
        let server = Fixture.server(rows: [Fixture.row(1, unread: true), Fixture.row(2)])
        server.on("GET", API.Get.Digest.path, DeskFixture.digest(items: []))
        return server
    }

    /// The round landed: the first message needs you, in the Inbox's list and in the digest.
    private func summarize(_ server: FakeCore) {
        let rows = [Fixture.row(1, unread: true, needs: true, action: "Reply by Friday", summary: "Asks about Friday."),
                    Fixture.row(2, summary: "For your information.")]
        server.lists { _ in FakeCore.Listed(rows) }
        server.on("GET", API.Get.Digest.path, DeskFixture.digest(items: [
            DeskFixture.item(1, from: "grace.hopper@example.test", name: "Grace Hopper", subject: "Message 1",
                             action: "Reply by Friday"),
            DeskFixture.item(2, from: "grace.hopper@example.test", name: "Grace Hopper", subject: "Message 2",
                             needs: false, importance: 2),
        ]))
    }

    /// The window on every account's Inbox, at its Needs you tab, with the desk keeping the rail's tallies.
    private func opened(_ server: FakeCore) async -> (MailApp, Desk) {
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        let desk = Desk()
        desk.use(app, calls: server)
        await desk.brief.keepTallied()?.value
        app.openList()
        await until { app.mailbox.facts.counts?.everything == 2 }
        XCTAssertEqual(app.mailbox.tab, .needs)
        XCTAssertEqual(app.mailbox.facts.counts?.needsYou, 0)
        XCTAssertEqual(desk.brief.needs.count, 0)
        return (app, desk)
    }

    func testSummariesLandingReadTheTabTheRailAndTheBriefsLineAgainAndNotTheFolders() async {
        let server = server()
        let (app, desk) = await opened(server)
        let folders = server.asked(API.Get.Folders.path).count
        summarize(server)

        app.heard(Self.landed)
        await desk.heard(Self.landed)

        await until { app.mailbox.facts.counts?.needsYou == 1 && desk.brief.needs.count == 1 }
        XCTAssertEqual(app.list?.total, 1, "the Needs you tab lists it")
        XCTAssertEqual(desk.rail.needs(in: nil, grouped: app.mailbox.grouped), 1, "the rail counts it")
        XCTAssertEqual(BriefLine(needs: desk.brief.needs, waiting: 0, canWait: 0).tally,
                       "1 need you · 0 waiting · 0 can wait", "and so does the brief's line over the list")
        XCTAssertEqual(server.asked(API.Get.Folders.path).count, folders, "the folders count unread mail, which stays")
        withExtendedLifetime(desk) {}
    }

    /// The brief's line over one account's Inbox counts that account's mail alone, as the rail's Inbox does there: what
    /// needs you, waits and can wait in it. Over every Inbox it counts every account's.
    func testTheBriefsLineInOneAccountsInboxCountsThatAccountsMail() async throws {
        let server = server()
        server.on("GET", API.Get.Digest.path, DeskFixture.digest(items: [
            DeskFixture.item(101, from: "grace@example.test", name: "Grace Hopper", subject: "Figures"),
            DeskFixture.item(102, from: "lin@example.test", name: "Lin Mori", subject: "Plans"),
            DeskFixture.item(103, from: "otto@example.test", name: "Otto Brand", subject: "Invoice",
                             account: Fixture.work),
            DeskFixture.item(104, from: "news@example.test", name: "News", subject: "Weekly", needs: false,
                             importance: 1, safe: true, account: Fixture.work),
        ]))
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        let desk = Desk()
        desk.use(app, calls: server)
        await desk.brief.keepTallied()?.value
        await until { desk.brief.needs.count == 3 }
        app.place = .allInboxes
        let every = try XCTUnwrap(MailboxTable.briefLine(desk.brief, mailbox: app.mailbox))
        XCTAssertEqual(every.tally, "3 need you · 3 waiting · 1 can wait", "every account's")
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        let ada = try XCTUnwrap(MailboxTable.briefLine(desk.brief, mailbox: app.mailbox))
        XCTAssertEqual(ada.tally, "2 need you · 0 waiting · 0 can wait", "Ada's alone, as the rail counts there")
        XCTAssertEqual(ada.gist, "Lin and Grace need you.", "and names who, in Ada's Inbox alone")
        XCTAssertEqual(desk.rail.needs(in: Fixture.ada, grouped: false), 2)
        app.place = .folder(account: Fixture.work, folder: "INBOX")
        let work = try XCTUnwrap(MailboxTable.briefLine(desk.brief, mailbox: app.mailbox))
        XCTAssertEqual(work.tally, "1 need you · 0 waiting · 1 can wait")
        app.place = .folder(account: Fixture.ada, folder: "Archive")
        XCTAssertNil(MailboxTable.briefLine(desk.brief, mailbox: app.mailbox), "no line over a folder")
        withExtendedLifetime(desk) {}
    }

    /// The round's word was missed (the stream reconnecting, say): Everything and back reads the brief's line with
    /// the list, rather than leave it saying nothing needs you over a list that says otherwise.
    func testAChangeOfTabReadsTheBriefsLineWithTheList() async {
        let server = server()
        let (app, desk) = await opened(server)
        summarize(server)
        let digests = server.asked(API.Get.Digest.path).count

        app.mailbox.tab = .all

        await until { desk.brief.needs.count == 1 }
        XCTAssertGreaterThan(server.asked(API.Get.Digest.path).count, digests)
        app.mailbox.tab = .needs
        await until { app.mailbox.facts.counts?.needsYou == 1 && app.list?.total == 1 }
        XCTAssertEqual(app.mailbox.facts.counts?.needsYou, UInt32(desk.brief.needs.count))
        withExtendedLifetime(desk) {}
    }

    func testSummariesLandingReadTheListOnScreen() {
        XCTAssertTrue(MailApp.refreshesTheList(Self.landed))
    }
}

/// A long conversation archived from the Inbox: the core answers once it has accepted all twenty of its messages,
/// before their moves reach the mail server and an event says so. The rail's Needs you and the brief's line over the
/// list drop it at that answer, as the Needs you tab does, not at the event or when the next mail comes.
@MainActor
final class MailboxFilingTalliesTests: XCTestCase {
    func testArchivingALongConversationDropsItFromTheRailAndTheBriefsLineWithNoEvent() async throws {
        // The conversation's twenty messages each need you; two other messages do too.
        let thread = (201...220).map {
            DeskFixture.item($0, from: "otto@example.test", name: "Otto Brand", subject: "Re: Guild hall roof repair schedule",
                             thread: "t-roof")
        }
        let others = [DeskFixture.item(101, from: "grace@example.test", name: "Grace Hopper", subject: "Figures"),
                      DeskFixture.item(102, from: "lin@example.test", name: "Lin Mori", subject: "Plans")]
        let conversation = Fixture.row(220, count: 20, thread: "t-roof", needs: true, from: "Otto Brand",
                                       subject: "Re: Guild hall roof repair schedule")
        let server = Fixture.server(rows: [conversation, Fixture.row(101, needs: true), Fixture.row(102, needs: true)])
        server.on("GET", API.Get.Digest.path, DeskFixture.digest(items: thread + others))
        server.comesTo { done in
            // Accepted: the digest leaves them out from now on.
            server.on("GET", API.Get.Digest.path, DeskFixture.digest(items: others))
            done.count = 20
        }
        let app = MailApp()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        let desk = Desk()
        desk.use(app, calls: server)
        await desk.brief.keepTallied()?.value
        app.openList()
        await until { app.list?.row(at: 0) != nil }
        XCTAssertEqual(desk.rail.needs(in: nil, grouped: true), 3, "the conversation once, and the two others")
        XCTAssertEqual(desk.brief.needs.count, 3)
        let digests = server.asked(API.Get.Digest.path).count

        let took = await app.mailbox.fileNow(.archive, rows: [try XCTUnwrap(app.list?.row(at: 0))])
        XCTAssertTrue(took)
        XCTAssertEqual(server.commands, [.file(verb: .archive, rows: [MailCopy(conversation).whole("t-roof")])])

        // No event is heard yet: the command's answer reads the tallies again.
        await until { desk.rail.needs(in: nil, grouped: true) == 2 && desk.brief.needs.count == 2 }
        XCTAssertGreaterThan(server.asked(API.Get.Digest.path).count, digests, "the digest read again")
        XCTAssertEqual(BriefLine(needs: desk.brief.needs, waiting: 0, canWait: 0).tally,
                       "2 need you · 0 waiting · 0 can wait", "the brief's line over the list")
        withExtendedLifetime(desk) {}
    }
}
