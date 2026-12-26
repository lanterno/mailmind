import AppKit
import Observation
import XCTest

/// The rows' shapes and words, the day heads, the brief's row and the table's brief row and heights: what the
/// mockup's `.row` and `rowHTML()` decide, on fictional mail.
@MainActor
final class MeadowRowsTests: XCTestCase {
    // MARK: How tall a row is

    func testEachShapeIsAsTallAsThePageLaysItOut() {
        let comfortable = RowMeasure(.comfortable)
        // 10 + 20.3 + 2 + 20.3 + 4 + 2 × 19.575 + 7 + 22 + 11
        XCTAssertEqual(comfortable.height(RowShape(gist: true, chips: true)), 136)
        XCTAssertEqual(comfortable.height(RowShape(gist: true)), 107)
        // 10 + 20.3 + 2 + 20.3 + 3 + 18.85 + 7 + 22 + 11
        XCTAssertEqual(comfortable.height(RowShape(chips: true)), 114)
        XCTAssertEqual(comfortable.height(RowShape()), 85)
        // A day's head is 31 over the row.
        XCTAssertEqual(comfortable.height(RowShape(head: true, gist: true)), 138)
    }

    func testDensitiesTightenTheRowsAndCompactDropsTheChips() {
        let cozy = RowMeasure(.cozy), compact = RowMeasure(.compact)
        XCTAssertEqual(cozy.padTop, 7)
        XCTAssertEqual(cozy.gistLine, 13.5 * 1.35, accuracy: 0.001)
        XCTAssertLessThan(cozy.height(RowShape(gist: true, chips: true)), 136)
        XCTAssertEqual(compact.gistLines, 1)
        XCTAssertEqual(compact.height(RowShape(gist: true, chips: true)), compact.height(RowShape(gist: true)))
        XCTAssertNil(compact.stops(RowShape(chips: true)).chips)
        // Never shorter than the avatar and its padding.
        XCTAssertGreaterThanOrEqual(compact.height(RowShape()), 4 + 34 + 5)
    }

    func testAShapePacksIntoAByte() {
        for head in [false, true] {
            for gist in [false, true] {
                for chips in [false, true] {
                    for oneLine in [false, true] {
                        for bare in [false, true] {
                            let shape = RowShape(head: head, gist: gist, chips: chips, oneLine: oneLine, bare: bare)
                            XCTAssertEqual(RowShape(packed: shape.packed), shape)
                        }
                    }
                }
            }
        }
        XCTAssertNil(RowShape(packed: 0), "zero is a row not worked out yet")
    }

    func testASummaryThatFitsOnOneLineTakesOne() {
        let comfortable = RowMeasure(.comfortable), cozy = RowMeasure(.cozy), compact = RowMeasure(.compact)
        // 10 + 20.3 + 2 + 20.3 + 4 + 19.575 + 7 + 22 + 11: the chips right under the one line.
        XCTAssertEqual(comfortable.height(RowShape(gist: true, chips: true, oneLine: true)), 116)
        XCTAssertEqual(comfortable.height(RowShape(head: true, gist: true, oneLine: true)), 31 + 87)
        XCTAssertEqual(cozy.height(RowShape(gist: true, oneLine: true)),
                       cozy.height(RowShape(gist: true)) - (13.5 * 1.35).rounded(), accuracy: 1)
        XCTAssertEqual(compact.height(RowShape(gist: true, oneLine: true)), compact.height(RowShape(gist: true)),
                       "compact shows one line of any summary")
        XCTAssertFalse(RowShape(oneLine: true).oneLine, "only a summary has lines")

        // The summary has the row's width less the list's sides, the avatar and the padding.
        XCTAssertEqual(RowMeasure.room(420), 420 - 12 - 55 - 10)
        XCTAssertTrue(RowMeasure.fits(343, in: 420))
        XCTAssertFalse(RowMeasure.fits(343.5, in: 420))
        let short = RowFaces.gistWidth("Stub summary."), long = RowFaces.gistWidth(Self.middle)
        XCTAssertTrue(RowMeasure.fits(short, in: 300))
        XCTAssertTrue(RowMeasure.fits(long, in: 420))
        XCTAssertFalse(RowMeasure.fits(long, in: 300))
        let row = Fixture.row(1, action: "Stub action", summary: "Stub summary.")
        XCTAssertEqual(RowShape.of(row, head: false, rowWidth: 420).shape,
                       RowShape(gist: true, chips: true, oneLine: true))
        XCTAssertEqual(RowShape.of(row, head: false, rowWidth: 420).gistWidth, short)
        let snippet = Fixture.row(2)
        XCTAssertNil(RowShape.of(snippet, head: false, rowWidth: 420).gistWidth, "a snippet has one line anyway")
    }

    /// A row with no summary and an empty snippet (spam the classifier tagged, read before any summary) leaves no
    /// empty line under its subject: its chips stand right under it, as the page's empty line takes no room.
    func testARowWithNothingUnderItsSubjectClosesUp() {
        let comfortable = RowMeasure(.comfortable)
        // 10 + 20.3 + 2 + 20.3 + 7 + 22 + 11
        XCTAssertEqual(comfortable.height(RowShape(chips: true, bare: true)), 93)
        let stops = comfortable.stops(RowShape(chips: true, bare: true))
        XCTAssertEqual(stops.chips ?? 0, stops.subject + RowMeasure.line + RowMeasure.chipsGap, accuracy: 0.001)
        // 10 + 20.3 + 2 + 20.3 + 11, which the avatar's 10 + 34 + 11 fits in.
        XCTAssertEqual(comfortable.height(RowShape(bare: true)), 64)
        XCTAssertFalse(RowShape(gist: true, bare: true).bare, "a summary is something under it")

        var spam = Fixture.row(3, junk: true)
        spam.snippet = ""
        XCTAssertEqual(RowShape(spam, head: false), RowShape(chips: true, bare: true))
        spam.snippet = "  \n"
        XCTAssertTrue(RowShape(spam, head: false).bare, "white space is nothing to show")
        spam.snippet = "Claim your prize"
        XCTAssertEqual(RowShape(spam, head: false), RowShape(chips: true), "a snippet keeps its line")
    }

    /// A summary that fits on one line of a row 420 wide, and needs two in a row 300 wide.
    private nonisolated static let middle = "Asks which hike you'd like on Saturday morning."

