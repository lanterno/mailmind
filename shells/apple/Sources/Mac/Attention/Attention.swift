import Foundation
import Observation

/// When a snoozed message comes back: one of the server's presets, or a time of a person's own.
enum Snoozing: Hashable, Sendable {
    case preset(API.SnoozePreset)
    case until(Date)

    /// When, as the core is asked: a time in whole seconds, never before the moment chosen.
    var asked: SnoozeWhen {
        switch self {
        case .preset(.laterToday): .preset(.laterToday)
        case .preset(.tomorrow): .preset(.tomorrow)
        case .preset(.weekend): .preset(.weekend)
        case .preset(.nextWeek): .preset(.nextWeek)
        case .until(let date): .until(.seconds(Int64(date.timeIntervalSince1970.rounded(.up))))
        }
    }

    /// The page's words for each preset at `now`, in the menu's order, with the digit that picks it there: all in the
    /// page's sentence case (`SnoozeMenu.tsx`), so no preset reads as a title beside another that doesn't. Later today
    /// says what it does once it snoozes to the next morning.
    static func words(_ preset: API.SnoozePreset, at now: Date = AppSeams.clock.now,
                      calendar: Calendar = .current) -> String
    {
        switch preset {
        case .laterToday: laterTodayIsTomorrow(at: now, calendar: calendar) ? String(localized: "Tomorrow morning")
            : String(localized: "Later today")
        case .tomorrow: String(localized: "Tomorrow 8am")
        case .weekend: String(localized: "This weekend")
        case .nextWeek: String(localized: "Next week")
        }
    }

    /// Whether Later today snoozes to the next morning: three hours on runs past midnight, from 21:00, and the server
    /// snoozes to 8 the next morning instead, as no one wants waking at two (`mm-attention`'s `snoozing`).
    static func laterTodayIsTomorrow(at now: Date, calendar: Calendar = .current) -> Bool {
        !calendar.isDate(now.addingTimeInterval(3 * 3600), inSameDayAs: now)
    }

    /// When a preset wakes (`until`, seconds, as the server works it out), short and on this Mac's clock, as the
    /// chooser says it under each, in the page's words (`presets.ts`' `wakeWords`): "Today, 3:00 PM", "Tomorrow,
    /// 8:00 AM", a day of the coming week ("Sat, 8:00 AM"), and past that its date too ("Mon, Nov 9, 8:00 AM"), so a
    /// week on from today isn't taken for today.
    static func wakeWords(_ until: Int, now: Date = AppSeams.clock.now, calendar: Calendar = .current,
                          locale: Locale = .current) -> String
    {
        let date = Date(timeIntervalSince1970: TimeInterval(until))
        let style = Date.FormatStyle(locale: locale, calendar: calendar, timeZone: calendar.timeZone)
        let time = date.formatted(Date.FormatStyle(date: .omitted, time: .shortened, locale: locale, calendar: calendar,
                                                   timeZone: calendar.timeZone))
        let days = calendar.dateComponents([.day], from: calendar.startOfDay(for: now),
                                           to: calendar.startOfDay(for: date)).day ?? 0
        switch days {
        case 0: return String(localized: "Today, \(time)")
        case 1: return String(localized: "Tomorrow, \(time)")
        case 2..<7: return "\(date.formatted(style.weekday(.abbreviated))), \(time)"
        default: return "\(date.formatted(style.weekday(.abbreviated).month(.abbreviated).day())), \(time)"
        }
    }
}

/// How mail is put aside for later or for good, which a list may leave out (`LeftOut`).
enum PutAside: Equatable, Sendable {
    case snoozed, muted
}

extension LeftOut {
    func includes(_ aside: PutAside) -> Bool {
        switch aside {
        case .snoozed: snoozed
        case .muted: muted
        }
    }
}

/// How the server answered a verb that took mail off the place shown at a person's click, before it had: it took it,
/// under the group an Undo takes back where one can, or it refused, and the mail comes back.
enum ServerSaid: Equatable, Sendable {
    case took(undoGroup: String?)
    case refused
}

/// What a person asks of attention for the messages chosen: snooze and its undoing, mute, Reply Later, a follow-up
/// dismissed. Each is one of the core's commands, however many it is about, and says how it went in the page's words;
/// what can be taken back offers Undo. The lists are read again after each, as the page's `readAgain` does.
@MainActor
@Observable
final class AttentionModel {
    /// The verb running, so a second press waits for the first.
    private(set) var acting = false
    /// The messages a time of a person's own is being asked for, while the window's dialog asks it
    /// (`SnoozeTimeDialog`).
    var choosingTime: [MailCopy]?
    @ObservationIgnored let link: CoreLink
    @ObservationIgnored let notices: DeskNotices
    @ObservationIgnored var changed: () -> Void = {}
    /// A verb that takes mail off the place the window shows (a snooze, a mute, Reply Later's Done) takes it off at
    /// the click, before the server is asked, and the reader moves on as File's does; what it hands back is told how
    /// the server answered, and a refusal brings the mail back (`Mailbox.leaving`, which is told what is put aside).
    @ObservationIgnored var leaving: @MainActor ([MailCopy], PutAside?) -> @MainActor (ServerSaid) -> Void = { _, _ in
        { _ in }
    }
    /// The subject of the one message a verb acts on when it isn't the one on screen, for words that say which
    /// (`Mailbox.subjectAway`); nil when it is, or for several.
    @ObservationIgnored var naming: @MainActor ([MailCopy]) -> String? = { _ in nil }
    /// What a verb asked of `copies` is about, and how a command names each: by its row, which may stand for its whole
    /// conversation, so every message of it goes, and where they are the rows marked every one of those
    /// (`Mailbox.about`); as its message alone where there is no list.
    @ObservationIgnored var about: @MainActor ([MailCopy]) async -> (copies: [MailCopy], names: [RowName]) = {
        ($0, $0.map(\.alone))
    }

