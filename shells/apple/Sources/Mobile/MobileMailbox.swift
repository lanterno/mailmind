import Foundation
import Observation

/// One window of the iPhone and iPad app: the place chosen, what is searched for, the list there, held as the core's
/// view as the Mac holds its lists (`MailListModel`), the message open, and what a person does to a row. Outside
/// `#if os(iOS)`, so the Mac's tests run it with no simulator.
@MainActor
@Observable
final class MobileMailbox {
    /// Where the window is, chosen under Mailboxes.
    var place = Place.allInboxes
    /// What is typed in the search field, searched for in every account whatever the place.
    var query = ""
    /// The list on screen, once the core has been asked for one.
    private(set) var list: MailListModel?
    /// The message open in the reader.
    let selection = Selection()
    /// The steps past the list on an iPhone, where the message open is the one there is.
    var path: [MailCopy] {
        get { selection.copy.map { [$0] } ?? [] }
        set { selection.copy = newValue.last }
    }
    /// What was last done from this window, or refused by a mail server since, at the foot of the list.
    var notice: MobileNotice?
    /// Why something a person asked for didn't happen, in an alert.
    var issue: String?
    @ObservationIgnored private var calls: (any CoreCalls)?
    @ObservationIgnored private var undosGone = UndosGone()

    /// The place whose list is wanted: a search while something is typed, else the one chosen.
    var wanted: Place {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return term.isEmpty ? place : .search(Search(q: term))
    }

    /// The list wanted, as the core names it: a row a message, but in Muted, Waiting and Reply later, whose rows are
    /// conversations. What a person does to a row is done to the message it shows, as the page's is without grouping.
    private var named: MailList? { Lists.held(wanted, grouped: false, scope: .all, tab: nil) }

    /// Whether the list on screen is still the one before the one wanted, which the core hasn't been asked for yet: a
    /// search is being typed.
    var isBehind: Bool { named.map { $0 != list?.list } ?? false }

    /// Show the list wanted, asked of `calls`, and let go of the one before. One already on screen stays as it is, as
    /// each change to mail is heard.
    func show(_ calls: any CoreCalls) {
        self.calls = calls
        guard isBehind, let named else { return }
        list?.close()
        let held = MailListModel(named, calls: calls, selection: selection)
        list = held
        held.start()
    }

    /// Go to `place`, chosen under Mailboxes: what was searched for and the message open are left.
    func go(to place: Place) {
        self.place = place
        query = ""
        selection.copy = nil
    }

    /// The accounts are now `accounts`: a place or a message of one that is gone gives way.
    func keep(to accounts: [String]) {
        if let account = place.account, !accounts.contains(account) { place = .allInboxes }
        if let open = selection.copy, !accounts.contains(open.account) { selection.copy = nil }
    }

    /// What `event` says: that the list may have changed, that a mail server refused a change answered before, whose
    /// message the list then brings back, and that nothing is left for the notice's Undo. A stream opened again begins
    /// with its `hello`, and tells nothing of what changed while there was none.
    func heard(_ event: CoreEvent) {
        if let refused = MobileNotice.heard(event) { notice = refused }
        if let group = undosGone.heard(event), notice?.undo?.group == group { notice?.undo = nil }
        if event.name == "hello" { list?.refresh() } else { list?.heard(event) }
    }

    /// When a row's mail came, as the list says it: by the clock and the calendar where its rows are in order of their
    /// dates alone; else in the core's words, which say when a snoozed message wakes and what a waiting one waits for.
    func when(_ row: MessageRow) -> String {
        switch list?.list {
        case .folder?, .inboxes?: row.date == 0 ? row.when : RowDate.text(row.date)
        default: row.when
        }
    }

    /// Whether those words say why each row is in the list, not when it came: they are longer than a date, and take a
    /// line of their own.
    var saysWhy: Bool {
        switch list?.list {
        case .snoozed?, .waiting?, .replyLater?: true
        default: false
        }
    }

    // MARK: What a person does to a row