    func testARowDrawsItsSummaryInTheLinesItsHeightMadeRoomFor() throws {
        let inks = RowInks.of(.day, light: .day, highContrast: false)
        // The owner's row: a summary of a few words, then a next step's chip, under a day's head and not.
        let row = Fixture.row(1, action: "Stub action", summary: "Stub summary.")
        for density in [API.Density.comfortable, .cozy] {
            for head in [nil, "Today"] {
                let measure = RowMeasure(density)
                let shape = RowShape.of(row, head: head != nil, rowWidth: 420).shape
                XCTAssertTrue(shape.oneLine)
                let stops = measure.stops(shape)
                let chips = try XCTUnwrap(stops.chips)
                let cell = MailRowCell()
                cell.frame = NSRect(x: 0, y: 0, width: 420, height: stops.height)
                cell.show(row, head: head, acts: [], look: RowLook(inks: inks, measure: measure, accounts: []))
                // The chip's wash, by its left end, stands where the one line's height puts it.
                let x = RowMeasure.listSide + RowMeasure.textX + 4
                XCTAssertTrue(near(try colour(cell, x: x, y: chips + 11), inks.sunWash),
                              "\(density) \(head ?? "no head"): the chip right under the summary's one line")
                XCTAssertFalse(near(try colour(cell, x: x, y: chips - 4), inks.sunWash),
                               "\(density) \(head ?? "no head"): nothing of the chip above it")
            }
        }
    }

    /// The colour `cell` draws at `x`, `y`, as the screen would show it.
    private func colour(_ cell: NSView, x: CGFloat, y: CGFloat) throws -> NSColor {
        let rep = try XCTUnwrap(cell.bitmapImageRepForCachingDisplay(in: cell.bounds))
        cell.cacheDisplay(in: cell.bounds, to: rep)
        let scale = CGFloat(rep.pixelsWide) / cell.bounds.width
        let colour = try XCTUnwrap(rep.colorAt(x: Int(x * scale), y: Int(y * scale)))
        return try XCTUnwrap(colour.usingColorSpace(.sRGB))
    }

    private func near(_ a: NSColor, _ b: NSColor) -> Bool {
        guard let b = b.usingColorSpace(.sRGB) else { return false }
        return abs(a.redComponent - b.redComponent) + abs(a.greenComponent - b.greenComponent)
            + abs(a.blueComponent - b.blueComponent) < 0.06
    }

    // MARK: What a row says

    func testTheThirdLineIsTheSummaryTheAmountOrTheSnippet() {
        var row = Fixture.row(1, summary: "Ada asks to move the launch.")
        XCTAssertEqual(RowWords.third(row), .gist("Ada asks to move the launch."))
        row = Fixture.row(2)
        XCTAssertEqual(RowWords.third(row), .preview("A line of fictional mail, number 2."))
        row.bucket = "receipts/transactional"
        row.snippet = "Order 7 · Total $48.00"
        guard case .amount(let money, let snippet) = RowWords.third(row) else { return XCTFail("no amount") }
        XCTAssertEqual(money, Ledger.money("$", 48), "the extracted amount in the reader’s locale")
        XCTAssertEqual(snippet, "Order 7 · Total $48.00")
        XCTAssertTrue(RowShape(row, head: false) == RowShape(), "an amount takes the snippet's one line")
    }

    func testChipsAreTheNextStepInSunlightAndAJunkTag() {
        let needs = Fixture.row(1, action: "Reply by Friday")
        XCTAssertEqual(RowWords.chips(needs), [RowWords.Chip(text: "Reply by Friday", tone: .sun)])
        XCTAssertTrue(RowWords.needs(needs))
        let junk = Fixture.row(2, junk: true)
        XCTAssertEqual(RowWords.chips(junk), [RowWords.Chip(text: "promo", tone: .plain)])
        XCTAssertFalse(RowWords.needs(junk))
        XCTAssertEqual(RowWords.chips(Fixture.row(3)), [])
    }

    func testInitialsComeFromTheNameElseTheAddress() {
        XCTAssertEqual(RowWords.initials(name: "Ren Takeda", address: "ren@example.test"), "RT")
        XCTAssertEqual(RowWords.initials(name: "", address: "news@example.test"), "N")
    }

    // MARK: Whom a row names

    private static let mine = SendGuard.mineSet([Fixture.ada, Fixture.work])
    private static let lin = Addressee(name: "Lin Mori", address: "lin@example.test")
    private static let bea = Addressee(name: nil, address: "bea@example.test")

    /// A row of Ada's own mail: from her address, to `to` and `more` besides.
    private func yours(_ to: [Addressee], more: UInt32 = 0, from: String = Fixture.ada) -> MessageRow {
        Fixture.row(1, folder: "Sent", from: "Ada Park", fromAddr: from, to: to, more: more)
    }

    func testMailFromSomeoneElseIsNamedByItsSenderWhoeverItWentTo() {
        let row = Fixture.row(1, from: "Ren Takeda", to: [Self.lin, Self.bea], more: 3)
        XCTAssertEqual(RowWords.who(row, mine: Self.mine),
                       RowWords.Who(name: "Ren Takeda", avatarName: "Ren Takeda", avatarAddress: "ren.takeda@example.test"))
    }

    func testYourOwnMailIsNamedByWhomItWentToAndTheFirstOfThemInTheAvatar() {
        XCTAssertEqual(RowWords.who(yours([Self.lin]), mine: Self.mine),
                       RowWords.Who(name: "To Lin", avatarName: "Lin Mori", avatarAddress: "lin@example.test"))
        XCTAssertEqual(RowWords.who(yours([Self.lin, Self.bea], more: 2), mine: Self.mine).name,
                       "To Lin, bea@example.test +2")
        XCTAssertEqual(RowWords.who(yours([Addressee(name: "Parcel Service", address: "help@parcel.example.test")]),
                                    mine: Self.mine).name, "To Parcel Service", "an organisation's name whole")
    }

    func testYourOwnIsFromAnyOfYourAddressesTaggedOrInCapitals() {
        for from in ["ada+news@example.test", "Work@Example.test"] {
            XCTAssertEqual(RowWords.who(yours([Self.lin], from: from), mine: Self.mine).name, "To Lin", from)
        }
    }

    func testYouAreLeftOutOfWhomYourOwnWentTo() {
        let ada = Addressee(name: "Ada", address: "ADA@example.test")
        XCTAssertEqual(RowWords.who(yours([ada, Self.lin], more: 1), mine: Self.mine).name, "To Lin +1")
        // A note to yourself, or a draft that names no one yet, is named by who wrote it.
        XCTAssertEqual(RowWords.who(yours([Addressee(name: nil, address: "ada+notes@example.test")]),
                                    mine: Self.mine).name, "Ada Park")
        XCTAssertEqual(RowWords.who(yours([]), mine: Self.mine).name, "Ada Park")
        XCTAssertEqual(RowWords.who(yours([Self.lin]), mine: []).name, "Ada Park", "before your addresses are known")
    }

