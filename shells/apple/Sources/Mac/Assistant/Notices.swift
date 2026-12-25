import Foundation
import Observation
import SwiftUI

/// What an Undo takes back: the name Edit ▸ Undo gives it ("Archive"), and the group the core gathered it under.
struct Undoable: Equatable, Sendable {
    let name: String
    let group: String
}

extension Undoable {
    /// The Undo of what the core did under `group`, as it said; none where nothing can take that back.
    init?(_ name: String, _ group: String?) {
        guard let group else { return nil }
        self.init(name: name, group: group)
    }
}

/// The undo groups the core said have nothing left to take back (`undo-gone`): undone, refused by a mail server after
/// the answer or dropped from the outbox, whichever app saw to it. Each is remembered, as an answer still to be read
/// may name it.
struct UndosGone {
    private var groups: Set<String> = []

    private struct Said: Decodable { let group: String }

    /// The group `event` says has nothing left, if it says so of one.
    mutating func heard(_ event: CoreEvent) -> String? {
        guard event.name == "undo-gone", let group = event.decoded(Said.self)?.group else { return nil }
        groups.insert(group)
        return group
    }

    /// Whether `group` is one of them.
    func names(_ group: String) -> Bool { groups.contains(group) }

    /// `undo`, where it still has something to take back.
    func left(of undo: Undoable?) -> Undoable? {
        undo.flatMap { names($0.group) ? nil : $0 }
    }
}

/// What asking the core to take something back came to.
struct TakenBack: Equatable {
    /// What is said of it.
    let words: String
    /// Whether any of it went back.
    let undone: Bool
    /// Whether it is still there to take back: some of it stayed, or the core couldn't try.
    let stays: Bool
    /// Whether the core said no to it.
    let refused: Bool
}

extension CoreCalls {
    /// Take back what `undo` names, or with none the last thing done. `again` says how a person asks once more for what
    /// stayed. `underWay` is called once the core has been at it a second, as thousands of messages take their server a
    /// while to put back.
    func takeBack(_ undo: Undoable?, again: String,
                  underWay: @escaping @MainActor () -> Void = {}) async -> TakenBack {
        let waiting = Task { @MainActor in
            try? await AppSeams.clock.sleep(for: .seconds(1))
            if !Task.isCancelled { underWay() }
        }
        defer { waiting.cancel() }
        do {
            let done = try await run(.undo(group: undo?.group))
            return TakenBack(words: Words.undone(done, again: again), undone: done.failed == 0 || done.count > 0,
                             stays: done.failed > 0, refused: false)
        } catch {
            let problem = error as? Problem
            return TakenBack(words: Words.notUndone(error), undone: false, stays: problem?.more["empty"] != .bool(true),
                             refused: problem?.isRefusal == true)
        }
    }
}

/// What the window says of what was just done, as the page's toasts say it: "Snoozed", "Muted", "Couldn't
/// RSVP". One at a time, gone after a few seconds, and read out by VoiceOver. One that can be taken back offers Undo
/// for longer, as the page's undo float does.
@MainActor
@Observable
final class DeskNotices {
    struct Notice: Identifiable, Equatable {
        let id = UUID()
        let text: String
        /// What Undo takes back; nil where nothing can be taken back.
        let undo: Undoable?
        /// Said as a refusal or a failure: shown with the alert, never the tick.
        var refused = false
    }

    /// How long a notice stays, and one that offers Undo (`OFFERS_MS` on the page).
    static let shows: Duration = .seconds(4)
    static let offers: Duration = .seconds(8)

    private(set) var shown: Notice?
    @ObservationIgnored private var clearing: Task<Void, Never>?
    /// Where the window says things instead, once it has one place for every notice (the mailbox's): what is said,
    /// what Undo takes back, if it can, and whether it is a refusal.
    @ObservationIgnored var relay: ((_ text: String, _ undo: Undoable?, _ refused: Bool) -> Void)?

    /// Say `text`, offering the Undo of what was done, if there is one; `refused` where it says something was turned
    /// down or failed, which shows the alert.
    func say(_ text: String, undo: Undoable? = nil, refused: Bool = false) {
        if let relay { return relay(text, undo, refused) }
        let notice = Notice(text: text, undo: undo, refused: refused)
        shown = notice
        AccessibilityNotification.Announcement(text).post()
        clearing?.cancel()
        clearing = Task { [weak self] in
            try? await AppSeams.clock.sleep(for: undo != nil ? Self.offers : Self.shows)
            guard !Task.isCancelled, self?.shown?.id == notice.id else { return }
            self?.shown = nil
        }
    }
}
