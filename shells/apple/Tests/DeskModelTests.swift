import Foundation
import XCTest

/// What the assistant's, curation's, attention's and the calendar's models send and say, against routes scripted as
/// the server answers them and commands that go as a test says: each asks what the page asks, words what came back as
/// the page does, and offers Undo only where the core can take it back.
@MainActor
final class DeskModelTests: XCTestCase {
    private var routes: DeskRoutes!
    private var link: CoreLink!
    private var notices: DeskNotices!

    override func setUp() async throws {
        routes = DeskRoutes()
        link = CoreLink(routes)
        notices = DeskNotices()
    }

    private var said: String? { notices.shown?.text }
    /// What the notice shown offers to take back, if anything.
    private var undo: Undoable? { notices.shown?.undo }

    private func aiOff(_ method: String, _ path: String) {
        routes.refuse(method, path, status: 409, type: "ai-off", detail: "AI is off: there is no API key",
                      more: #""ai_off": true"#)
    }

    private func overLimit(_ method: String, _ path: String) {
        routes.refuse(method, path, status: 402, type: "over-limit", detail: "Today's AI limit is reached.",
                      more: #""over_limit": true"#)
    }

    // MARK: Attention

    /// When the stand-in wakes what is snoozed, as the app says it.
    private static var wakes: String { SendTimes.words(1_800_000_000) }

    func testSnoozingOneMessageNamesItAndOffersUndo() async {
        let model = AttentionModel(link: link, notices: notices)
        var changed = 0
        model.changed = { changed += 1 }

        await model.snooze([DeskFixture.ada], .preset(.tomorrow))

        XCTAssertEqual(routes.commands, [.snooze(rows: [DeskFixture.ada.alone], when: .preset(.tomorrow))])
        XCTAssertEqual(said, "Snoozed until \(Self.wakes)", "until when, as the core set it")
        XCTAssertEqual(undo, Undoable(name: "Snooze", group: "command:1"))
        XCTAssertEqual(changed, 1)
    }

    func testASnoozeAwayFromTheMessageOnScreenSaysWhichItWas() async {
        let model = AttentionModel(link: link, notices: notices)
        model.naming = { copies in copies == [DeskFixture.ada] ? "Fabric samples" : nil }
        await model.snooze([DeskFixture.ada], .preset(.tomorrow))
        XCTAssertEqual(said, "Snoozed “Fabric samples” until \(Self.wakes)")
    }

    func testSnoozeWordsSayUntilWhenAndWhich() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "Europe/Berlin"))
        let now = try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: 11, day: 19, hour: 10)))
        let tomorrow = Int(try XCTUnwrap(calendar.date(byAdding: .hour, value: 23, to: now)).timeIntervalSince1970)
        let when = SendTimes.words(tomorrow, now: now, calendar: calendar)
        XCTAssertTrue(when.hasPrefix("tomorrow"))
        XCTAssertEqual(SnoozeWords.said(until: tomorrow, count: 1, subject: nil, now: now, calendar: calendar),
                       "Snoozed until \(when)")
        XCTAssertEqual(SnoozeWords.said(until: tomorrow, count: 3, subject: "Ignored", now: now, calendar: calendar),
                       "Snoozed 3 until \(when)")
        XCTAssertEqual(SnoozeWords.said(until: tomorrow, count: 1, subject: "Design review", now: now, calendar: calendar),
                       "Snoozed “Design review” until \(when)")
        let long = String(repeating: "Quilt ", count: 20)
        let said = SnoozeWords.said(until: tomorrow, count: 1, subject: long, now: now, calendar: calendar)
        XCTAssertTrue(said.contains("…” until"), "a long subject is cut short: \(said)")
        XCTAssertEqual(MailboxToast.icon(said), .clock, "and every one keeps the clock")
    }

    func testSnoozingSeveralIsOneCommandAndOneUndo() async {
        let model = AttentionModel(link: link, notices: notices)
        let until = Date(timeIntervalSince1970: 1_763_200_000.4)

        await model.snooze([DeskFixture.ada, DeskFixture.grace], .until(until))

        // A time of a person's own goes as whole seconds, never before the moment chosen.
        XCTAssertEqual(routes.commands, [.snooze(rows: [DeskFixture.ada.alone, DeskFixture.grace.alone],
                                                 when: .until(.seconds(1_763_200_001)))])
        XCTAssertEqual(said, "Snoozed 2 until \(Self.wakes)")
        XCTAssertEqual(undo, Undoable(name: "Snooze", group: "command:1"))
    }

    /// What there was nothing left of is said beside what was done to the rest, as filing says it.
    func testAVerbThatWentInPartSaysHowManyWereGone() async {
        let model = AttentionModel(link: link, notices: notices)
        let three = [DeskFixture.ada, DeskFixture.grace, MailCopy(key: 103, folder: "INBOX", uid: 13, account: Fixture.ada)]
        // Two conversations of five messages.
        routes.comesTo { ($0.count, $0.rowsFailed) = (5, 1) }
        await model.snooze(three, .preset(.tomorrow))
        XCTAssertEqual(said, "Snoozed 2 until \(Self.wakes), 1 failed")
        // A mute counts the conversations it muted.
        routes.comesTo { ($0.count, $0.rowsFailed) = (2, 1) }
        await model.mute(three)
        XCTAssertEqual(said, "Muted 2 threads, 1 failed")
        await model.unsnooze(three)
        XCTAssertEqual(said, "Unsnoozed, 1 failed")
        await model.unmute(three)
        XCTAssertEqual(said, "Unmuted, 1 failed")
        await model.replyLater(three)
        XCTAssertEqual(said, "Saved to Reply later, 1 failed")
        await model.replyLaterDone(three)
        XCTAssertEqual(said, "Done, 1 failed")
        await model.dismissFollowup(three)
        XCTAssertEqual(said, "Dismissed, 1 failed")
    }

    func testARefusedSnoozeSaysWhyAndOffersNoUndo() async {
        routes.runs { _ in throw FakeCore.problem(409, "MailMind is read-only.") }
        let model = AttentionModel(link: link, notices: notices)

        await model.snooze([DeskFixture.ada], .preset(.weekend))

        XCTAssertEqual(said, "Couldn’t snooze: MailMind is read-only.")
        XCTAssertNil(undo)
    }

    func testMutingSeveralIsOneCommandAndCountsThem() async {
        let model = AttentionModel(link: link, notices: notices)

        await model.mute([DeskFixture.ada, DeskFixture.grace])

        XCTAssertEqual(routes.commands, [.mute(rows: [DeskFixture.ada.alone, DeskFixture.grace.alone])])
        XCTAssertEqual(said, "Muted 2 threads")
        XCTAssertEqual(undo, Undoable(name: "Mute", group: "command:1"))
    }

    func testReplyLaterPinsAndDoneUnpins() async {
        let model = AttentionModel(link: link, notices: notices)

        await model.replyLater([DeskFixture.ada])
        XCTAssertEqual(said, "Saved to Reply later")
        await model.replyLaterDone([DeskFixture.ada])
        XCTAssertEqual(said, "Done")

        XCTAssertEqual(routes.commands, [.replyLater(on: true, rows: [DeskFixture.ada.alone]),
                                         .replyLater(on: false, rows: [DeskFixture.ada.alone])])
    }

    /// Snooze, Mute and Reply Later's Done take their mail off the place shown at the click, before the core has
    /// answered (#79); its answer then settles it: taken, with whether Undo brings it back, or refused, and it comes
    /// back. Reply later itself leaves nothing.
    func testAVerbThatLeavesThePlaceShownLeavesAtTheClickAndHearsHowTheServerAnswered() async {
        let model = AttentionModel(link: link, notices: notices), gate = Gate()
        var left: [[MailCopy]] = []
        var aside: [PutAside?] = []
        var settled: [ServerSaid] = []
        model.leaving = {
            left.append($0)
            aside.append($1)
            return { settled.append($0) }
        }

        routes.runs { command in
            await gate.passes()
            return FakeCore.wentWell(command)
        }
        let snoozing = Task { await model.snooze([DeskFixture.ada], .preset(.tomorrow)) }
        await deskEventually { !routes.commands.isEmpty }
        XCTAssertEqual(left, [[DeskFixture.ada]], "gone at the click")
        XCTAssertTrue(settled.isEmpty, "the core hasn't answered")
        gate.open()
        await snoozing.value
        XCTAssertEqual(settled, [.took(undoGroup: "command:1")])

        routes.runs { _ in throw FakeCore.problem(502, "The mail server said no") }
        await model.mute([DeskFixture.grace])
        XCTAssertEqual(left.last, [DeskFixture.grace])
        XCTAssertEqual(settled.last, .refused, "a no brings it back")
        XCTAssertEqual(said, "Couldn’t mute: The mail server said no")

        // Several, none of which the core took: they all come back.
        routes.runs { _ in throw FakeCore.problem(502, "The server is away") }
        await model.mute([DeskFixture.ada, DeskFixture.grace])
        XCTAssertEqual(left.last, [DeskFixture.ada, DeskFixture.grace])
        XCTAssertEqual(settled, [.took(undoGroup: "command:1"), .refused, .refused])
        XCTAssertEqual(said, "Couldn’t mute: The server is away", "one command, so its one reason")
        XCTAssertNil(undo)

        routes.runs { FakeCore.wentWell($0) }
        await model.replyLaterDone([DeskFixture.ada])
        XCTAssertEqual(settled.last, .took(undoGroup: nil), "Done can't be undone, so nothing opens again")
        XCTAssertEqual(aside, [.snoozed, .muted, .muted, nil], "a list that holds what is put aside keeps it")
        let before = left.count
        await model.replyLater([DeskFixture.ada])
        XCTAssertEqual(left.count, before, "Reply later keeps the message where it is")
    }

    func testNothingIsSentWithoutACoreOrACopy() async {
        let model = AttentionModel(link: CoreLink(), notices: notices)
        await model.snooze([DeskFixture.ada], .preset(.tomorrow))
        await AttentionModel(link: link, notices: notices).mute([])
        XCTAssertEqual(routes.commands, [])
        XCTAssertNil(said)
    }

    // MARK: Summaries and suggestions

    func testASummaryIsWrittenForTheMessageAskedAbout() async {
        routes.answer("POST", "/api/ai/summarize", DeskFixture.summary)
        let cards = SummaryCards(link: link)

        await cards.summarize(DeskFixture.ada, force: true)

        XCTAssertEqual(cards.card(for: DeskFixture.ada), .written(DeskFixture.summary))
        XCTAssertNil(cards.card(for: DeskFixture.grace))
        XCTAssertEqual(routes.sent("POST", "/api/ai/summarize").first?["force"], .bool(true))
    }

    func testASummaryAtTheDailyLimitSaysSo() async {
        overLimit("POST", "/api/ai/summarize")
        let cards = SummaryCards(link: link)

        await cards.summarize(DeskFixture.ada)

        XCTAssertEqual(cards.card(for: DeskFixture.ada), .failed("today’s AI limit is reached"))
        XCTAssertNil(routes.sent("POST", "/api/ai/summarize").first?["force"])
    }

    func testSuggestionsAreFoundAndAnEventGoesBackAsConfirmed() async throws {
        routes.answer("POST", "/api/ai/extract", DeskFixture.extracted)
        routes.answer("POST", "/api/calendar/event", API.EventFile(filename: "lunch.ics", ics: "BEGIN:VCALENDAR", ok: true))
        let cards = SuggestionCards(link: link)

        await cards.find(in: DeskFixture.ada)
        XCTAssertEqual(cards.card(for: DeskFixture.ada), .found(DeskFixture.extracted))

        _ = try await cards.event(from: DeskFixture.ada, title: "Lunch", start: "2026-11-20T12:30:00Z",
                                  end: "2026-11-20T13:30:00Z", place: "Café Lumen")
        let sent = routes.sent("POST", "/api/calendar/event").first
        XCTAssertEqual(sent?["title"], .string("Lunch"))
        XCTAssertEqual(sent?["place"], .string("Café Lumen"))
        XCTAssertEqual(sent?["key"], .number(101))
    }

    func testSuggestionsWithAIOffSayNothingCanReadIt() async {
        aiOff("POST", "/api/ai/extract")
        let cards = SuggestionCards(link: link)

        await cards.find(in: DeskFixture.ada)

        XCTAssertEqual(cards.card(for: DeskFixture.ada), .failed("AI is off, so nothing can read this for dates."))
    }

    // MARK: Ask and plans

    func testAnAnswerKeepsItsQuestionAndSources() async {
        routes.answer("POST", "/api/ai/ask", DeskFixture.answered)
        let model = AskModel(link: link)

        await model.ask("  When is the dentist appointment?  ")

        XCTAssertEqual(model.asking, .answered(question: "When is the dentist appointment?", DeskFixture.answered))
        XCTAssertEqual(routes.sent("POST", "/api/ai/ask").first?["account"], .string("all"))
    }

    func testAskingWithAIOffOrAtTheLimitSaysWhich() async {
        aiOff("POST", "/api/ai/ask")
        overLimit("POST", "/api/ai/ask")
        let model = AskModel(link: link)

        await model.ask("anything")
        XCTAssertEqual(model.asking, .failed(question: "anything", why: "AI is off: there is no API key"))
        await model.ask("anything")
        XCTAssertEqual(model.asking, .failed(question: "anything", why: "today’s AI limit is reached"))
        await model.ask("   ")
        XCTAssertEqual(routes.sent("POST", "/api/ai/ask").count, 2, "a blank question asks nothing")
    }

    func testADestructivePlanTakesTwoPressesAndConfirmsByItsId() async {
        routes.answer("POST", "/api/ai/do-plan", API.AiDoPlanAnswer.planPreview(DeskFixture.preview(.trash)))
        routes.answer("POST", "/api/ai/do-confirm", API.PlanCarriedOut(
            count: 40, gone: 2, ok: true, undoGroup: "command:1", verb: .trash))
        let model = PlanModel(link: link, notices: notices)
        var changed = 0
        model.changed = { changed += 1 }

        await model.plan("delete the shop's newsletters older than a week")
        XCTAssertEqual(model.doing, .plan(command: "delete the shop's newsletters older than a week",
                                          DeskFixture.preview(.trash), armed: false))
        await model.press()
        XCTAssertEqual(model.doing, .plan(command: "delete the shop's newsletters older than a week",
                                          DeskFixture.preview(.trash), armed: true))
        XCTAssertTrue(routes.sent("POST", "/api/ai/do-confirm").isEmpty, "the first press only arms it")

        await model.press()
        XCTAssertEqual(routes.sent("POST", "/api/ai/do-confirm").map(\.body), [.object(["plan": .string("plan-7")])])
        XCTAssertNil(model.doing)
        XCTAssertEqual(said, "Trashed 40, 2 had moved")
        XCTAssertEqual(undo, Undoable(name: "Delete", group: "command:1"))
        XCTAssertEqual(changed, 1)
    }

    func testAnArchivePlanConfirmsOnTheFirstPress() async {
        routes.answer("POST", "/api/ai/do-plan", API.AiDoPlanAnswer.planPreview(DeskFixture.preview(.archive)))
        routes.answer("POST", "/api/ai/do-confirm", API.PlanCarriedOut(
            count: 42, gone: 0, ok: true, undoGroup: "command:1", verb: .archive))
        let model = PlanModel(link: link, notices: notices)

        await model.plan("archive the shop's newsletters")
        await model.press()

        XCTAssertEqual(routes.sent("POST", "/api/ai/do-confirm").count, 1)
        XCTAssertEqual(said, "Archived 42")
    }

    func testAPlanThatIsASearchActsOnNothing() async {
        routes.answer("POST", "/api/ai/do-plan", API.AiDoPlanAnswer.planIsASearch(
            API.PlanIsASearch(filter: "from:grace@example.test", intent: "search", ok: true)))
        routes.answer("POST", "/api/ai/do-plan", API.AiDoPlanAnswer.planIsASearch(
            API.PlanIsASearch(empty: true, filter: "  ", intent: "search", ok: true)))
        let model = PlanModel(link: link, notices: notices)

        await model.plan("mail from grace")
        XCTAssertEqual(model.doing, .search(command: "mail from grace", filter: "from:grace@example.test"))
        await model.press()
        await model.plan("do the thing")
        XCTAssertEqual(model.doing, .noFilter(command: "do the thing"))
        XCTAssertTrue(routes.sent("POST", "/api/ai/do-confirm").isEmpty)
    }

    func testAnExpiredPreviewSaysToRunItAgain() async {
        routes.answer("POST", "/api/ai/do-plan", API.AiDoPlanAnswer.planPreview(DeskFixture.preview(.read)))
        routes.refuse("POST", "/api/ai/do-confirm", status: 410, detail: "That plan has expired.")
        let model = PlanModel(link: link, notices: notices)

        await model.plan("mark the newsletters read")
        await model.press()

        XCTAssertEqual(said, "That preview has expired. Run the command again.")
        XCTAssertNil(undo)
    }

    // MARK: The brief

    private func scriptTheBrief(ai: String = "anthropic", off: API.AiOff = .noKey, briefing: API.BriefingAnswer) {
        routes.answer("GET", "/api/digest", DeskFixture.digest(ai: ai, off: off))
        routes.answer("GET", "/api/briefing", briefing)
        routes.answer("GET", "/api/upcoming", DeskFixture.upcoming)
        routes.answer("GET", "/api/waiting-on-others", DeskFixture.waiting)
        routes.answer("GET", "/api/tidy", API.TidyRun(filed: 0, group: nil, items: [], ok: true))
        routes.answer("GET", "/api/folders", API.Folders(account: "ada@example.test", folders: [], muted: 1, ok: true,
                                                         replylater: 2, snoozed: 3, waiting: 4))
    }

    private static let missing = API.BriefingAnswer.briefMissing(API.BriefMissing(
        cached: false, groups: [], missing: true, narrative: "", ok: true, stale: false))

    private func briefModel() -> BriefModel {
        let defaults = UserDefaults(suiteName: "mm-desk-tests-\(UUID().uuidString)")!
        return BriefModel(link: link, notices: notices, defaults: defaults)
    }

    /// The digest's message `key`, as its copy.
    private static func item(_ key: Int) -> MailCopy {
        MailCopy(key: key, folder: "INBOX", uid: key - 100, account: "ada@example.test")
    }

    func testOpeningTheBriefWritesTodaysWhenNoneIsStoredAndAIIsOn() async {
        scriptTheBrief(briefing: Self.missing)
        routes.answer("POST", "/api/briefing", DeskFixture.brief)
        let model = briefModel()

        await model.load()

        XCTAssertEqual(routes.sent("POST", "/api/briefing").count, 1)
        XCTAssertEqual(model.brief, DeskFixture.brief)
        XCTAssertEqual(model.needs.map(\.key), [101, 103, 104], "the most important first")
        XCTAssertEqual(model.tidy.map(\.key), [105, 106])
        XCTAssertEqual(model.topics.map(\.label), ["Work", "School"])
        XCTAssertEqual(model.upcoming.count, 3)
        XCTAssertEqual(model.waitingCount, 4)
        XCTAssertEqual(model.replyLaterCount, 2)
        XCTAssertEqual(model.aiOn, true)
    }

    /// The Waiting and Reply later tallies count the stacks they open: beside one account's Inbox that account's
    /// alone, beside All Inboxes every account's, as the page counts them where its tallies go.
    func testTheBriefCountsTheStacksItsTalliesOpen() async {
        let (ada, bea) = ("ada@example.test", "bea@example.test")
        var digest = DeskFixture.digest()
        digest.accounts = [ada, bea]
        routes.answer("GET", "/api/digest", digest)
        routes.answer("GET", "/api/briefing", API.BriefingAnswer.brief(DeskFixture.brief))
        routes.answer("GET", "/api/upcoming", DeskFixture.upcoming)
        routes.answer("GET", "/api/waiting-on-others", DeskFixture.waiting)
        routes.answer("GET", "/api/tidy", API.TidyRun(filed: 0, group: nil, items: [], ok: true))
        routes.answer("GET", "/api/folders", API.Folders(account: ada, folders: [], muted: 1, ok: true, replylater: 2,
                                                         snoozed: 3, waiting: 4))
        let model = briefModel()
        var whose: String? = ada
        model.stacksAccount = { whose }

        await model.load()
        XCTAssertEqual(routes.sent("GET", "/api/folders").map { $0.query["account"] }, [ada], "Ada's alone")
        XCTAssertEqual(model.waitingCount, 4)
        XCTAssertEqual(model.replyLaterCount, 2)

        // Opened again beside All Inboxes: Ada's count isn't shown while every account's is read.
        model.close()
        whose = nil
        routes.hold("GET", "/api/folders")
        let opening = Task { await model.load() }
        await until { model.waitingCount == nil }
        XCTAssertNil(model.replyLaterCount)
        routes.release("GET", "/api/folders")
        await opening.value
        XCTAssertEqual(routes.sent("GET", "/api/folders").dropFirst().map { $0.query["account"] }, [ada, bea])
        XCTAssertEqual(model.waitingCount, 8, "Ada's and Bea's together")
        XCTAssertEqual(model.replyLaterCount, 4)
    }

    /// Every mail window has a desk of its own over the process's one mailbox, and each says what it did in the
    /// mailbox's toast, which all of them draw, so its Undo is offered there too.
    func testEachWindowsDeskSaysWhatItDidInTheMailboxsToast() async {
        let app = MailApp(), server = Fixture.server()
        app.mailbox.standIn = server
        await app.mailbox.refresh()
        let desks = [Desk(), Desk()]
        for desk in desks { desk.use(app, routes: server) }
        for (asked, desk) in desks.enumerated() {
            app.mailbox.dismissToast()
            await desk.attention.mute([DeskFixture.ada])
            XCTAssertEqual(app.mailbox.toast?.text, "Muted")
            XCTAssertEqual(app.mailbox.toast?.undo, Undoable(name: "Mute", group: "command:\(asked + 1)"))
        }
    }

    /// The brief is a place of no account: its tallies open the stacks of the account whose Inbox it stands beside,
    /// and every account's beside All Inboxes, as the page's `goToFolder` does; and they count those.
    func testTheBriefsTalliesOpenTheStacksOfTheInboxItStandsBeside() async {
        let app = MailApp()
        app.mailbox.standIn = Fixture.server()
        await app.mailbox.refresh()
        let desk = Desk()
        desk.use(app, routes: routes)

        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        app.place = .desk(.brief)
        XCTAssertEqual(app.listed, .folder(account: Fixture.ada, folder: "INBOX"), "the brief beside Ada's Inbox")
        XCTAssertEqual(desk.brief.stacksAccount(), Fixture.ada, "what the tallies count")
        desk.goToStack(.waiting)
        XCTAssertEqual(app.place, .virtual(.waiting, account: Fixture.ada))

        app.place = .allInboxes
        app.place = .desk(.brief)
        XCTAssertNil(desk.brief.stacksAccount())
        desk.goToStack(.replyLater)
        XCTAssertEqual(app.place, .virtual(.replyLater, account: nil), "every account's")
        withExtendedLifetime(desk) {}
    }

    func testWithAIOffTheBriefStandsOnTheDigestAndAsksNothing() async {
        scriptTheBrief(ai: "none", briefing: Self.missing)
        let model = briefModel()

        await model.load()

        XCTAssertTrue(routes.sent("POST", "/api/briefing").isEmpty)
        XCTAssertNil(model.brief)
        XCTAssertNil(model.trouble)
        XCTAssertEqual(model.aiOn, false)
        XCTAssertFalse(model.aiTurnedOff, "off for want of a key, the brief says how to turn it on")
        XCTAssertEqual(model.needs.count, 3)
    }

    /// The line over the greeting says how the mail stands, with AI off too: the date until the digest or the
    /// Inbox's unread is known, then what needs you and the unread.
    func testTheLineOverTheGreetingSaysHowTheMailStandsOnceItIsKnown() async {
        scriptTheBrief(ai: "none", briefing: Self.missing)
        let model = briefModel()
        let now = Date(timeIntervalSince1970: 1_794_739_600)
        XCTAssertEqual(model.line(unread: nil, now: now), BriefWords.dateLine(now), "nothing read yet")
        XCTAssertEqual(model.line(unread: 5, now: now), "5 unread", "the counts came before the digest")

        await model.load()

        XCTAssertEqual(model.line(unread: nil, now: now), "3 need you")
        XCTAssertEqual(model.line(unread: 5, now: now), "3 need you · 5 unread")
    }

    /// AI off for want of a key, the brief's note says what AI mode would send as Settings says it, Draft replies
    /// ahead included: it reads Settings' choices.
    func testWithAIOffTheBriefsNoteSaysWhatWouldGoAsSettingsDoes() async {
        scriptTheBrief(ai: "none", briefing: Self.missing)
        routes.answer("GET", "/api/preferences", API.PreferencesAnswer(
            ok: true, preferences: StatusFixtures.preferences(aiEnabled: true, provider: "openai", draftAhead: true)))
        let model = briefModel()

        await model.load()

        XCTAssertEqual(model.preferences?.draftAhead, true)
        let said = AIWords.sends(model.preferences, model.digest?.ai)
        XCTAssertTrue(said.contains("go to OpenAI to be summarized"), said)
        XCTAssertTrue(said.hasSuffix("to draft replies before you open them."), said)
    }

    /// Turned off in Settings (#49): the brief stands on the digest, writes nothing, and says nothing of AI.
    func testWithAITurnedOffTheBriefWritesNothing() async {
        scriptTheBrief(ai: "none", off: .turnedOff, briefing: Self.missing)
        let model = briefModel()

        await model.load()

        XCTAssertTrue(routes.sent("POST", "/api/briefing").isEmpty)
        XCTAssertEqual(model.aiOn, false)
        XCTAssertTrue(model.aiTurnedOff)
        XCTAssertNil(model.failing)
        XCTAssertEqual(model.needs.count, 3)
    }

    /// Turned off, what the AI rated as safe to file before then isn't offered or counted, and filing sends nothing.
    func testWithAITurnedOffNothingIsOfferedToFile() async {
        scriptTheBrief(ai: "none", off: .turnedOff, briefing: Self.missing)
        let model = briefModel()
        await model.load()

        XCTAssertEqual(BriefWords.safeToFile(model.items).map(\.key), [105, 106], "the digest still carries the ratings")
        XCTAssertTrue(model.tidy.isEmpty, "no card, no File to Archive and no \"can wait\"")
        await model.fileTidy()
        XCTAssertEqual(routes.commands, [])
    }

    func testAStoredBriefIsShownWithoutWritingOne() async {
        scriptTheBrief(briefing: .brief(DeskFixture.brief))
        let model = briefModel()

        await model.load()
        await model.load()

        XCTAssertEqual(model.brief, DeskFixture.brief)
        XCTAssertTrue(routes.sent("POST", "/api/briefing").isEmpty)
        XCTAssertEqual(routes.sent("GET", "/api/briefing").count, 1, "a second open reads only the digest again")
    }

    func testArrivingAtTheBriefWritesNoneAndOpeningItWritesTodays() async {
        scriptTheBrief(briefing: Self.missing)
        routes.answer("POST", "/api/briefing", DeskFixture.brief)
        let model = briefModel()

        model.glance()
        await model.load()
        XCTAssertTrue(routes.sent("POST", "/api/briefing").isEmpty, "the arrow keys passing over it write nothing")
        XCTAssertTrue(model.missing, "it offers to write today's")

        await model.load()
        XCTAssertEqual(routes.sent("POST", "/api/briefing").count, 1, "opened on purpose, today's is written")
        XCTAssertFalse(model.missing)
        XCTAssertEqual(model.brief, DeskFixture.brief)
    }

    /// Turned on again with the brief open, the brief AI-off left unwritten is written, once.
    func testTurningAIOnWritesTheBriefAIOffLeftUnwritten() async {
        scriptTheBrief(ai: "none", off: .turnedOff, briefing: Self.missing)
        routes.answer("GET", "/api/digest", DeskFixture.digest())
        routes.answer("POST", "/api/briefing", DeskFixture.brief)
        let model = briefModel()
        await model.load()
        XCTAssertTrue(routes.sent("POST", "/api/briefing").isEmpty)

        await model.aiChanged().value

        XCTAssertEqual(model.aiOn, true)
        XCTAssertEqual(routes.sent("POST", "/api/briefing").count, 1)
        XCTAssertEqual(model.brief, DeskFixture.brief)
        XCTAssertFalse(model.missing)
        await model.aiChanged().value
        XCTAssertEqual(routes.sent("POST", "/api/briefing").count, 1, "written, it isn't asked for again")
    }

    func testTurningAIOnWithTheBriefClosedWritesNone() async {
        scriptTheBrief(ai: "none", off: .turnedOff, briefing: Self.missing)
        routes.answer("GET", "/api/digest", DeskFixture.digest())
        routes.answer("POST", "/api/briefing", DeskFixture.brief)
        let model = briefModel()
        await model.load()
        model.close()

        await model.aiChanged().value

        XCTAssertTrue(routes.sent("POST", "/api/briefing").isEmpty, "opening it writes it")
    }

    /// Only arrived at by the arrow keys, the brief AI-off left unwritten stays unwritten as AI is turned on: it offers
    /// to write it, and opening it on purpose writes it.
    func testTurningAIOnWithTheBriefOnlyArrivedAtWritesNone() async {
        scriptTheBrief(ai: "none", off: .turnedOff, briefing: Self.missing)
        routes.answer("GET", "/api/digest", DeskFixture.digest())
        routes.answer("POST", "/api/briefing", DeskFixture.brief)
        let model = briefModel()
        model.glance()
        await model.load()

        await model.aiChanged().value

        XCTAssertEqual(model.aiOn, true)
        XCTAssertTrue(routes.sent("POST", "/api/briefing").isEmpty, "the arrow keys passing over it write nothing")
        XCTAssertTrue(model.missing, "it offers to write today's")

        await model.load()
        XCTAssertEqual(routes.sent("POST", "/api/briefing").count, 1, "opened on purpose, today's is written")
        XCTAssertEqual(model.brief, DeskFixture.brief)
    }

    /// Another provider, model, URL, limit or key with AI on already isn't AI turned on: the brief its writing failed
    /// is asked for again only by Try Again.
    func testAnotherAISettingWithAIOnAlreadyWritesNone() async {
        scriptTheBrief(briefing: Self.missing)
        overLimit("POST", "/api/briefing")
        let model = briefModel()
        await model.load()
        XCTAssertEqual(routes.sent("POST", "/api/briefing").count, 1)
        XCTAssertEqual(model.trouble, .limit)

        await model.aiChanged().value

        XCTAssertEqual(model.aiOn, true)
        XCTAssertEqual(routes.sent("POST", "/api/briefing").count, 1, "a setting changed with AI on asks nothing")
        XCTAssertNil(model.brief)
        XCTAssertEqual(model.trouble, .limit)
    }

    func testTheRailsTalliesAreReadOnceTheCoreIsReachedWhenTheRailAskedFirst() async {
        scriptTheBrief(briefing: .brief(DeskFixture.brief))
        let desk = Desk()
        await desk.brief.keepTallied()?.value
        XCTAssertNil(desk.brief.digest, "the rail showed before the window's core was open")

        desk.connect(routes)
        await until { desk.brief.digest != nil }
        XCTAssertEqual(desk.brief.needs.count, 3, "the rail's count")
        XCTAssertEqual(routes.sent("GET", "/api/digest").count, 1)
    }

    /// Mail a verb sent away, from any window, leaves the brief and the rail's count at once, as the page's brief leaves
    /// out whatever is being filed: not once the server has carried it, which a server that doesn't answer puts off.
    func testMailSentAwayFromAnyWindowLeavesTheBriefAtOnce() async {
        scriptTheBrief(briefing: .brief(DeskFixture.brief))
        let app = MailApp(), desk = Desk()
        desk.use(app, routes: routes)
        await desk.brief.keepTallied()?.value
        await until { desk.brief.digest != nil }
        let first = desk.brief.needs[0]
        let reads = routes.sent("GET", "/api/digest").count
        XCTAssertEqual(desk.rail.needs(in: nil, grouped: false), 3)

        app.mailbox.sentAway([MailCopy(first)])

        XCTAssertFalse(desk.brief.needs.contains { $0.key == first.key })
        XCTAssertEqual(desk.rail.needs(in: nil, grouped: false), 2)
        XCTAssertEqual(routes.sent("GET", "/api/digest").count, reads, "nothing was read for it")
        withExtendedLifetime(desk) {}
    }

    func testMailChangingReadsOnlyTheTalliesUntilTheBriefIsOpenAndABurstReadsOnceMore() async {
        scriptTheBrief(briefing: .brief(DeskFixture.brief))
        routes.lists { _ in FakeCore.Listed([]) }
        let model = briefModel()
        model.paperTrailQuery = { "category:receipt" }
        XCTAssertNil(model.reread(), "nothing is kept yet, so mail changing reads nothing")
        await model.keepTallied()?.value
        XCTAssertEqual(model.needs.count, 3, "the rail's count")

        // A burst of events while a read is under way: one more read, not one each.
        let burst = (0..<5).map { _ in model.reread() }
        for read in burst { await read?.value }
        XCTAssertEqual(routes.sent("GET", "/api/digest").count, 2)
        for path in ["/api/upcoming", "/api/waiting-on-others", "/api/tidy", "/api/folders"] {
            XCTAssertEqual(routes.sent("GET", path).count, 0, "\(path) waits for the brief to open")
        }
        XCTAssertEqual(routes.listReads, 0, "and so does the paper trail")

        /// How often today and next were read, and the paper trail.
        func beside() -> [Int] { [routes.sent("GET", "/api/upcoming").count, routes.listReads] }
        await model.load()
        XCTAssertEqual(beside(), [1, 1])
        await model.reread()?.value
        XCTAssertEqual(beside(), [2, 2], "open, all it shows is read again")
        model.close()
        await model.reread()?.value
        XCTAssertEqual(beside(), [2, 2], "closed, only the tallies")
        XCTAssertEqual(routes.sent("GET", "/api/digest").count, 5)
    }

    func testWritingAgainAtTheLimitSaysSo() async {
        scriptTheBrief(briefing: .brief(DeskFixture.brief))
        overLimit("POST", "/api/briefing/refresh")
        let model = briefModel()
        await model.load()

        await model.write(again: true)

        XCTAssertEqual(model.trouble, .limit)
        XCTAssertEqual(model.brief, DeskFixture.brief, "the brief already shown stays")
        XCTAssertFalse(model.writing)
    }

    func testTidyFilesWhatIsSafeAsOneUndoableAction() async {
        scriptTheBrief(briefing: .brief(DeskFixture.brief))
        let model = briefModel()
        await model.load()

        await model.fileTidy()

        XCTAssertEqual(routes.commands, [.file(verb: .archive, rows: [Self.item(105).alone, Self.item(106).alone])])
        XCTAssertTrue(model.tidy.isEmpty, "filed rows leave before the lists are read again")
        XCTAssertEqual(said, "Archived 2")
        XCTAssertEqual(undo, Undoable(name: "Archive", group: "command:1"))
    }

    func testACardFiledToTrashSaysWhereItWent() async {
        scriptTheBrief(briefing: .brief(DeskFixture.brief))
        let model = briefModel()
        await model.load()

        await model.file(model.needs[0], .trash)

        XCTAssertEqual(routes.commands, [.file(verb: .trash, rows: [Self.item(101).alone])])
        XCTAssertEqual(said, "Deleted · in the mailbox's Trash")
        XCTAssertEqual(undo, Undoable(name: "Delete", group: "command:1"))
        XCTAssertFalse(model.needs.contains { $0.key == 101 })
    }

    func testADismissedTidyRunStaysDismissed() async {
        scriptTheBrief(briefing: .brief(DeskFixture.brief))
        routes.answer("GET", "/api/tidy", API.TidyRun(filed: 3, group: "tidy-1", items: [], ok: true))
        let defaults = UserDefaults(suiteName: "mm-desk-tests-\(UUID().uuidString)")!
        let model = BriefModel(link: link, notices: notices, defaults: defaults)
        // The script's first answer is the empty run: read again for the one that filed.
        await model.refresh()
        await model.refresh()
        XCTAssertEqual(model.tidyShown?.group, "tidy-1")

        model.dismissTidy()

        XCTAssertNil(model.tidyShown)
        XCTAssertNil(BriefModel(link: link, notices: notices, defaults: defaults).tidyShown)
        XCTAssertEqual(defaults.string(forKey: BriefModel.tidyDismissedKey), "tidy-1")
    }

    func testATidyRunIsTakenBackByItsGroup() async {
        routes.answer("GET", "/api/tidy", API.TidyRun(filed: 3, group: "tidy-1", items: [], ok: true))
        routes.answer("GET", "/api/tidy", API.TidyRun(filed: 0, group: nil, items: [], ok: true))
        let model = briefModel()
        await model.refresh()
        XCTAssertEqual(model.tidyShown?.group, "tidy-1")

        await model.undoTidy()

        XCTAssertEqual(routes.commands, [.undo(group: "tidy-1")])
        XCTAssertNil(model.tidyShown, "read again: nothing of it is left to take back")
        XCTAssertNil(said)
    }

    /// What a mail server kept from going back is said, and the run stands with what is left of it.
    func testATidyRunTakenBackInPartSaysSo() async {
        for left in [3, 2] {
            routes.answer("GET", "/api/tidy", API.TidyRun(filed: left, group: "tidy-1", items: [], ok: true))
        }
        routes.comesTo { ($0.count, $0.failed) = (1, 2) }
        let model = briefModel()
        await model.refresh()

        await model.undoTidy()

        XCTAssertEqual(said, "2 couldn’t be restored — press Undo to try again")
        XCTAssertEqual(model.tidyShown?.filed, 2)
    }

    // MARK: Review and tasks

    func testAReviewNotYetWrittenIsWrittenOnOpen() async {
        routes.answer("GET", "/api/review", API.ReviewAnswer.reviewMissing(API.ReviewMissing(missing: true, ok: true)))
        routes.answer("POST", "/api/review", DeskFixture.review)
        let model = ReviewModel(link: link)

        await model.open()

        XCTAssertEqual(model.review, DeskFixture.review)
        await model.open()
        XCTAssertEqual(routes.sent("POST", "/api/review").count, 1, "an open review isn't written again")
    }

    func testAReviewWithAIOffSaysSo() async {
        routes.answer("GET", "/api/review", API.ReviewAnswer.reviewMissing(API.ReviewMissing(missing: true, ok: true)))
        aiOff("POST", "/api/review")
        let model = ReviewModel(link: link)

        await model.open()

        XCTAssertEqual(model.stage, .aiOff)
    }

    func testATaskMarkedDoneIsSentAndTheListReadAgain() async {
        routes.answer("GET", "/api/tasks", DeskFixture.tasks)
        routes.answer("POST", "/api/tasks/done", API.TaskGone(ok: true))
        let model = TasksModel(link: link, notices: notices)
        await model.load()
        XCTAssertEqual(model.open, 1)

        await model.mark(model.tasks[0], done: true)

        XCTAssertEqual(routes.sent("POST", "/api/tasks/done").first?["id"], .number(1))
        XCTAssertEqual(routes.sent("POST", "/api/tasks/done").first?["done"], .bool(true))
        XCTAssertEqual(routes.sent("GET", "/api/tasks").count, 2)
        XCTAssertEqual(TasksModel.copy(of: model.tasks[0]), Self.item(104))
        XCTAssertNil(TasksModel.copy(of: model.tasks[1]), "a task whose mail is gone opens nothing")
    }

    // MARK: The Screener and curation

    func testTheScreenerDecidesBySenderAndWritesARule() async {
        routes.answer("GET", "/api/screener", DeskFixture.screener)
        routes.answer("POST", "/api/screener/suggest", DeskFixture.suggestions)
        routes.answer("POST", "/api/rules", API.RuleChanged(ok: true, reclassified: 12, rules: DeskFixture.rules,
                                                            token: "offers@deals.example.test", trashed: true))
        let model = ScreenerModel(account: "ada@example.test", link: link, notices: notices)
        await model.load()
        XCTAssertEqual(model.rows.count, 3)
        XCTAssertEqual(routes.sent("GET", "/api/screener").first?.query, ["account": "ada@example.test"])

        await model.suggest()
        XCTAssertEqual(model.suggestions?["offers@deals.example.test"]?.verdict, .block)
        await model.decide("offers@deals.example.test", .block)

        let rule = routes.sent("POST", "/api/rules").first
        XCTAssertEqual(rule?["token"], .string("offers@deals.example.test"))
        XCTAssertEqual(rule?["verdict"], .string("block"))
        XCTAssertEqual(said, "Screened out Daily Deals · trashed", "the sender as the app names them")
    }

    /// The Screener's words name a sender as the rest of the app does (`Words.calling`): a person by their first name,
    /// an organisation whole, and one with no name by their whole address, never the part before the @ in lower case.
    func testTheScreenersWordsNameTheSenderAsTheAppDoes() async {
        var queue = DeskFixture.screener
        queue.items.append(API.ScreenerItem(count: 1, domain: "example.test", fromAddr: "lin@example.test", fromName: "",
                                            when: "today"))
        // An organisation whose address carries the last word of its name: said whole, never "Guild".
        queue.items.append(API.ScreenerItem(count: 1, domain: "example.test", fromAddr: "gazette@example.test",
                                            fromName: "Guild Gazette", when: "today"))
        routes.answer("GET", "/api/screener", queue)
        routes.answer("POST", "/api/rules", API.RuleChanged(ok: true, reclassified: 1, rules: DeskFixture.rules,
                                                            token: "x", trashed: false))
        let model = ScreenerModel(account: "ada@example.test", link: link, notices: notices)
        await model.load()
        await model.decide("marie@example.test", .keep)
        XCTAssertEqual(said, "Let in Marie", "as the button says it")
        XCTAssertEqual(ScreenerModel.word(.keep), "Let in", "and so does the AI's hint")
        await model.decide("hello@studio.example.test", .block)
        XCTAssertEqual(said, "Screened out Studio Nine")
        await model.decide("lin@example.test", .block)
        XCTAssertEqual(said, "Screened out lin@example.test")
        await model.decide("gazette@example.test", .block)
        XCTAssertEqual(said, "Screened out Guild Gazette")
    }

    func testASenderWhoCameAfterTheAIWasAskedIsNotAskedYetUntilSuggestAgain() async {
        let newcomer = API.ScreenerItem(count: 1, domain: "example.test", fromAddr: "rosalind@example.test",
                                        fromName: "Rosalind Franklin", when: "now")
        var later = DeskFixture.screener
        later.items.insert(newcomer, at: 0)
        later.total = 4
        routes.answer("GET", "/api/screener", DeskFixture.screener)
        routes.answer("GET", "/api/screener", later)
        routes.answer("POST", "/api/screener/suggest", DeskFixture.suggestions)
        var again = DeskFixture.suggestions
        again.asked = 4
        routes.answer("POST", "/api/screener/suggest", again)
        let model = ScreenerModel(account: "ada@example.test", link: link, notices: notices)
        await model.load()
        XCTAssertEqual(model.said(of: "hello@studio.example.test"), .notAsked)

        await model.suggest()
        XCTAssertEqual(model.said(of: "hello@studio.example.test"), .unsure, "asked, and not sure")
        XCTAssertEqual(model.said(of: "marie@example.test"), .suggests(DeskFixture.suggestions.suggestions[0]))

        await model.load()
        XCTAssertEqual(model.said(of: "rosalind@example.test"), .notAsked, "she came after the AI was asked")
        XCTAssertEqual(routes.sent("POST", "/api/screener/suggest").count, 1, "only a press asks")

        await model.suggest()
        XCTAssertEqual(model.said(of: "rosalind@example.test"), .unsure)
        XCTAssertEqual(routes.sent("POST", "/api/screener/suggest").count, 2)
    }

    func testScreenerSuggestionsWithAIOffSaySo() async {
        aiOff("POST", "/api/screener/suggest")
        let model = ScreenerModel(account: "ada@example.test", link: link, notices: notices)

        await model.suggest()

        XCTAssertNil(model.suggestions)
        XCTAssertEqual(said, "AI is off: there is no API key")
    }

    /// A sender's chip says the way out the senders route names, before any preview: a way out by email is never
    /// called one click.
    func testTheUnsubscribeChipSaysTheWayOutTheListNames() {
        let model = CurateModel(link: link, notices: notices)
        let ways: [(API.UnsubMethod, String?)] = [(.mailto, "by email"), (.oneClick, "1-click"),
                                                  (.httpPage, "web page"), (.none, nil)]
        for (method, chip) in ways {
            var news = DeskFixture.flood.senders[0]
            news.unsubMethod = method
            XCTAssertEqual(model.unsubscribeChip(news), chip, method.rawValue)
        }
    }

    /// Where the list names no way out, none of the sender's headers read, the chip says only that it is a newsletter,
    /// and once the preview has said how, the chip says it, over what the list named.
    func testTheUnsubscribeChipSaysHowOnceThePreviewHasSaid() async {
        let model = CurateModel(link: link, notices: notices)
        let (news, alerts) = (DeskFixture.flood.senders[0], DeskFixture.flood.senders[1])
        XCTAssertEqual(model.unsubscribeChip(news), "newsletter", "likely a way out, not yet how")
        XCTAssertNil(model.unsubscribeChip(alerts), "nothing says it has a way out")
        var named = news
        named.unsubMethod = .oneClick
        let ways: [(String, String?)] = [("mailto", "by email"), ("one-click", "1-click"), ("http-page", "web page"),
                                         ("none", nil)]
        for (method, _) in ways {
            var preview = DeskFixture.senderPreview
            preview.unsub = API.WayOut(httpsHost: method == "mailto" ? nil : "shop.example.test",
                                       mailtoTo: method == "mailto" ? "leave@shop.example.test" : nil, method: method)
            routes.answer("GET", "/api/cleanup/sender", preview)
        }
        for (method, chip) in ways {
            await model.previewCleanup("news@shop.example.test")
            XCTAssertEqual(model.unsubscribeChip(news), chip, method)
            XCTAssertEqual(model.unsubscribeChip(named), chip, "the preview's, over the list's: \(method)")
        }
    }

    func testASenderCleanupIsPreviewedArmedThenRunByItsToken() async {
        routes.answer("GET", "/api/cleanup/sender", DeskFixture.senderPreview)
        routes.answer("POST", "/api/cleanup/execute", API.CleanedUp(
            blockScope: .sender, blockedToken: "news@shop.example.test", method: "one-click", ok: true,
            reversible: API.Reversible(block: true, sweep: true, unsubscribe: false), status: "unsubscribed_oneclick",
            sweepCapped: false, sweepFailed: 0, sweepQueued: 0, swept: 31, undoGroup: "ug-1"))
        let model = CurateModel(link: link, notices: notices)

        await model.previewCleanup("news@shop.example.test")
        XCTAssertEqual(model.cleaning?.unsubscribe, true, "a one-click unsubscribe is on by default")
        await model.pressCleanup()
        XCTAssertEqual(model.cleaning?.armed, true)
        XCTAssertTrue(routes.sent("POST", "/api/cleanup/execute").isEmpty)
        await model.pressCleanup()

        let sent = routes.sent("POST", "/api/cleanup/execute").first
        XCTAssertEqual(sent?["confirm_token"], .string("tok-1"))
        XCTAssertEqual(sent?["from_addr"], .string("news@shop.example.test"))
        XCTAssertEqual(sent?["do_unsubscribe"], .bool(true))
        XCTAssertNil(model.cleaning)
        XCTAssertEqual(said, "Blocked · swept 31 · unsubscribed")
        XCTAssertEqual(undo, Undoable(name: "Clean Up", group: "ug-1"))
    }

    /// The cleanup's note says an unsubscribe can't be undone only when one will be sent: with the box unticked, or
    /// with no way to unsubscribe, or a page that only opens in the browser, Undo takes back all the cleanup does.
    func testACleanupSaysUnsubscribingCantBeUndoneOnlyWhenItSendsOne() {
        func note(_ method: String, ticked: Bool) -> String {
            var preview = DeskFixture.senderPreview
            preview.unsub.method = method
            return CurateModel.Cleaning(preview: preview, scope: .sender, unsubscribe: ticked).undoNote
        }
        let sends = "Block + sweep undo with Undo. Unsubscribing can’t be undone."
        let undoes = "Block + sweep undo with Undo."
        XCTAssertEqual(note("one-click", ticked: true), sends)
        XCTAssertEqual(note("mailto", ticked: true), sends)
        XCTAssertEqual(note("one-click", ticked: false), undoes, "the box unticked sends nothing")
        XCTAssertEqual(note("mailto", ticked: false), undoes)
        XCTAssertEqual(note("http-page", ticked: true), undoes, "a page opened sends nothing")
        XCTAssertEqual(note("none", ticked: false), undoes)
    }

    /// The line Undo can't take back stands only over an unsubscribe that will go: unticked, the sheet says nothing
    /// will, and a page opened in the browser sends nothing either.
    func testTheCantUndoLineStandsOnlyOverAnUnsubscribeThatGoes() {
        func line(_ method: String, ticked: Bool) -> CurateModel.Cleaning.UnsubscribeLine {
            var preview = DeskFixture.senderPreview
            preview.unsub.method = method
            return CurateModel.Cleaning(preview: preview, scope: .sender, unsubscribe: ticked).unsubscribeLine
        }
        XCTAssertEqual(line("one-click", ticked: true), .sends)
        XCTAssertEqual(line("mailto", ticked: true), .sends)
        XCTAssertEqual(line("one-click", ticked: false), .notAsked, "unticked, nothing goes")
        XCTAssertEqual(line("mailto", ticked: false), .notAsked)
        XCTAssertEqual(line("http-page", ticked: true), .opensPage, "a page opened sends nothing")
        XCTAssertEqual(line("http-page", ticked: false), .notAsked)
        XCTAssertEqual(line("none", ticked: false), .none)
    }

    /// Unticked for a sender, the unsubscribe box stays unticked as that sender's cleanup opens again, after Cancel
    /// or an Undo brought them back, so an unsubscribe Undo can't take back never comes back ticked. Another sender
    /// opens as ever. Changing it asks for the second press again.
    func testTheUnsubscribeBoxKeepsWhatThePersonChoseForThatSender() async {
        var other = DeskFixture.senderPreview
        other.fromAddr = "deals@loom.example.test"
        routes.answer("GET", "/api/cleanup/sender", DeskFixture.senderPreview)
        routes.answer("GET", "/api/cleanup/sender", DeskFixture.senderPreview)
        routes.answer("GET", "/api/cleanup/sender", other)
        let model = CurateModel(link: link, notices: notices)

        await model.previewCleanup("news@shop.example.test")
        XCTAssertEqual(model.cleaning?.unsubscribe, true, "ticked by default")
        await model.pressCleanup()
        XCTAssertEqual(model.cleaning?.armed, true)
        model.chooseUnsubscribe(false)
        XCTAssertEqual(model.cleaning?.unsubscribe, false)
        XCTAssertEqual(model.cleaning?.armed, false, "what it does changed: the second press is asked again")
        model.cleaning = nil

        await model.previewCleanup("News@Shop.example.test")
        XCTAssertEqual(model.cleaning?.unsubscribe, false, "as the person left it for this sender")
        model.cleaning = nil
        await model.previewCleanup("deals@loom.example.test")
        XCTAssertEqual(model.cleaning?.unsubscribe, true, "another sender opens as ever")
    }

    /// What Curate did goes on its sheet's Edit ▸ Undo too, a sheet being a window of its own whose undo manager is
    /// asked while it is in front: undone there, it is taken back as the toast's Undo takes it.
    func testACleanupIsOnTheSheetsEditUndoToo() async {
        routes.answer("GET", "/api/cleanup/sender", DeskFixture.senderPreview)
        routes.answer("POST", "/api/cleanup/execute", API.CleanedUp(
            blockScope: .sender, blockedToken: "news@shop.example.test", method: "one-click", ok: true,
            reversible: API.Reversible(block: true, sweep: true, unsubscribe: false), status: "unsubscribed_oneclick",
            sweepCapped: false, sweepFailed: 0, sweepQueued: 0, swept: 31, undoGroup: "ug-1"))
        let model = CurateModel(link: link, notices: notices)
        let sheet = UndoManager()
        sheet.groupsByEvent = false
        model.sheetUndo = sheet
        var undone: [String] = []
        model.undoFromSheet = { undone.append($0) }

        await model.previewCleanup("news@shop.example.test")
        await model.pressCleanup()
        sheet.beginUndoGrouping()
        await model.pressCleanup()
        sheet.endUndoGrouping()
        XCTAssertEqual(undo, Undoable(name: "Clean Up", group: "ug-1"), "the toast offers Undo")
        XCTAssertTrue(sheet.canUndo)
        XCTAssertEqual(sheet.undoActionName, "Clean Up")
        sheet.undo()
        XCTAssertEqual(undone, ["Clean Up"])
        XCTAssertFalse(sheet.canUndo, "once")
    }

    func testASweepIsPlannedThenRunOnConfirm() async {
        let going = [API.SweepBucket(bucket: "newsletters/marketing", count: 12, senders: [
            API.SweepSender(count: 9, fromAddr: "news@loom.example.test"),
            API.SweepSender(count: 3, fromAddr: "deals@loom.example.test")], subjects: ["Issue 12", "Spring sale"])]
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", going: going, heldBack: 2, planned: 12)]))
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: false, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", moved: 11, planned: 12, stragglers: ["k-9"])],
            undoGroup: "ug-sweep"))
        let model = CurateModel(link: link, notices: notices)

        await model.armSweep("ada@example.test")
        XCTAssertEqual(model.sweepArmed?.planned, 12)
        XCTAssertEqual(model.sweepArmed?.going, going, "what goes is shown before Confirm")
        XCTAssertNil(notices.shown, "a plan moves nothing, so there is nothing to say or undo")
        await model.sweep()

        let sent = routes.sent("POST", "/api/sweep")
        XCTAssertEqual(sent.map { $0["dry_run"] }, [.bool(true), .bool(false)])
        XCTAssertNil(model.sweepArmed)
        XCTAssertEqual(said, "Swept 11/12 · 1 unverified")
        XCTAssertEqual(undo, Undoable(name: "Sweep", group: "ug-sweep"))
    }

    /// Planning a sweep reads the whole Inbox from its server, and the sweep reads it again as it moves what goes: while
    /// either runs the account's card says so, and Sweep and Confirm ask nothing more of the server.
    func testWhileASweepIsPlannedOrRunsItSaysSoAndIsntAskedAgain() async {
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", planned: 12)]))
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: false, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", moved: 12, planned: 12)], undoGroup: "ug-sweep"))
        let model = CurateModel(link: link, notices: notices)

        routes.hold("POST", "/api/sweep")
        let planning = Task { await model.armSweep("ada@example.test") }
        await deskEventually { model.sweepBusy != nil }
        XCTAssertEqual(model.sweepBusy, .init(account: "ada@example.test", step: .planning))
        XCTAssertEqual(model.sweepBusy?.words, "Reading this Inbox to plan the sweep…")
        await model.armSweep("ada@example.test")
        await model.armSweep("work@example.test")
        XCTAssertEqual(routes.sent("POST", "/api/sweep").count, 1, "Sweep pressed again asks nothing more")
        routes.release("POST", "/api/sweep")
        await planning.value
        XCTAssertNil(model.sweepBusy, "it clears when the answer comes")
        XCTAssertEqual(model.sweepArmed?.planned, 12)

        routes.hold("POST", "/api/sweep")
        let sweeping = Task { await model.sweep() }
        await deskEventually { model.sweepBusy != nil }
        XCTAssertEqual(model.sweepBusy, .init(account: "ada@example.test", step: .sweeping))
        XCTAssertEqual(model.sweepBusy?.words, "Sweeping…")
        await model.sweep()
        await model.armSweep("ada@example.test")
        XCTAssertEqual(routes.sent("POST", "/api/sweep").count, 2, "Confirm and Sweep wait for the answer")
        routes.release("POST", "/api/sweep")
        await sweeping.value
        XCTAssertNil(model.sweepBusy)
        XCTAssertEqual(said, "Swept 12/12")
    }

    /// One plan on screen at a time: planning another account's sweep takes away the plan waiting for Confirm, whose
    /// Confirm would do nothing while the new plan is read.
    func testPlanningAnotherAccountsSweepTakesAwayThePlanWaitingForConfirm() async {
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", planned: 12)]))
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "work@example.test", planned: 4)]))
        let model = CurateModel(link: link, notices: notices)
        await model.armSweep("ada@example.test")
        XCTAssertEqual(model.sweepArmed?.account, "ada@example.test")

        routes.hold("POST", "/api/sweep")
        let planning = Task { await model.armSweep("work@example.test") }
        await deskEventually { model.sweepBusy != nil }
        XCTAssertNil(model.sweepArmed, "Ada's plan isn't left on screen with a Confirm that would do nothing")
        routes.release("POST", "/api/sweep")
        await planning.value
        XCTAssertEqual(model.sweepArmed?.account, "work@example.test", "only the new plan waits for Confirm")
        XCTAssertEqual(model.sweepArmed?.planned, 4)
    }

    /// A plan the server refused clears too, so Sweep can be pressed again.
    func testASweepsPlanThatFailedLetsSweepBePressedAgain() async {
        routes.refuse("POST", "/api/sweep", status: 502, detail: "The server is away")
        let model = CurateModel(link: link, notices: notices)
        await model.armSweep("ada@example.test")
        XCTAssertNil(model.sweepBusy)
        await model.armSweep("ada@example.test")
        XCTAssertEqual(routes.sent("POST", "/api/sweep").count, 2)
    }

    /// The server looked at the Inbox again and found nothing had left it, so it kept no way back.
    func testASweepTheServerStoppedBeforeAnythingMovedOffersNoUndo() async {
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", planned: 3)]))
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: false, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", error: "abort", moved: 0, planned: 3)]))
        let model = CurateModel(link: link, notices: notices)

        await model.armSweep("ada@example.test")
        await model.sweep()

        XCTAssertEqual(said, "Couldn’t reach the mail server, so nothing was swept. Try again in a moment. (abort)")
        XCTAssertNil(undo, "nothing went, so there is nothing to undo")
    }

    /// A sweep stopped where the server couldn't be asked again what had left the Inbox counts none gone, but keeps a
    /// way back for all it meant to move: it says it couldn't check how much went, not that nothing was swept, and
    /// offers the Undo that puts back whatever did.
    func testASweepStoppedWhereTheServerCantBeAskedAgainSaysSoAndOffersUndo() async {
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", planned: 3)]))
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: false, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", error: "ConnectionLost", moved: 0, planned: 3)],
            undoGroup: "ug-sweep"))
        let model = CurateModel(link: link, notices: notices)

        await model.armSweep("ada@example.test")
        await model.sweep()

        XCTAssertEqual(said, """
            Couldn’t reach the mail server, so the sweep stopped part way and MailMind couldn’t check how much went. \
            Undo puts back whatever did; sweep again for the rest. (ConnectionLost)
            """)
        XCTAssertEqual(undo, Undoable(name: "Sweep", group: "ug-sweep"),
                       "some of it may be in the Trash, and Undo brings back whatever is")
    }

    /// A sweep the server stopped part way says how many went, that Undo brings them back, and to sweep again for
    /// the rest; its class only after the words.
    func testASweepStoppedPartWaySaysUndoBringsBackWhatWent() async {
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", planned: 30)]))
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: false, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", error: "ConnectionLost", moved: 12, planned: 30)],
            undoGroup: "ug-sweep"))
        let model = CurateModel(link: link, notices: notices)

        await model.armSweep("ada@example.test")
        await model.sweep()

        XCTAssertEqual(said, """
            Couldn’t reach the mail server, so the sweep stopped after 12. Undo brings them back; sweep again for the \
            rest. (ConnectionLost)
            """)
        XCTAssertEqual(undo, Undoable(name: "Sweep", group: "ug-sweep"))
        XCTAssertEqual(CurateModel.sweepStopped("ConnectionLost", moved: 1), """
            Couldn’t reach the mail server, so the sweep stopped after 1. Undo brings it back; sweep again for the rest. \
            (ConnectionLost)
            """)
    }

    /// A plan the server couldn't make says so in words, and one that got no answer says what to do, or the server's
    /// own words when it refused.
    func testASweepsPlanThatFailedSaysWhatToDo() async {
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", error: "TimeoutError", planned: 0)]))
        let model = CurateModel(link: link, notices: notices)
        await model.armSweep("ada@example.test")
        XCTAssertNil(model.sweepArmed)
        XCTAssertEqual(said, "Couldn’t reach the mail server, so nothing was swept. Try again in a moment. (TimeoutError)")

        let none = DeskRoutes()
        none.answer("POST", "/api/sweep", status: 503, json: "{}")
        let unanswered = CurateModel(link: CoreLink(none), notices: notices)
        await unanswered.armSweep("ada@example.test")
        XCTAssertEqual(said, "Couldn’t look at this Inbox. Try again in a moment.")

        let refusing = DeskRoutes()
        refusing.refuse("POST", "/api/sweep", status: 409, detail: "MailMind is read-only.")
        await CurateModel(link: CoreLink(refusing), notices: notices).armSweep("ada@example.test")
        XCTAssertEqual(said, "MailMind is read-only.")
        XCTAssertEqual(CurateModel.sweepFailed(Problem(CoreAnswer(status: 502, contentType: "", headers: [], body: Data())),
                                               planning: false),
                       "The sweep didn’t finish. Try again in a moment.")
    }

    func testACardOffersToSweepOnlyWhatASweepWouldMove() {
        var ada = DeskFixture.stats.accounts[0]
        XCTAssertEqual(CurateModel.sweepOffer(ada), 20, "the junk read and unstarred, not all 36")
        ada.sweepable = 0
        XCTAssertNil(CurateModel.sweepOffer(ada), "no button when a sweep would move nothing")
    }

    func testASweepThatLeavesEverythingSaysWhatStays() async {
        routes.answer("POST", "/api/sweep", API.Swept(dryRun: true, generated: "", ok: true, results: [
            API.AccountSwept(account: "ada@example.test", heldBack: 3, planned: 0)]))
        let model = CurateModel(link: link, notices: notices)

        await model.armSweep("ada@example.test")

        XCTAssertNil(model.sweepArmed)
        XCTAssertEqual(said, "Nothing to sweep: 3 starred or unread stay")
    }

    func testASweepsPlanSaysWhatStaysWhatWaitsAndWhatUndoCantBringBack() {
        let plan = API.AccountSwept(account: "ada@example.test", capped: true, heldBack: 1, noUndo: 2, planned: 500)
        XCTAssertEqual(CurateModel.sweepNotes(plan), [
            "1 starred or unread message stays in your Inbox.",
            "The newest 500 only — sweep again for the rest.",
            "2 of them can’t be brought back with Undo."])
        XCTAssertEqual(CurateModel.undoLine(plan), "Undo puts the rest back.", "not all of it, beside the line above")
        let whole = API.AccountSwept(account: "ada@example.test", capped: false, heldBack: 4, noUndo: 0, planned: 3)
        XCTAssertEqual(CurateModel.sweepNotes(whole), ["4 starred or unread messages stay in your Inbox."])
        XCTAssertEqual(CurateModel.undoLine(whole), "Undo puts it all back.")
        XCTAssertEqual(CurateModel.undoLine(API.AccountSwept(account: "ada@example.test", planned: 3)),
                       "Undo puts it all back.")
        XCTAssertEqual(CurateModel.bucketWords("newsletters/marketing"), "Newsletters and marketing")
        XCTAssertEqual(CurateModel.bucketWords("something/new"), "something/new")
        XCTAssertEqual(CurateModel.sweepSenders(API.SweepBucket(bucket: "spam/scam", count: 3, senders: [
            API.SweepSender(count: 2, fromAddr: "win@prizes.example.test"),
            API.SweepSender(count: 1, fromAddr: "lotto@prizes.example.test")], subjects: [])),
                       "win@prizes.example.test (2), lotto@prizes.example.test")
    }

    func testARuleChangedReadsTheRulesTheServerSends() async {
        routes.answer("POST", "/api/rules", API.RuleChanged(ok: true, reclassified: 0, rules: DeskFixture.rules,
                                                            token: "school.example.test", trashed: false))
        let model = CurateModel(link: link, notices: notices)
        var changed = 0
        model.changed = { changed += 1 }

        await model.rule("  school.example.test ", .keep)

        XCTAssertEqual(routes.sent("POST", "/api/rules").first?["token"], .string("school.example.test"))
        XCTAssertEqual(model.rules, DeskFixture.rules)
        XCTAssertEqual(said, "Keeping school.example.test")
        XCTAssertEqual(changed, 0, "nothing stored was read differently")
    }

    /// What names no sender (a number pasted before the address) is refused in the server's words, which the sheet
    /// says as the page's toast does; a rule that got no answer says it failed.
    func testARuleTheServerRefusesSaysWhyInItsWords() async {
        let words = "A rule names one address, such as name@example.com, or one domain, such as example.com."
        routes.refuse("POST", "/api/rules", status: 400, detail: words)
        let model = CurateModel(link: link, notices: notices)

        let kept = await model.rule("50506 spam@lottery.example.test", .keep)

        XCTAssertFalse(kept, "so the field keeps what was typed")
        XCTAssertEqual(said, words)
        XCTAssertNil(model.rules)
        let none = DeskRoutes()
        none.answer("POST", "/api/rules", status: 503, json: "{}")
        await CurateModel(link: CoreLink(none), notices: notices).rule("spam@lottery.example.test", .block)
        XCTAssertEqual(said, "Rule failed")
    }

    // MARK: Shelf lives

    private static let loom = "news@loom.example.test"

    private static func going(_ count: Int, examples: Int = 1, failed: [String] = []) -> API.ExpiryPreview {
        API.ExpiryPreview(
            count: count,
            examples: (0..<examples).map { _ in
                API.ExpiringMessage(account: "ada@example.test", arrived: "2026-10-28T07:00:00+00:00", fromAddr: loom,
                                    subject: "This week: five new patterns")
            },
            hours: 48,
            results: [API.AccountExpiring(account: "ada@example.test", count: count)]
                + failed.map { API.AccountExpiring(account: $0, count: 0, error: "abort") },
            token: loom)
    }

    /// The sheet shows what the next round would take before anything is kept, and what is kept is the sender and the
    /// hours the server read and showed.
    func testAShelfLifeIsPreviewedThenKeptAsTheServerShowedIt() async throws {
        let shown = Self.going(1)
        routes.answer("GET", "/api/rules/expiry", shown)
        var kept = DeskFixture.rules
        kept.expireHours = [Self.loom: 48]
        routes.answer("POST", "/api/rules", API.RuleChanged(ok: true, placedIn: "expire_hours", reclassified: 0,
                                                            rules: kept, token: Self.loom, trashed: false))
        let model = CurateModel(link: link, notices: notices)
        var form = CurateModel.ShelfForm.new()
        form.token = "  News@Loom.example.test "
        form.amount = "2"
        model.shelfForm = form

        let preview = try await model.previewShelfLife(form)

        XCTAssertEqual(preview, shown)
        XCTAssertEqual(routes.sent("GET", "/api/rules/expiry").first?.query,
                       ["token": "News@Loom.example.test", "hours": "48"], "two days, in the server's hours")
        XCTAssertTrue(routes.sent("POST", "/api/rules").isEmpty, "seeing what goes keeps nothing")
        XCTAssertNotNil(model.shelfForm)

        try await model.keepShelfLife(shown)

        let sent = routes.sent("POST", "/api/rules").first
        XCTAssertEqual(sent?["token"], .string(Self.loom))
        XCTAssertEqual(sent?["verdict"], .string("expire"))
        XCTAssertEqual(sent?["hours"], .number(48))
        XCTAssertEqual(model.shelfLives.map(\.token), [Self.loom])
        XCTAssertEqual(model.shelfLives.first?.hours, 48)
        XCTAssertNil(model.shelfForm, "the sheet goes once it is kept")
        XCTAssertEqual(said, "Mail from news@loom.example.test leaves your Inbox after 2 days")
    }

    func testClearingAShelfLifeSendsNoHoursAndReadsTheRulesTheServerSends() async {
        routes.answer("POST", "/api/rules", API.RuleChanged(ok: true, reclassified: 0, rules: DeskFixture.rules,
                                                            token: Self.loom, trashed: false))
        let model = CurateModel(link: link, notices: notices)

        await model.clearShelfLife(Self.loom)

        let sent = routes.sent("POST", "/api/rules").first
        XCTAssertEqual(sent?["verdict"], .string("expire"))
        XCTAssertEqual(sent?["hours"], .number(0))
        XCTAssertEqual(model.rules, DeskFixture.rules)
        XCTAssertTrue(model.shelfLives.isEmpty)
        XCTAssertEqual(said, "Cleared the shelf life for news@loom.example.test")
    }

    /// What names no sender, or is no shelf life, is refused in the server's words, which the sheet shows; what is no
    /// whole number of hours never reaches the server.
    func testAShelfLifeTheServerRefusesSaysWhyInItsWords() async {
        let words = "A shelf life is a whole number of hours, 1 or more."
        routes.refuse("GET", "/api/rules/expiry", status: 400, detail: words)
        let model = CurateModel(link: link, notices: notices)
        var form = CurateModel.ShelfForm.new()
        form.token = Self.loom
        form.amount = "0"
        do {
            _ = try await model.previewShelfLife(form)
            XCTFail("a shelf life of no hours was previewed")
        } catch {
            XCTAssertEqual(CurateModel.shelfLifeFailed(error, else: "Couldn’t look at your Inbox."), words)
        }
        form.amount = "soon"
        do {
            _ = try await model.previewShelfLife(form)
            XCTFail("a shelf life of no number was previewed")
        } catch {
            XCTAssertEqual(CurateModel.shelfLifeFailed(error, else: "Couldn’t look at your Inbox."),
                           "Say how long as a whole number of hours or days.")
        }
        XCTAssertEqual(routes.sent("GET", "/api/rules/expiry").count, 1, "only the one that was a number")
        XCTAssertTrue(routes.sent("POST", "/api/rules").isEmpty)
    }

    func testTheSheetCountsInHoursOrDaysAndTheServerInHours() {
        typealias Form = CurateModel.ShelfForm
        XCTAssertEqual(Form.changing(Self.loom, hours: 48), Form(token: Self.loom, amount: "2", unit: .days, held: true))
        XCTAssertEqual(Form.changing(Self.loom, hours: 36), Form(token: Self.loom, amount: "36", unit: .hours, held: true))
        let hours = { (amount: String, unit: Form.Unit) in Form(token: Self.loom, amount: amount, unit: unit, held: false).hours }
        XCTAssertEqual(hours("3", .days), 72)
        XCTAssertEqual(hours(" 12 ", .hours), 12)
        XCTAssertEqual(hours("1.5", .days), 36)
        XCTAssertEqual(hours("0", .days), 0, "the server's to refuse")
        XCTAssertEqual(hours("-2", .hours), -2, "the server's to refuse")
        for typed in ["", "soon", "1.5", "1e3", "7 days", "0x10", "inf"] {
            XCTAssertNil(hours(typed, .hours), typed)
        }
        XCTAssertNil(hours("0.3", .days))
        XCTAssertNil(hours("99999999999999999999", .days))
        XCTAssertEqual(CurateModel.lifeWords(1), "1 hour")
        XCTAssertEqual(CurateModel.lifeWords(36), "36 hours")
        XCTAssertEqual(CurateModel.lifeWords(24), "1 day")
        XCTAssertEqual(CurateModel.lifeWords(720), "30 days")
    }

    /// The sheet's two presses, the Mac's and the iPhone's and iPad's: the first looks, the second keeps what was
    /// shown. A change to what is typed after a look asks again before anything is kept, and a refusal is said on the
    /// sheet in the server's words, which a press again clears.
    func testAShelfLifeSheetLooksFirstThenKeepsWhatItShowed() async {
        var kept = DeskFixture.rules
        kept.expireHours = [Self.loom: 48]
        routes.answer("POST", "/api/rules", API.RuleChanged(ok: true, placedIn: "expire_hours", reclassified: 0,
                                                            rules: kept, token: Self.loom, trashed: false))
        routes.answer("GET", "/api/rules/expiry", Self.going(3))
        let model = CurateModel(link: link, notices: notices)
        var form = CurateModel.ShelfForm.new()
        form.token = Self.loom
        form.amount = "2"
        model.shelfForm = form
        let ask = ShelfLifeAsk(form, model: model)
        XCTAssertEqual(ask.pressWords, "See What Goes")

        var done = await ask.press()
        XCTAssertFalse(done, "a look keeps nothing")
        XCTAssertEqual(ask.shown, Self.going(3))
        XCTAssertEqual(ask.pressWords, "Set Shelf Life")
        XCTAssertTrue(routes.sent("POST", "/api/rules").isEmpty)

        ask.form.amount = "3"
        XCTAssertNil(ask.shown, "what was shown was of two days")
        XCTAssertEqual(ask.pressWords, "See What Goes")
        _ = await ask.press()
        XCTAssertEqual(routes.sent("GET", "/api/rules/expiry").last?.query["hours"], "72")
        ask.form = ask.form
        XCTAssertNotNil(ask.shown, "nothing changed, so what was shown stands")

        done = await ask.press()
        XCTAssertTrue(done)
        XCTAssertEqual(routes.sent("POST", "/api/rules").first?["hours"], .number(48), "the hours the server showed")
        XCTAssertNil(model.shelfForm)
        XCTAssertFalse(ask.busy)

        let refusing = DeskRoutes()
        refusing.refuse("GET", "/api/rules/expiry", status: 400, detail: "A shelf life is a whole number of hours, 1 or more.")
        refusing.answer("GET", "/api/rules/expiry", Self.going(0))
        let held = ShelfLifeAsk(.changing(Self.loom, hours: 48),
                                model: CurateModel(link: CoreLink(refusing), notices: notices))
        held.form.amount = "soon"
        done = await held.press()
        XCTAssertFalse(done)
        XCTAssertEqual(held.why, "Say how long as a whole number of hours or days.")
        XCTAssertTrue(refusing.sent.isEmpty, "what is no number never reaches the server")
        held.form.amount = "0"
        XCTAssertEqual(held.why, "", "a change clears what was said")
        _ = await held.press()
        XCTAssertEqual(held.why, "A shelf life is a whole number of hours, 1 or more.")
        XCTAssertNil(held.shown)
        held.form.amount = "1"
        _ = await held.press()
        XCTAssertEqual(held.why, "")
        XCTAssertEqual(held.pressWords, "Save", "one a sender has is changed")
    }

    func testAPreviewSaysHowMuchGoesWhatItDoesntNameAndWhatItCouldntLookAt() {
        XCTAssertEqual(CurateModel.goingWords(0), "Nothing in your Inbox is that old yet, so nothing goes for now.")
        XCTAssertEqual(CurateModel.goingWords(1),
                       "1 message in your Inbox is older than that, and goes to Trash the next time MailMind checks.")
        XCTAssertEqual(CurateModel.goingWords(12),
                       "12 messages in your Inbox are older than that, and go to Trash the next time MailMind checks.")
        XCTAssertEqual(CurateModel.moreWords(Self.going(12, examples: 5)), "and 7 more")
        XCTAssertNil(CurateModel.moreWords(Self.going(5, examples: 5)))
        let nameOf = { (account: String) in account == "bea@example.test" ? "Bea" : "Cy" }
        XCTAssertNil(CurateModel.unreadWords(Self.going(1), nameOf))
        XCTAssertEqual(CurateModel.unreadWords(Self.going(1, failed: ["bea@example.test"]), nameOf),
                       "Couldn’t look at Bea, so there may be more. Try again in a moment.")
        XCTAssertEqual(CurateModel.unreadWords(Self.going(1, failed: ["bea@example.test", "cy@example.test"]), nameOf),
                       "Couldn’t look at Bea and Cy, so there may be more. Try again in a moment.")
    }

    // MARK: A sentence in the search field

    func testASentenceIsTranslatedOnceAndOnlyWithAIOn() async {
        routes.answer("POST", "/api/ai/do-plan", API.AiDoPlanAnswer.planIsASearch(
            API.PlanIsASearch(filter: " from:lin newer_than:30d ", intent: "search", ok: true)))
        let prose = ProseSearch(link: link)

        let off = await prose.translate("invoices from lin last month", aiOn: false)
        XCTAssertNil(off)
        let literal = await prose.translate("quarterly budget review", aiOn: true)
        XCTAssertNil(literal)
        XCTAssertTrue(routes.sent.isEmpty, "with AI off, or words that aren't a sentence, nothing is asked")

        let first = await prose.translate("invoices from lin last month", aiOn: true)
        let again = await prose.translate("invoices from lin last month", aiOn: true)
        XCTAssertEqual(first, "from:lin newer_than:30d")
        XCTAssertEqual(again, "from:lin newer_than:30d")
        XCTAssertEqual(routes.sent("POST", "/api/ai/do-plan").count, 1, "the same words again cost nothing")
        XCTAssertEqual(routes.sent("POST", "/api/ai/do-plan").first?["cmd"], .string("invoices from lin last month"))
        XCTAssertNil(prose.translating)

        prose.keepLiteral("invoices from lin last month")
        let kept = await prose.translate("invoices from lin last month", aiOn: true)
        XCTAssertNil(kept, "a translation taken back stays taken back")
    }

    func testAFailedOrSameTranslationLeavesTheLiteralSearch() async {
        overLimit("POST", "/api/ai/do-plan")
        routes.answer("POST", "/api/ai/do-plan", API.AiDoPlanAnswer.planIsASearch(
            API.PlanIsASearch(filter: "Mail From Lin Yesterday", intent: "search", ok: true)))
        let prose = ProseSearch(link: link)

        let limited = await prose.translate("mail from lin yesterday", aiOn: true)
        XCTAssertNil(limited)
        let same = await prose.translate("mail from lin yesterday", aiOn: true)
        XCTAssertNil(same)
        XCTAssertNil(prose.translating)
    }

    // MARK: Commands

    func testAttentionsCommandsFollowTheStack() {
        let model = AttentionModel(link: link, notices: notices)
        var asked: [MailCopy] = []
        let inbox = AttentionCommands.list(copies: [DeskFixture.ada], stack: nil, model: model) { asked = $0 }
        XCTAssertEqual(inbox.map(\.id), ["snooze", "mute", "later"])
        XCTAssertEqual(inbox.map(\.key), ["h", "w", "l"])
        XCTAssertEqual(inbox.map(\.label), ["Snooze…", "Mute thread", "Reply later"])
        inbox[0].run()
        XCTAssertEqual(asked, [DeskFixture.ada])

        let muted = AttentionCommands.list(copies: [DeskFixture.ada], stack: .muted, model: model) { _ in }
        XCTAssertEqual(muted[1].label, "Unmute thread")
        let later = AttentionCommands.list(copies: [DeskFixture.ada], stack: .replyLater, model: model) { _ in }
        XCTAssertEqual(later[2].label, "Reply later — Done")
        let waiting = AttentionCommands.list(copies: [DeskFixture.ada], stack: .waiting, model: model) { _ in }
        XCTAssertEqual(waiting.last?.id, "dismiss")
        XCTAssertTrue(AttentionCommands.list(copies: [], stack: nil, model: model) { _ in }.isEmpty)
    }

    /// The stack is the list the window shows, of one account or of every one; an Inbox is none.
    func testTheStackIsTheListTheWindowShows() {
        let app = MailApp(), desk = Desk()
        XCTAssertNil(desk.stack, "no window yet")
        desk.use(app, routes: routes)
        for stack in VirtualFolder.allCases {
            for account in [nil, Fixture.ada] {
                app.place = .virtual(stack, account: account)
                XCTAssertEqual(desk.stack, stack)
            }
        }
        app.place = .folder(account: Fixture.ada, folder: "INBOX")
        XCTAssertNil(desk.stack)
        withExtendedLifetime(app) {}
    }

    func testAMuteCommandMutesWhatWasChosen() async {
        let model = AttentionModel(link: link, notices: notices)

        AttentionCommands.list(copies: [DeskFixture.grace], stack: nil, model: model) { _ in }[1].run()

        await deskEventually { self.said == "Muted" }
        XCTAssertEqual(routes.commands, [.mute(rows: [DeskFixture.grace.alone])])
    }

    /// What the desk says of a refusal or a failure shows a refusal's mark, never the tick, as the mailbox's do: a rule
    /// the server turned down, said on the desk's own toast and through the window's.
    func testARefusalShowsTheAlertNotTheTick() async {
        routes.refuse("POST", "/api/rules", status: 400, detail: "A rule names one address or one domain.")
        let model = CurateModel(link: link, notices: notices)
        let kept = await model.rule("not an address", .block)
        XCTAssertFalse(kept)
        XCTAssertEqual(said, "A rule names one address or one domain.")
        XCTAssertEqual(notices.shown?.refused, true)
        XCTAssertEqual(MailboxToast.icon(said ?? "", refused: true), .alert)
        XCTAssertEqual(MailboxToast.icon(said ?? ""), .check, "its words alone would have taken the tick")

        let app = MailApp()
        let mailbox = app.mailbox
        notices.relay = { text, undo, refused in mailbox.say(text, undo: undo, refused: refused) }
        routes.refuse("POST", "/api/rules", status: 400, detail: "A rule names one address or one domain.")
        _ = await model.rule("not an address", .block)
        XCTAssertEqual(mailbox.toast?.refused, true, "the window's toast says it as a refusal too")
        XCTAssertEqual(MailboxToast.icon(mailbox.toast?.text ?? "", refused: mailbox.toast?.refused ?? false), .alert)
        withExtendedLifetime(app) {}
    }

    /// The status's own refusals (a setting the server turned down, say) show the alert as well.
    func testTheStatussRefusalsShowTheAlert() {
        let status = AppStatus(newMail: NewMailAlerts(notifier: SystemNotifier.Silent(), isActive: { true },
                                                      badge: { _ in }, announce: { _ in }))
        status.say("The Undo Send window must be 5 to 60 seconds.", refused: true)
        XCTAssertEqual(status.notice?.refused, true)
        status.say("Diagnostics copied")
        XCTAssertEqual(status.notice?.refused, false)
    }

    /// Curate's sheet says the window's toast on itself while it is up, so the window's foot, under it, doesn't say it
    /// again; other sheets leave it to the window.
    func testCuratesToastIsSaidOnceOnItsSheet() {
        XCTAssertFalse(WindowToasts.saysMailboxToast(under: .curate))
        XCTAssertTrue(WindowToasts.saysMailboxToast(under: nil))
        XCTAssertTrue(WindowToasts.saysMailboxToast(under: .review))
        XCTAssertTrue(WindowToasts.saysMailboxToast(under: .commitments))
    }

    func testNoticesGoWhereTheWindowSaysThem() {
        let snooze = Undoable(name: "Snooze", group: "command:1")
        var heard: [String] = [], offered: [Undoable?] = []
        notices.relay = { text, undo, _ in (heard, offered) = (heard + [text], offered + [undo]) }

        notices.say("Snoozed", undo: snooze)
        notices.say("Unsnoozed")

        XCTAssertNil(notices.shown)
        XCTAssertEqual(heard, ["Snoozed", "Unsnoozed"])
        XCTAssertEqual(offered, [snooze, nil], "with what Undo takes back")
    }

    // MARK: Invites

    func testAnRSVPIsQueuedAndUndoCancelsIt() async {
        let queued = API.RsvpQueued(decision: .accept, ok: true, organizer: "Grace Hopper", outboxId: 77, queued: true,
                                    summary: "Design review", undoSeconds: 10)
        routes.answer("POST", "/api/invite/rsvp", queued)
        routes.answer("POST", "/api/outbox/cancel", API.Cancelled(ok: true))
        let replies = InviteReplies(link: link, notices: notices)

        await replies.reply(to: DeskFixture.ada, .accept)
        guard case .queued(let held, _)? = replies.said[DeskFixture.ada] else { return XCTFail("not queued") }
        XCTAssertEqual(held, queued)
        XCTAssertEqual(said, "RSVP: Accepted ✓")
        XCTAssertEqual(routes.sent("POST", "/api/invite/rsvp").first?["decision"], .string("accept"))

        await replies.undo(DeskFixture.ada)

        XCTAssertEqual(routes.sent("POST", "/api/outbox/cancel").first?["id"], .number(77))
        XCTAssertEqual(replies.said[DeskFixture.ada], .taken(.accept))
        XCTAssertEqual(said, "RSVP not sent")
        replies.again(DeskFixture.ada)
        XCTAssertNil(replies.said[DeskFixture.ada])
    }

    func testAnUndoTooLateSaysTheReplyWent() async {
        routes.answer("POST", "/api/invite/rsvp", API.RsvpQueued(
            decision: .decline, ok: true, organizer: "", outboxId: 78, queued: true, summary: "", undoSeconds: 10))
        routes.refuse("POST", "/api/outbox/cancel", status: 409, detail: "Already sent.")
        let replies = InviteReplies(link: link, notices: notices)

        await replies.reply(to: DeskFixture.ada, .decline)
        await replies.undo(DeskFixture.ada)

        guard case .sent? = replies.said[DeskFixture.ada] else { return XCTFail("not sent") }
        XCTAssertEqual(said, "✓ Sent — too late to undo")
    }

    func testAFailedRSVPSaysWhy() async {
        routes.refuse("POST", "/api/invite/rsvp", status: 409, detail: "MailMind is read-only.")
        let replies = InviteReplies(link: link, notices: notices)

        await replies.reply(to: DeskFixture.ada, .tentative)

        XCTAssertEqual(replies.said[DeskFixture.ada], .failed("Couldn’t RSVP: MailMind is read-only."))
        XCTAssertEqual(said, "RSVP failed")
    }
}