    func testTheBriefsCardNamesYourOwnAsTheListDoes() {
        let item = API.DigestItem(account: Fixture.ada, action: "", commitmentWorthy: false, flagged: false,
                                  folder: "INBOX", fromAddr: Fixture.ada, fromName: "Ada Park", hasAttach: false, key: 1,
                                  kind: "imap", link: "", needsYou: true, replyWorthy: true, safeToFile: false,
                                  seen: false, sentTo: [API.Addressee(addr: "lin@example.test", name: "Lin Mori")],
                                  sentToMore: 0, subject: "Notes", uid: 1, when: "Mon")
        XCTAssertEqual(RowWords.who(item, mine: Self.mine).name, "To Lin")
        XCTAssertEqual(RowWords.named(item, mine: Self.mine), "To Lin", "the read and tidy rows name it so too")
        var nameless = item
        nameless.fromName = nil
        nameless.fromAddr = nil
        XCTAssertEqual(RowWords.named(nameless, mine: Self.mine), "—", "a card that names no one has a dash")
    }

    func testARowOfYourOwnSaysWhomItWentToAndDrawsTheirInitials() throws {
        let cell = MailRowCell()
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: [Fixture.ada])
        cell.show(yours([Self.lin, Self.bea], more: 1), head: nil, acts: [], look: look)
        let said = try XCTUnwrap(cell.accessibilityLabel())
        XCTAssertTrue(said.contains("To Lin, bea@example.test +1"), said)
        XCTAssertFalse(said.contains("Ada Park"), said)
        cell.show(Fixture.row(2, from: "Ren Takeda", to: [Self.lin]), head: nil, acts: [], look: look)
        XCTAssertTrue(try XCTUnwrap(cell.accessibilityLabel()).contains("Ren Takeda"))
    }

    func testARowsButtonsFollowItsFolder() {
        XCTAssertEqual(RowAct.shown(role: "trash"), [.restore])
        XCTAssertEqual(RowAct.shown(role: "archive"), [.toInbox, .delete, .snooze])
        XCTAssertEqual(RowAct.shown(role: "inbox"), [.file, .delete, .snooze])
        XCTAssertEqual(RowAct.shown(role: nil), [.file, .delete, .snooze])
    }

    // MARK: Days

    func testDaysAreTodayYesterdayThePastWeekAndEarlier() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let now = Date(timeIntervalSince1970: 1_790_000_000)  // a Tuesday afternoon, UTC
        XCTAssertEqual(DayGroup.of(1_790_000_000 - 60, now: now, calendar: calendar), "Today")
        XCTAssertEqual(DayGroup.of(1_790_000_000 - 86_400, now: now, calendar: calendar), "Yesterday")
        XCTAssertEqual(DayGroup.of(1_790_000_000 - 3 * 86_400, now: now, calendar: calendar), "Past week")
        XCTAssertEqual(DayGroup.of(1_790_000_000 - 9 * 86_400, now: now, calendar: calendar), "Earlier")
    }

    func testAHeadStandsOverEachDaysFirstRowOnly() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let now = Date(timeIntervalSince1970: 1_790_000_000)
        let first = Fixture.row(1, date: 1_790_000_000 - 60), second = Fixture.row(2, date: 1_790_000_000 - 120)
        let older = Fixture.row(3, date: 1_790_000_000 - 86_400)
        XCTAssertEqual(DayGroup.head(first, after: .none, now: now, calendar: calendar), "Today")
        XCTAssertNil(DayGroup.head(second, after: .some(first), now: now, calendar: calendar))
        XCTAssertEqual(DayGroup.head(older, after: .some(second), now: now, calendar: calendar), "Yesterday")
        XCTAssertNil(DayGroup.head(older, after: .some(nil), now: now, calendar: calendar),
                     "the row before isn't read yet")
        XCTAssertNil(DayGroup.head(first, after: .some(older), now: now, calendar: calendar), "not newest first")
        XCTAssertNil(DayGroup.head(Fixture.row(1, date: 0), after: .none, now: now, calendar: calendar),
                     "a search's rows say no day")
        XCTAssertTrue(DayGroup.sections(.allInboxes))
        XCTAssertTrue(DayGroup.sections(.folder(account: Fixture.ada, folder: "INBOX")))
        XCTAssertFalse(DayGroup.sections(.virtual(.snoozed, account: nil)))
        XCTAssertFalse(DayGroup.sections(.search(Search(q: "from:ada"))))
    }

    // MARK: The brief's row

    func testTheBriefsRowTalliesAndNamesWhoNeedsYou() throws {
        let needs = BriefWords.needsYou(DeskFixture.digest().items)
        let line = BriefLine(needs: needs, waiting: 1, canWait: 5, now: Date(timeIntervalSince1970: 1_790_000_000),
                             locale: Locale(identifier: "en_GB"))
        XCTAssertEqual(line.tally, "3 need you · 1 waiting · 5 can wait")
        XCTAssertEqual(line.gist, "Grace, Alan and Riverside School need you.", "a school is no person called Riverside")
        XCTAssertTrue(line.needs)
        XCTAssertEqual(BriefLine.who([]), "Nothing needs you. The rest can wait.")
        XCTAssertEqual(BriefLine.who(Array(needs.prefix(1))), "Grace needs you.")
        let more = needs + [DeskFixture.item(110, from: "mira@example.test", name: "Mira Okafor", subject: "Signs")]
        XCTAssertEqual(BriefLine.who(more), "Grace, Alan and 2 others need you.")
    }

    // MARK: The table

    private func table(rows: [MessageRow] = Fixture.inbox, brief: BriefLine?) async throws
        -> (MailApp, MailListModel, MailboxTableController) {
        let app = MailApp()
        app.mailbox.standIn = Fixture.server(rows: rows)
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        app.openList()
        let list = try XCTUnwrap(app.list)
        await until { list.row(at: 0) != nil }
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: app.mailbox.accounts)
        let controller = MailboxTableController(list: list, mailbox: app.mailbox, look: look, sections: true)
        controller.setBrief(brief, chosen: false)
        controller.scrollView.frame = NSRect(x: 0, y: 0, width: 420, height: 800)
        controller.table.reloadData()
        return (app, list, controller)
    }

    func testTheBriefsRowComesFirstAndOpensTheBrief() async throws {
        let brief = BriefLine(needs: [], waiting: 0, canWait: 0)
        let (app, list, controller) = try await table(brief: brief)
        let table = controller.table
        XCTAssertEqual(table.numberOfRows, list.total + 1)
        XCTAssertNil(controller.position(0))
        XCTAssertEqual(controller.position(1), 0)
        // "Nothing needs you. The rest can wait." takes one line.
        XCTAssertEqual(table.rect(ofRow: 0).height,
                       RowMeasure(.comfortable).height(RowShape(gist: true, oneLine: true)))
        // The first mail row starts a day and needs you: a head, the summary on one line and its chip.
        XCTAssertEqual(table.rect(ofRow: 1).height, RowMeasure(.comfortable).height(
            RowShape(head: true, gist: true, chips: true, oneLine: true)))
        // Choosing the brief's row alone opens the brief and chooses no mail; with mail, it is left out.
        XCTAssertEqual(controller.tableView(table, selectionIndexesForProposedSelection: IndexSet(integer: 0)), [])
        XCTAssertEqual(app.place, .desk(.brief))
        XCTAssertEqual(controller.tableView(table, selectionIndexesForProposedSelection: IndexSet([0, 1, 2])),
                       IndexSet([1, 2]))
    }

    /// The Inbox kept its TODAY head, and the brief's row its date, past midnight: the heads were worked out only as
    /// rows changed. A new day (`AppStatus.today`, moved on at midnight, as the clock or zone is set, and on waking)
    /// works every head out again, and the brief's line says the new date.
    func testANewDayWorksTheHeadsAndTheBriefsDateOutAgain() async throws {
        let (_, _, controller) = try await table(brief: BriefLine(needs: [], waiting: 0, canWait: 0))
        let window = shown(controller)
        defer { window.close() }
        let calendar = Calendar.current
        // The fixture's newest mail came ten minutes before this.
        var clock = Date(timeIntervalSince1970: 1_790_000_000)
        controller.clock = { clock }
        controller.setDay(calendar.startOfDay(for: Date()))
        controller.setDay(calendar.startOfDay(for: clock))
        func head(_ row: Int) -> String? {
            (controller.table.view(atColumn: 0, row: row, makeIfNecessary: true) as? MailRowCell)?.head
        }
        XCTAssertEqual(head(1), "Today")

        clock = clock.addingTimeInterval(24 * 3600)
        controller.setDay(calendar.startOfDay(for: clock))
        XCTAssertEqual(head(1), "Yesterday", "the next day, the same mail is yesterday's")
        clock = clock.addingTimeInterval(7 * 24 * 3600)
        controller.setDay(calendar.startOfDay(for: clock))
        XCTAssertEqual(head(1), "Earlier")

        // The day itself: it moves on only as the day changes, and the brief's line says the day it is made on.
        let status = AppStatus(newMail: NewMailAlerts(notifier: SystemNotifier.Silent(), isActive: { true },
                                                      badge: { _ in }, announce: { _ in }))
        let today = status.today
        status.dayMayHaveChanged(now: today.addingTimeInterval(3600))
        XCTAssertEqual(status.today, today, "the same day")
        let changed = Flag()
        withObservationTracking { _ = status.today } onChange: { changed.on = true }
        let tomorrow = try XCTUnwrap(calendar.date(byAdding: .day, value: 1, to: today))
        status.dayMayHaveChanged(now: tomorrow.addingTimeInterval(60))
        XCTAssertEqual(status.today, tomorrow)
        XCTAssertTrue(changed.on, "the list, which reads it, is drawn again")
        let line = { (now: Date) in BriefLine(needs: [], waiting: 0, canWait: 0, now: now, locale: Locale(identifier: "en_GB")) }
        XCTAssertNotEqual(line(today.addingTimeInterval(23 * 3600)).date, line(tomorrow.addingTimeInterval(60)).date)
    }

    private final class Flag: @unchecked Sendable {
        var on = false
    }

    func testTheBriefBesideAnAccountsInboxKeepsItsList() async throws {
        let app = MailApp()
        app.mailbox.standIn = Fixture.server()
        await app.mailbox.refresh()
        app.mailbox.tab = .all
        let work = Place.folder(account: Fixture.work, folder: "INBOX")
        app.place = work
        await until { app.list?.row(at: 0) != nil }
        let list = try XCTUnwrap(app.list)
        app.place = .desk(.brief)
        XCTAssertEqual(app.listed, work)
        XCTAssertTrue(app.list === list, "the list, and where it was scrolled, stay as they were")
        app.mailbox.chose([try XCTUnwrap(list.row(at: 2))])
        XCTAssertEqual(app.place, work, "a row chosen beside the brief goes back to the Inbox it is in")
        app.place = .folder(account: Fixture.work, folder: "[Gmail]/Sent Mail")
        app.place = .desk(.brief)
        XCTAssertEqual(app.listed, .allInboxes, "from any other list the brief stands beside every Inbox")
    }

    func testArrowingOntoTheBriefsRowShowsItAndOnlyAClickOrReturnOpensIt() async throws {
        let brief = BriefLine(needs: [], waiting: 0, canWait: 0)
        let (app, _, controller) = try await table(brief: brief)
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table
        var opened: [Bool] = []
        app.mailbox.opensBrief = { deliberately in
            opened.append(deliberately)
            app.place = .desk(.brief)
            controller.setBrief(brief, chosen: true)
        }
        func key(_ characters: String, _ code: UInt16, _ flags: NSEvent.ModifierFlags = []) throws -> NSEvent {
            try XCTUnwrap(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                                           windowNumber: window.windowNumber, context: nil, characters: characters,
                                           charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
        }
        // A click proposes the brief's row alone, with no key pressed.
        _ = controller.tableView(table, selectionIndexesForProposedSelection: IndexSet(integer: 0))
        XCTAssertEqual(opened, [true])

        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        table.keyDown(with: try key("\u{F700}", 126, [.numericPad, .function]))
        XCTAssertEqual(opened, [true, false], "↑ onto the brief's row only shows it")
        table.keyDown(with: try key("\r", 36))
        XCTAssertEqual(opened, [true, false, true], "Return opens it")
    }

    func testChoosingARowTellsTheMailboxItsMail() async throws {
        let (app, list, controller) = try await table(brief: BriefLine(needs: [], waiting: 0, canWait: 0))
        controller.table.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: false)
        XCTAssertEqual(app.mailbox.chosenRows.map(MailCopy.init), [MailCopy(try XCTUnwrap(list.row(at: 1)))])
        controller.press(.check, row: 3)
        XCTAssertEqual(app.mailbox.chosenRows.count, 2, "a row's check box adds it to the rows chosen")
        controller.press(.check, row: 3)
        XCTAssertEqual(app.mailbox.chosenRows.count, 1, "and takes it out again")
    }

    func testACheckBoxMarksItsRowAloneAndOpensNothing() async throws {
        let (app, list, controller) = try await table(brief: nil)
        controller.press(.check, row: 2)
        XCTAssertEqual(app.mailbox.marked, [MailCopy(try XCTUnwrap(list.row(at: 2)))])
        XCTAssertTrue(app.mailbox.marking, "one row checked is marked, and the bulk bar shows for it")
        XCTAssertNil(app.selection.copy, "and nothing opens")
        XCTAssertEqual(controller.table.selectedRowIndexes, IndexSet(integer: 2))
        XCTAssertEqual(PaneEmptyWords.of(app).title, "1 selected", "the empty pane says what the bulk bar holds")
        controller.press(.check, row: 2)
        XCTAssertFalse(app.mailbox.marking)
        XCTAssertTrue(app.mailbox.chosenRows.isEmpty)
        XCTAssertTrue(controller.table.selectedRowIndexes.isEmpty)
    }

    /// A click with ⌘ held, as AppKit sends it to the table.
    func testAClickWithCommandHeldMarksItsRowAndOpensNothing() async throws {
        let (app, list, controller) = try await table(brief: nil)
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table
        let at = table.convert(NSPoint(x: 200, y: table.rect(ofRow: 1).maxY - 8), to: nil)
        table.mouseDown(with: try XCTUnwrap(NSEvent.mouseEvent(
            with: .leftMouseDown, location: at, modifierFlags: .command, timestamp: 0,
            windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)))
        XCTAssertEqual(app.mailbox.marked, [MailCopy(try XCTUnwrap(list.row(at: 1)))])
        XCTAssertTrue(app.mailbox.marking)
        XCTAssertNil(app.selection.copy)
        XCTAssertEqual(table.selectedRowIndexes, IndexSet(integer: 1))
    }

    func testMarkedRowsShowTheirChecksAndTheRowOpenBesideThemShowsAsChosen() async throws {
        let (app, _, controller) = try await table(brief: nil)
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table
        func state(_ row: Int) throws -> RowState {
            try XCTUnwrap(table.view(atColumn: 0, row: row, makeIfNecessary: false) as? MailRowCell).state
        }
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        XCTAssertTrue(try state(1).chosen)
        XCTAssertFalse(try state(1).checked)
        app.mailbox.markOpen()
        controller.follow(app.mailbox.marks, scroll: false)
        XCTAssertTrue(try state(1).checked, "a row marked alone shows its check")
        XCTAssertTrue(try state(3).selecting, "and every row its box")
        app.mailbox.move(by: 1)
        // As the window passes the row open to the table as it draws again.
        controller.setCursor(app.selection.copy)
        XCTAssertTrue(try state(2).chosen, "the row the keyboard is on shows as the open one does")
        XCTAssertFalse(try state(2).checked)
        XCTAssertTrue(try state(1).checked)
        XCTAssertFalse(try state(1).chosen, "and the marked row only as marked")
    }

    func testWithoutTheBriefRowsArePositions() async throws {
        let (_, list, controller) = try await table(brief: nil)
        XCTAssertEqual(controller.table.numberOfRows, list.total)
        XCTAssertEqual(controller.position(0), 0)
    }

    /// A draft waiting to go later says when in its time's place: a draft's row only, and only while it waits.
    func testADraftWaitingToGoLaterSaysWhenInItsTimesPlace() async throws {
        let rows = [Fixture.row(1, folder: "Drafts", subject: "Second try", when: "just now"),
                    Fixture.row(2, folder: "INBOX", subject: "Second try", when: "10:42"),
                    Fixture.row(3, folder: "Drafts", subject: "Half written", when: "4h ago")]
        let (app, _, controller) = try await table(rows: rows, brief: nil)
        app.mailbox.draftWhen = { $0.subject == "Second try" ? "Scheduled · tomorrow 9:00" : nil }
        let window = shown(controller)
        defer { window.close() }
        defer { withExtendedLifetime(app) {} }
        controller.redrawShown()
        func when(_ row: Int) throws -> String? {
            let view = controller.table.view(atColumn: 0, row: row, makeIfNecessary: false)
            return try XCTUnwrap(view as? MailRowCell).row?.when
        }
        XCTAssertEqual(try when(0), "Scheduled · tomorrow 9:00")
        XCTAssertEqual(try when(1), "10:42", "a message with the same subject elsewhere is another")
        XCTAssertEqual(try when(2), "4h ago")
        app.mailbox.draftWhen = nil
        controller.redrawShown()
        XCTAssertEqual(try when(0), "just now", "gone or cancelled, it says when it was saved")
    }

    func testARowSaysItsAccountWhereTheListHoldsSeveral() async throws {
        let (app, _, controller) = try await table(brief: nil)
        let window = shown(controller)
        defer { window.close() }
        // The mailbox names the accounts, and the table holds it weakly: the window's app keeps it.
        defer { withExtendedLifetime(app) {} }
        func said(_ row: Int) throws -> String {
            let view = controller.table.view(atColumn: 0, row: row, makeIfNecessary: false)
            let cell = try XCTUnwrap(view as? MailRowCell)
            return try XCTUnwrap(cell.accessibilityLabel())
        }
        let first = try said(0), second = try said(1)
        XCTAssertTrue(first.contains("Account: Ada"), first)
        XCTAssertTrue(second.contains("Account: work"), "its account is only a coloured dot on screen")
        controller.setShowsAccount(false)
        let alone = try said(0)
        XCTAssertFalse(alone.contains("Account"), "one account's own folder says none")
    }

    /// Ada's Inbox, one row a message.
    private static let inbox = MailList.folder(account: Fixture.ada, folder: "INBOX", grouped: false, only: nil)

    func testARowAfterAPageThatCameLateDrawsTheHeadItsHeightMadeRoomFor() async throws {
        let now = Int64(Date().timeIntervalSince1970)
        // The first 149 rows' mail is from the past week, the rest a month old: row 149 starts "Earlier".
        let core = LateRows(before: 149)
        core.lists { _ in
            FakeCore.Listed(total: 650) { Fixture.row($0 + 1, date: now - ($0 < 149 ? 3 : 30) * 86_400 - Int64($0)) }
        }
        let list = MailListModel(Self.inbox, calls: core)
        list.start()
        await until { list.row(at: 0) != nil }
        let app = MailApp()
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: [Fixture.ada])
        let controller = MailboxTableController(list: list, mailbox: app.mailbox, look: look, sections: true)
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table

        // Down at the foot the top is let go; back up, the row that starts the month is held before the one above it.
        table.scrollRowToVisible(649)
        await until { list.row(at: 640) != nil && list.row(at: 0) == nil }
        core.gate.shut()
        // Row 200 at the top holds from row 149, 50 above the row the screen starts at.
        table.scrollRowToVisible(200)
        await until { list.row(at: 149) != nil }
        table.scrollRowToVisible(149)
        table.layoutSubtreeIfNeeded()
        XCTAssertNil(list.row(at: 148))
        let before = try XCTUnwrap(table.view(atColumn: 0, row: 149, makeIfNecessary: false) as? MailRowCell)
        XCTAssertNil(before.head, "the row before it isn't here yet")
        core.gate.open()
        await until { list.row(at: 148) != nil }
        table.layoutSubtreeIfNeeded()

        let cell = try XCTUnwrap(table.view(atColumn: 0, row: 149, makeIfNecessary: false) as? MailRowCell)
        XCTAssertEqual(table.rect(ofRow: 149).height, RowMeasure(.comfortable).height(RowShape(head: true)))
        XCTAssertEqual(cell.head, "Earlier", "it draws the head its height made room for")
        withExtendedLifetime(app) {}
    }

    func testNewMailAboveMeasuresAgainOnlyTheRowsWhoseHeightCanChange() async throws {
        let now = Int64(Date().timeIntervalSince1970)
        let total = 100_000
        let core = FakeCore(), above = Locked(0)
        // Three of today's, then mail from days ago: the fourth row starts a day, until new mail comes above it.
        core.lists { _ in
            let added = above.value
            return FakeCore.Listed(total: total + added) { position in
                let index = position - added
                return Fixture.row(index < 0 ? 500_000 + position : index + 1,
                                   date: now - (index < 3 ? 60 : 3 * 86_400) - Int64(index))
            }
        }
        let list = MailListModel(Self.inbox, calls: core)
        list.start()
        await until { list.row(at: 0) != nil }
        let app = MailApp()
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: [Fixture.ada])
        let controller = MailboxTableController(list: list, mailbox: app.mailbox, look: look, sections: true)
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table
        func height(_ position: Int, head: Bool) throws -> CGFloat {
            RowMeasure(.comfortable).height(RowShape(try XCTUnwrap(list.row(at: position)), head: head))
        }
        let started = try height(3, head: true)
        XCTAssertEqual(table.rect(ofRow: 3).height, started)

        let noted = try await NotedHeights.during {
            above.value = 1
            list.refresh()
            // The view hears the change and sends the new mail, the rows under it moved down.
            await until { list.total == total + 1 && list.row(at: 0)?.key == 500_000 }
            table.layoutSubtreeIfNeeded()
        }
        XCTAssertLessThan(noted.count, 2_000, "the rows measured, not the folder's 100,000")
        let today = try height(3, head: false), days = try height(4, head: true)
        XCTAssertEqual(table.rect(ofRow: 3).height, today, "today's third row now, under no head")
        XCTAssertEqual(table.rect(ofRow: 4).height, days, "the row that starts the days before")
        XCTAssertEqual(table.numberOfRows, total + 1)
        withExtendedLifetime(app) {}
    }

    /// Mail that comes in above a list scrolled down moves no message on screen, one at a time or hundreds at once: the
    /// row under a still pointer stays the same message's.
    func testMailComingInAboveLeavesTheMessagesOnScreenWhereTheyStand() async throws {
        let core = FakeCore(), above = Locked(0), now = Int64(Date().timeIntervalSince1970)
        core.lists { _ in
            let added = above.value
            return FakeCore.Listed(total: 2_000 + added) { position in
                position < added ? Fixture.row(500_000 + added - position, date: now)
                    : Fixture.row(position - added + 1, date: now - Int64(position - added) * 3_600)
            }
        }
        let list = MailListModel(Self.inbox, calls: core)
        list.start()
        await until { list.row(at: 0) != nil }
        let app = MailApp()
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: RowMeasure(.comfortable),
                           accounts: [Fixture.ada])
        let controller = MailboxTableController(list: list, mailbox: app.mailbox, look: look, sections: true)
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table, clip = controller.scrollView.contentView
        /// The first message on screen, and how far into its row the screen starts.
        func top() -> (key: Int?, offset: CGFloat) {
            table.layoutSubtreeIfNeeded()
            let row = table.row(at: NSPoint(x: 1, y: clip.bounds.minY))
            return (list.row(at: row).map { Int($0.key) }, clip.bounds.minY - table.rect(ofRow: row).minY)
        }
        clip.scroll(to: NSPoint(x: 0, y: table.rect(ofRow: 400).minY + 10))
        controller.scrollView.reflectScrolledClipView(clip)
        await until { top().key != nil }
        let stood = top()
        for added in [1, 2, 700] {
            above.value = added
            list.refresh()
            await until { list.total == 2_000 + added && top().key != nil }
            XCTAssertEqual(top().key, stood.key, "\(added) came in")
            XCTAssertEqual(top().offset, stood.offset, accuracy: 1, "\(added) came in")
        }
        withExtendedLifetime(app) {}
    }

    /// A message filed from a list scrolled a little, or from its foot, leaves no blank over the first row or under the
    /// last: the list stands at that end.
    func testAMessageThatLeavesNearAnEndOfTheListLeavesNoBlankThere() async throws {
        let rows = (1...60).map { Fixture.row($0) }
        let (app, list, controller) = try await table(rows: rows, brief: BriefLine(needs: [], waiting: 0, canWait: 0))
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table, clip = controller.scrollView.contentView
        await until { list.row(at: 59) != nil }
        func scroll(to y: CGFloat) {
            clip.scroll(to: NSPoint(x: 0, y: y))
            controller.scrollView.reflectScrolledClipView(clip)
            table.layoutSubtreeIfNeeded()
        }

        scroll(to: 40)
        XCTAssertEqual(table.row(at: NSPoint(x: 1, y: clip.bounds.minY)), 0, "part of the brief's row is over the edge")
        list.leave([MailCopy(rows[0])])
        table.layoutSubtreeIfNeeded()
        XCTAssertEqual(table.numberOfRows, 60)
        XCTAssertEqual(clip.bounds.minY, -RowMeasure.listTop, "at its top, with nothing over the brief's row")

        let foot = table.frame.maxY + RowMeasure.listBottom - clip.bounds.height
        scroll(to: foot)
        list.leave(Set(rows.suffix(3).map(MailCopy.init)))
        table.layoutSubtreeIfNeeded()
        XCTAssertEqual(table.numberOfRows, 57)
        XCTAssertEqual(clip.bounds.maxY, table.frame.maxY + RowMeasure.listBottom, accuracy: 0.5, "at its foot")
        XCTAssertLessThan(clip.bounds.minY, foot)
        withExtendedLifetime(app) {}
    }

    func testANewWidthMeasuresAgainOnlyTheRowsWhoseSummaryChangesLines() async throws {
        let total = 100_000
        // A short summary, then one that fits on one line 420 wide and needs two 300 wide, all the way down.
        let core = FakeCore()
        core.lists { _ in
            FakeCore.Listed(total: total) { Fixture.row($0 + 1, summary: $0 % 2 == 0 ? "Stub summary." : Self.middle) }
        }
        let list = MailListModel(Self.inbox, calls: core)
        list.start()
        await until { list.row(at: 0) != nil }
        let app = MailApp()
        let measure = RowMeasure(.comfortable)
        let look = RowLook(inks: RowInks.of(.day, light: .day, highContrast: false), measure: measure,
                           accounts: [Fixture.ada])
        let controller = MailboxTableController(list: list, mailbox: app.mailbox, look: look, sections: false)
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table
        let one = measure.height(RowShape(gist: true, oneLine: true)), two = measure.height(RowShape(gist: true))
        XCTAssertEqual(table.rect(ofRow: 0).height, one)
        XCTAssertEqual(table.rect(ofRow: 1).height, one)
        let cell = try XCTUnwrap(table.view(atColumn: 0, row: 1, makeIfNecessary: false) as? MailRowCell)
        cell.display()

        // The splitter moves the list narrower: the longer summaries take two lines, and only theirs are measured.
        let noted = await NotedHeights.during {
            window.setContentSize(NSSize(width: 300, height: 800))
            table.layoutSubtreeIfNeeded()
        }
        XCTAssertEqual(table.rect(ofRow: 0).height, one)
        XCTAssertEqual(table.rect(ofRow: 1).height, two)
        XCTAssertFalse(noted.isEmpty)
        XCTAssertLessThan(noted.count, 2_000, "the rows worked out, not the folder's 100,000")
        XCTAssertTrue(noted.allSatisfy { $0 % 2 == 1 }, "only the rows whose summary changed lines")
        XCTAssertEqual(cell.layer?.needsDisplay(), true, "a row on screen draws again at its new width")

        // A row not worked out yet comes at the new width.
        table.scrollRowToVisible(5_001)
        await until { list.row(at: 5_001) != nil }
        table.layoutSubtreeIfNeeded()
        XCTAssertEqual(table.rect(ofRow: 5_001).height, two)
        XCTAssertEqual(table.rect(ofRow: 5_000).height, one)

        // And wider again, back to one line.
        window.setContentSize(NSSize(width: 420, height: 800))
        table.layoutSubtreeIfNeeded()
        XCTAssertEqual(table.rect(ofRow: 1).height, one)
        XCTAssertEqual(table.rect(ofRow: 5_001).height, one)
        withExtendedLifetime(app) {}
    }

    func testTheBriefsRowTakesTheLinesWhoNeedsYouTakes() async throws {
        let (_, _, controller) = try await table(brief: BriefLine(needs: [], waiting: 0, canWait: 0))
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table
        let measure = RowMeasure(.comfortable)
        XCTAssertEqual(table.rect(ofRow: 0).height, measure.height(RowShape(gist: true, oneLine: true)))
        // Who needs you grows past one line: the row grows with it.
        let names = ["Bartholomew-Maximilian", "Wilhelmina-Josephine", "Christabel-Evangeline"]
        let needs = names.enumerated().map { index, name in
            DeskFixture.item(200 + index, from: "p\(index)@example.test", name: "\(name) Example", subject: "Signs")
        }
        let line = BriefLine(needs: needs, waiting: 0, canWait: 0)
        XCTAssertFalse(RowMeasure.fits(RowFaces.gistWidth(line.gist), in: 420), line.gist)
        controller.setBrief(line, chosen: false)
        XCTAssertEqual(table.rect(ofRow: 0).height, measure.height(RowShape(gist: true)))
        let cell = try XCTUnwrap(table.view(atColumn: 0, row: 0, makeIfNecessary: false) as? BriefRowCell)
        cell.display()
        window.setContentSize(NSSize(width: 900, height: 800))
        table.layoutSubtreeIfNeeded()
        XCTAssertEqual(table.rect(ofRow: 0).height, measure.height(RowShape(gist: true, oneLine: true)),
                       "wider, it takes one")
        XCTAssertEqual(cell.layer?.needsDisplay(), true)
    }

    func testARowsDotTakesItsAccountsColourOnceTheAccountsAreRead() throws {
        let inks = RowInks.of(.day, light: .day, highContrast: false)
        let measure = RowMeasure(.comfortable)
        let row = Fixture.row(2, account: Fixture.work)
        let cell = MailRowCell()
        cell.frame = NSRect(x: 0, y: 0, width: 400, height: measure.height(RowShape(row, head: false)))
        // The dot's middle: at the avatar's foot, 4 in from its corner.
        func dot() throws -> NSColor {
            try colour(cell, x: RowMeasure.listSide + RowMeasure.side + RowMeasure.avatar - 4,
                       y: measure.padTop + RowMeasure.avatar - 4)
        }
        XCTAssertFalse(near(try XCTUnwrap(inks.account(0).usingColorSpace(.sRGB)), inks.account(1)))

        // At launch the rows can come before the accounts' order: every dot takes the first colour.
        cell.show(row, head: nil, acts: [], look: RowLook(inks: inks, measure: measure, accounts: []))
        XCTAssertTrue(near(try dot(), inks.account(0)))
        cell.show(row, head: nil, acts: [], look: RowLook(inks: inks, measure: measure,
                                                         accounts: [Fixture.ada, Fixture.work]))
        XCTAssertTrue(near(try dot(), inks.account(1)), "the second account's colour, once the order is read")
    }

    /// The offline note comes over a list at its top: the list's top edge moves down by the note's height, and its
    /// rows go down with it, the brief's row and the first day's head over them, as the page's do, however the
    /// rows were moved as it shrank (in the app they held their place on screen and passed under the note's edge).
    /// A list a person scrolled down is left where they scrolled it.
    func testAListAtItsTopStaysAtItsTopAsANoteComesOverIt() async throws {
        let (_, _, controller) = try await table(brief: BriefLine(needs: [], waiting: 0, canWait: 0))
        let window = shown(controller)
        defer { window.close() }
        let scroll = controller.scrollView, clip = scroll.contentView
        let top = -scroll.contentInsets.top
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(clip.bounds.minY, top, "at its top")

        // The note, 108 tall, as the app showed it come: the rows held their place on the screen as the list's top
        // went down, its frame and its scroll position changing in the one turn, in either order.
        func note(_ height: CGFloat, boundsFirst: Bool) async throws {
            let shift = scroll.frame.height - (800 - height)
            if boundsFirst { clip.setBoundsOrigin(NSPoint(x: 0, y: clip.bounds.minY + shift)) }
            scroll.frame = NSRect(x: 0, y: 0, width: 420, height: 800 - height)
            if !boundsFirst { clip.setBoundsOrigin(NSPoint(x: 0, y: clip.bounds.minY + shift)) }
            try await Task.sleep(for: .milliseconds(50))
        }
        for boundsFirst in [false, true] {
            try await note(108, boundsFirst: boundsFirst)
            XCTAssertEqual(clip.bounds.minY, top, "the rows went down under the note, the brief's first")
            XCTAssertEqual(controller.table.row(at: NSPoint(x: 1, y: 0)), 0)
            try await note(0, boundsFirst: boundsFirst)
            XCTAssertEqual(clip.bounds.minY, top, "and up again as it goes")
        }

        // Scrolled down by a person: the note leaves the rows where they are.
        clip.scroll(to: NSPoint(x: 0, y: 300))
        scroll.reflectScrolledClipView(clip)
        try await Task.sleep(for: .milliseconds(50))
        try await note(108, boundsFirst: false)
        XCTAssertEqual(clip.bounds.minY, 300 + 108, "a list scrolled down keeps the place it had on screen")
    }

    // MARK: A row's buttons

    /// The table in a window that never shows, so its rows on screen have cells.
    private func shown(_ controller: MailboxTableController) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 420, height: 800), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = controller.scrollView
        window.layoutIfNeeded()
        controller.table.layoutSubtreeIfNeeded()
        return window
    }

    /// The cell's drawing, as the screen would show it.
    private func draw(_ view: NSView) {
        guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return XCTFail("no drawing") }
        view.cacheDisplay(in: view.bounds, to: rep)
    }

    func testARowsButtonsActOnlyWhereDrawnAndWhenThePressEndsOnThem() async throws {
        let (app, list, controller) = try await table(brief: nil)
        var snoozed: [MailCopy] = []
        app.mailbox.snoozes = { snoozed += $0.map(MailCopy.init) }
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table
        let cell = try XCTUnwrap(table.view(atColumn: 0, row: 1, makeIfNecessary: false) as? MailRowCell)
        let button = try XCTUnwrap(cell.frame(of: .snooze))
        let on = table.convert(NSPoint(x: button.midX, y: button.midY), from: cell)
        draw(cell)
        XCTAssertFalse(table.beginPress(at: on), "no button is drawn there: the click chooses the row")
        controller.hover(at: on)
        XCTAssertTrue(cell.state.hovering)
        XCTAssertFalse(table.beginPress(at: on), "the pointer is there, but the screen hasn't shown the buttons yet")
        draw(cell)
        XCTAssertTrue(table.beginPress(at: on))
        table.endPress(at: NSPoint(x: on.x - 160, y: on.y))
        XCTAssertEqual(snoozed, [], "a press dragged off the button does nothing")
        XCTAssertTrue(table.beginPress(at: on))
        table.endPress(at: on)
        XCTAssertEqual(snoozed, [MailCopy(try XCTUnwrap(list.row(at: 1)))])
        XCTAssertTrue(app.mailbox.chosenRows.isEmpty, "a button chooses no row")
    }

    func testAPointerAlreadyOverARowShowsItsButtons() async throws {
        let (_, _, controller) = try await table(brief: nil)
        let window = shown(controller)
        defer { window.close() }
        let table = controller.table
        let cell = try XCTUnwrap(table.view(atColumn: 0, row: 2, makeIfNecessary: false) as? MailRowCell)
        let at = cell.convert(NSPoint(x: cell.bounds.midX, y: cell.bounds.maxY - 8), to: nil)
        let entered = try XCTUnwrap(NSEvent.enterExitEvent(
            with: .mouseEntered, location: at, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
            context: nil, eventNumber: 0, trackingNumber: 0, userData: nil))
        table.mouseEntered(with: entered)
        XCTAssertTrue(cell.state.hovering, "the pointer came over the list without moving over a row")
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
        XCTAssertFalse(cell.state.hovering, "a window in the back shows no row's buttons")
    }
}