    /// File `row`: it leaves the list, and the reader beside it, at the tap, before the core has answered, as the
    /// Mac's File does. A no brings both back, and says why.
    func file(_ verb: FilingVerb, _ row: MessageRow) async {
        let words = Words.filing(verb), command = Command.file(verb: verb, rows: [MailCopy(row).alone])
        await sayingWhy { try await takeAway(row, command, done: words.done, undo: words.undo) }
    }

    /// Move `row` to `folder`, as filing it does. A no is thrown to the sheet that asked, which stays to say it.
    func move(_ row: MessageRow, to folder: String) async throws {
        try await takeAway(row, .move(to: folder, rows: [MailCopy(row).alone]), done: "Moved", to: folder,
                           undo: String(localized: "Move"))
    }

    private func takeAway(_ row: MessageRow, _ command: Command, done: String, to folder: String? = nil,
                          undo: String) async throws {
        guard let calls else { return }
        let copy = MailCopy(row), list = list, wasOpen = selection.copy == copy
        notice = nil
        list?.leave([copy])
        if wasOpen { selection.copy = nil }
        defer { list?.stay([copy]) }
        do {
            let took = try await calls.run(command)
            notice = MobileNotice(Words.filed(done, took, to: folder),
                                  subject: row.subject.isEmpty ? String(localized: "No subject") : row.subject,
                                  undo: undosGone.left(of: Undoable(undo, took.undoGroup)))
        } catch {
            // Back where it was, unless another message was opened meanwhile.
            if wasOpen, selection.copy == nil { selection.copy = copy }
            throw error
        }
    }

    /// Mark `row` read or unread, or star it or not.
    func flag(_ row: MessageRow, _ flag: MailFlag, on: Bool) async {
        guard let calls else { return }
        await sayingWhy { _ = try await calls.run(.flag(flag: flag, on: on, rows: [MailCopy(row).alone])) }
        list?.refresh()
    }

    /// Take back what `offered` says was done. What a mail server kept from going back stays to be asked for again.
    func undo(_ offered: MobileNotice) async {
        guard let calls, let undo = offered.undo, notice == offered else { return }
        notice = nil
        let answer = await calls.takeBack(undo, again: "try Undo again", underWay: { [weak self] in
            if let self, self.notice == nil { self.notice = MobileNotice(Words.undoing, underWay: true) }
        })
        let said = MobileNotice(answer.words, undo: answer.stays ? undo : nil, refused: answer.stays || answer.refused)
        if notice?.undo != nil {
            // Something was filed meanwhile, whose own Undo stands.
            if said.refused { issue = said.text }
        } else if notice?.refused != true {
            notice = said
        } else if answer.stays {
            // A mail server refused another change meanwhile, which nothing else says, as nothing but the notice asks
            // for this Undo again.
            (issue, notice) = (notice?.text, said)
        }
        list?.refresh()
    }

    /// The message open was read for its moment (`MarksOpened.dwell`): marked read where it is unread and opening mail
    /// marks it.
    func markOpenedRead(_ copy: MailCopy) async {
        guard let calls else { return }
        var row = list.flatMap { list in list.position(of: copy).flatMap { list.row(at: $0) } }
        if row == nil {
            row = await Lists.row(calls, account: copy.account, folder: copy.folder, uid: copy.uid, key: copy.key)
        }
        guard row?.unread == true, let digest = try? await calls.get(API.Get.Digest.self), !Task.isCancelled
        else { return }
        await MarksOpened.mark(copy, calls: calls, profile: digest.profile)
        list?.refresh()
    }

    /// Do `work`, and say why not in the alert where the core said no.
    private func sayingWhy(_ work: () async throws -> Void) async {
        do { try await work() } catch { issue = said(error) }
    }
}

extension MailListModel {
    /// How many rows either side of one just come on screen may be there with it, on the tallest iPad.
    private static let around = 24

    /// The row at `position` came on screen, as SwiftUI's list says of each: the view is asked for the rows around it
    /// that the window lacks. SwiftUI tells less surely of the rows that go, so nothing is made of those.
    func appeared(_ position: Int) {
        guard position < total else { return }
        setVisible(max(0, position - Self.around)..<min(total, position + Self.around + 1))
    }
}
