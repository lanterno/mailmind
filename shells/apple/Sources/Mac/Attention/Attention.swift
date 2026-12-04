import Foundation
import Observation

/// When a snoozed message comes back: one of the server's presets, or a time of a person's own.
enum Snoozing: Hashable, Sendable {
    case preset(API.SnoozePreset)
    case until(Date)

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

/// A whole conversation, as a verb on it names it to the server: its account and thread.
struct Conversation: Hashable, Sendable {
    let account: String
    let thread: String
}

/// The places attention keeps mail in, by the names of their lists (`/api/messages` reads each as a folder): what a
/// verb on a message there does differs, as the page's reader decides by `m.folder`.
enum AttentionStack: String, Hashable, Sendable, CaseIterable {
    case snoozed = "__snoozed__"
    case muted = "__muted__"
    case waiting = "__waiting__"
    case replyLater = "__replylater__"

    /// The stack a list's folder name is, if it is one.
    init?(folder: String?) {
        guard let folder, let stack = Self(rawValue: folder) else { return nil }
        self = stack
    }
}

/// How the server answered a verb that took mail off the place shown at a person's click, before it had: it took it,
/// and whether Undo can bring it back, or it refused, and the mail comes back.
enum ServerSaid: Equatable, Sendable {
    case took(undoable: Bool)
    case refused
}

/// What a person asks of attention for the messages chosen: snooze and its undoing, mute, Reply Later, a follow-up
/// dismissed. Each goes to the route the page sends it to and says how it went in the page's words; what can be taken
/// back offers Undo. The lists are read again after each, as the page's `readAgain` does.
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
    /// the server answered, and a refusal brings the mail back (`Mailbox.leaving`).
    @ObservationIgnored var leaving: @MainActor ([MailCopy]) -> @MainActor (ServerSaid) -> Void = { _ in { _ in } }
    /// The subject of the one message a verb acts on when it isn't the one on screen, for words that say which
    /// (`Mailbox.subjectAway`); nil when it is, or for several.
    @ObservationIgnored var naming: @MainActor ([MailCopy]) -> String? = { _ in nil }
    /// The conversation `copies` stand for, when they are one row of the list that stands for a whole one
    /// (`Mailbox.conversation(of:)`): a snooze names its thread, so every message of it goes. Mute, Reply Later and a
    /// follow-up's dismissal need none: the server takes any message of a thread as the thread.
    @ObservationIgnored var conversation: @MainActor ([MailCopy]) -> Conversation? = { _ in nil }

    init(link: CoreLink, notices: DeskNotices) {
        self.link = link
        self.notices = notices
    }

    /// Snooze `copies` until `when`: one message as one, several as one request naming each, under one undo group.
    func snooze(_ copies: [MailCopy], _ when: Snoozing) async {
        var body = API.SnoozeBody()
        switch when {
        case .preset(let preset): body.preset = preset
        case .until(let date): body.until = .int(Int(date.timeIntervalSince1970.rounded(.up)))
        }
        if let whole = conversation(copies) {
            (body.account, body.threadId) = (whole.account, whole.thread)
        } else if let one = copies.first, copies.count == 1 {
            (body.folder, body.key, body.uid) = (one.folder, one.key, one.uid)
        } else {
            body.copies = copies.map(\.aCopy)
            body.undoGroup = newUndoGroup()
        }
        // Snoozed, it leaves the list until it wakes, and the words say until when, and which (`SnoozeWords`).
        let subject = naming(copies)
        await act(copies, leaves: true,
                  fail: { Self.couldnt(String(localized: "Couldn’t snooze"), $0) }) { routes in
            let snoozed = try await routes.post(API.Post.Snooze.self, body)
            return (SnoozeWords.said(until: snoozed.until, count: copies.count, subject: subject),
                    String(localized: "Snooze"))
        }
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
        let body = if let whole = conversation(copies) {
            API.NamesThreadOrMessages(account: whole.account, threadId: whole.thread)
        } else if copies.count == 1 {
            API.NamesThreadOrMessages(folder: copies[0].folder, key: copies[0].key, uid: copies[0].uid)
        } else {
            API.NamesThreadOrMessages(copies: copies.map(\.aCopy))
        }
        await act(copies, leaves: true, fail: { _ in String(localized: "Couldn’t unsnooze") }) { routes in
            _ = try await routes.post(API.Post.Unsnooze.self, body)
            return (String(localized: "Unsnoozed"), nil)
        }
    }