/// A core slow to send a window that holds any row before `first`, while its gate is shut.
private final class LateRows: FakeCore, @unchecked Sendable {
    let gate = Gate(shut: false)
    private let first: Int

    init(before first: Int) {
        self.first = first
    }

    override func showRows(_ id: UInt32, _ shown: RowsShown) async throws -> ViewAnswer {
        // A view holds 50 rows on each side of those shown.
        if Int(shown.first) - 50 < first { await gate.passes() }
        return try await super.showRows(id, shown)
    }
}

/// The rows every table is told changed height while `body` runs, as the table itself is then told.
@MainActor
private enum NotedHeights {
    static func during(_ body: () async throws -> Void) async rethrows -> Set<Int> {
        let noted = Locked(Set<Int>())
        let selector = #selector(NSTableView.noteHeightOfRows(withIndexesChanged:))
        guard let method = class_getInstanceMethod(NSTableView.self, selector) else { return [] }
        typealias Note = @convention(c) (NSTableView, Selector, NSIndexSet) -> Void
        let original = method_getImplementation(method)
        let note = unsafeBitCast(original, to: Note.self)
        let recording: @convention(block) (NSTableView, NSIndexSet) -> Void = { table, rows in
            noted.change { $0.formUnion(rows as IndexSet) }
            note(table, selector, rows)
        }
        method_setImplementation(method, imp_implementationWithBlock(recording))
        defer { method_setImplementation(method, original) }
        try await body()
        return noted.value
    }
}