    init(link: CoreLink, notices: DeskNotices) {
        self.link = link
        self.notices = notices
    }

    /// Snooze `copies` until `when`. Snoozed, they leave the list until they wake, where it holds nothing snoozed, and
    /// the words say until when, and which (`SnoozeWords`).
    func snooze(_ copies: [MailCopy], _ when: Snoozing) async {
        let subject = naming(copies)
        await act(copies, leaves: true, aside: .snoozed, undo: String(localized: "Snooze"),
                  { .snooze(rows: $0, when: when.asked) }) {
            SnoozeWords.said(until: Int($0.until ?? 0), count: $1 - Int($0.rowsFailed), subject: subject)
        } fail: { Self.couldnt(String(localized: "Couldn’t snooze"), $0) }
    }

    /// When each preset would wake if chosen now, as the server works it out (`/api/snooze/presets`), asked each time
    /// the chooser opens since Later today moves on; none where it didn't answer, and the chooser says only the
    /// presets' names.
    func wakes() async -> [API.SnoozePreset: Int] {
        guard let routes = link.routes,
              let answer = try? await routes.get(API.Get.SnoozePresets.self, [:]) else { return [:] }
        return Dictionary(answer.presets.map { ($0.preset, $0.until) }, uniquingKeysWith: { first, _ in first })
    }

    /// Brought back now: off the Snoozed stack, the one place it is offered, so it leaves the list shown.
    func unsnooze(_ copies: [MailCopy]) async {
        await act(copies, leaves: true, { .unsnooze(rows: $0) }) { _, _ in String(localized: "Unsnoozed") }
            fail: { _ in String(localized: "Couldn’t unsnooze") }
    }

    /// Mute the conversation each copy is in. Muted, it leaves the list shown, where that holds nothing muted, and the
    /// reader moves on as the page's does.
    func mute(_ copies: [MailCopy]) async {
        await act(copies, leaves: true, aside: .muted, undo: String(localized: "Mute"), { .mute(rows: $0) }) {
            $1 == 1 ? String(localized: "Muted") : "Muted " + countNoun(Int($0.count), "thread", "threads")
        } fail: { Self.couldnt(String(localized: "Couldn’t mute"), $0) }
    }

    /// Off the Muted stack, the one place it is offered, so it leaves the list shown.
    func unmute(_ copies: [MailCopy]) async {
        await act(copies, leaves: true, { .unmute(rows: $0) }) { _, _ in String(localized: "Unmuted") }
            fail: { _ in String(localized: "Couldn’t unmute") }
    }

    /// Reply Later pins the conversation in a stack of its own, and doesn't take it off the Inbox as snooze does.
    func replyLater(_ copies: [MailCopy]) async {
        await act(copies, { .replyLater(on: true, rows: $0) }) { _, _ in String(localized: "Saved to Reply later") }
            fail: { Self.couldnt(String(localized: "Couldn’t save"), $0) }
    }

    /// Done with it: off the Reply Later stack, the one place it is offered, so it leaves the list shown.
    func replyLaterDone(_ copies: [MailCopy]) async {
        await act(copies, leaves: true, { .replyLater(on: false, rows: $0) }) { _, _ in String(localized: "Done") }
            fail: { _ in String(localized: "Couldn’t update") }
    }

    /// No longer waiting on a reply to it: off the Waiting stack, the one place it is offered, so it leaves the list
    /// shown.
    func dismissFollowup(_ copies: [MailCopy]) async {
        await act(copies, leaves: true, { .dismissFollowUp(rows: $0) }) { _, _ in String(localized: "Dismissed") }
            fail: { _ in String(localized: "Couldn’t dismiss") }
    }

    /// Ask the core for the command made of the names of what `copies` are (`about`), then say how it went: what it
    /// did, to how many, and how many had gone, with the Undo Edit ▸ Undo calls `undo` where it can be taken back, or
    /// the failure in the page's words. A verb that `leaves` the place shown takes the mail off it at the click, as
    /// File does, before the core has answered; a refusal brings it back. Mail put `aside` leaves only where the list
    /// leaves it out.
    private func act(_ copies: [MailCopy], leaves: Bool = false, aside: PutAside? = nil, undo: String = "",
                     _ command: ([RowName]) -> Command, said: (CommandDone, Int) -> String,
                     fail: (String) -> String) async {
        guard let routes = link.routes, !copies.isEmpty, !acting else { return }
        acting = true
        defer { acting = false }
        let (copies, names) = await about(copies)
        let settle = leaves ? leaving(copies, aside) : nil
        do {
            let done = try await routes.run(command(names))
            notices.say(said(done, copies.count) + Words.gone(done), undo: Undoable(undo, done.undoGroup))
            settle?(.took(undoGroup: done.undoGroup))
        } catch {
            notices.say(ReadOnlyWords.said(error, else: fail(DeskRefusal.message(error))), refused: true)
            settle?(.refused)
        }
        changed()
    }

    /// "Couldn't snooze: why", or only "Couldn't snooze" when there are no words for why.
    static func couldnt(_ what: String, _ why: String) -> String {
        why.isEmpty ? what : "\(what): \(why)"
    }
}