    /// Mute the thread of each copy. Several go one request each under one undo group, as the page's bulk mute does.
    /// Read only turns every one down, so its no ends the rest unasked and is said as itself. Muted, a thread leaves
    /// the list shown, so the reader moves on as the page's mute does.
    func mute(_ copies: [MailCopy]) async {
        if copies.count == 1 {
            await act(copies, leaves: true,
                      fail: { Self.couldnt(String(localized: "Couldn’t mute"), $0) }) { routes in
                _ = try await routes.post(API.Post.Mute.self, API.MuteBody(folder: copies[0].folder, key: copies[0].key,
                                                                           uid: copies[0].uid))
                return (String(localized: "Muted"), String(localized: "Mute"))
            }
            return
        }
        let group = newUndoGroup()
        await act(copies, leaves: true, fail: { _ in String(localized: "Couldn’t mute") }) { routes in
            var done = 0
            for copy in copies {
                do {
                    _ = try await routes.post(API.Post.Mute.self, API.MuteBody(
                        folder: copy.folder, key: copy.key, uid: copy.uid, undoGroup: group))
                    done += 1
                } catch let refusal as Problem where refusal.isReadOnly {
                    throw refusal
                } catch {}
            }
            // None muted is none taken: they all come back.
            guard done > 0 else { throw NoneTaken() }
            return ("Muted " + countNoun(done, "thread", "threads"), String(localized: "Mute"))
        }
    }

    /// Off the Muted stack, the one place it is offered, so it leaves the list shown.
    func unmute(_ copies: [MailCopy]) async {
        await each(copies, said: String(localized: "Unmuted"), leaves: true,
                   fail: { _ in String(localized: "Couldn’t unmute") }) {
            _ = try await $0.post(API.Post.Unmute.self, API.NamesAThread(folder: $1.folder, key: $1.key, uid: $1.uid))
        }
    }

    /// Reply Later pins the thread in a stack of its own, and doesn't take it off the Inbox as snooze does.
    func replyLater(_ copies: [MailCopy]) async {
        await each(copies, said: String(localized: "Saved to Reply later"),
                   fail: { Self.couldnt(String(localized: "Couldn’t save"), $0) }) {
            _ = try await $0.post(API.Post.Replylater.self,
                                  API.ReplyLaterBody(folder: $1.folder, key: $1.key, on: true, uid: $1.uid))
        }
    }

    /// Done with it: off the Reply Later stack, the one place it is offered, so it leaves the list shown.
    func replyLaterDone(_ copies: [MailCopy]) async {
        await each(copies, said: String(localized: "Done"), leaves: true,
                   fail: { _ in String(localized: "Couldn’t update") }) {
            _ = try await $0.post(API.Post.Replylater.self,
                                  API.ReplyLaterBody(folder: $1.folder, key: $1.key, on: false, uid: $1.uid))
        }
    }

    /// No longer waiting on a reply to it: off the Waiting stack, the one place it is offered, so it leaves the list
    /// shown.
    func dismissFollowup(_ copies: [MailCopy]) async {
        await each(copies, said: String(localized: "Dismissed"), leaves: true,
                   fail: { _ in String(localized: "Couldn’t dismiss") }) {
            _ = try await $0.post(API.Post.FollowupsDismiss.self,
                                  API.NamesAThread(folder: $1.folder, key: $1.key, uid: $1.uid))
        }
    }

    // MARK: Asking

    /// One request for each copy, in turn.
    private func each(_ copies: [MailCopy], said: String, leaves: Bool = false,
                      fail: (String) -> String, _ send: (any RouteCaller, MailCopy) async throws -> Void) async {
        await act(copies, leaves: leaves, fail: fail) { routes in
            for copy in copies {
                try await send(routes, copy)
            }
            return (said, nil)
        }
    }

    /// Ask, then say how it went: the words and what Undo takes back, if it can (Edit ▸ Undo's name for it), or the
    /// failure in the page's words. A verb that `leaves` the place shown takes the mail off it at the click, as File
    /// does, before the server has answered; a refusal brings it back.
    private func act(_ copies: [MailCopy], leaves: Bool = false, fail: (String) -> String,
                     _ call: (any RouteCaller) async throws -> (String, String?)) async {
        guard let routes = link.routes, !copies.isEmpty, !acting else { return }
        acting = true
        defer { acting = false }
        let settle = leaves ? leaving(copies) : nil
        do {
            let (said, undo) = try await call(routes)
            notices.say(said, undo: undo)
            settle?(.took(undoable: undo != nil))
        } catch {
            let why = error is NoneTaken ? fail("") : fail(DeskRefusal.message(error))
            notices.say(ReadOnlyWords.said(error, else: why), refused: true)
            settle?(.refused)
        }
        changed()
    }

    /// Several asked one at a time, and the server took none of them.
    private struct NoneTaken: Error {}

    /// "Couldn't snooze: why", or only "Couldn't snooze" when there are no words for why.
    static func couldnt(_ what: String, _ why: String) -> String {
        why.isEmpty ? what : "\(what): \(why)"
    }
}
