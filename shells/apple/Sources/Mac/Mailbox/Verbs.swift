#if os(macOS)
import Foundation

/// What a person can do to mail from the list, the pane's bar, the menus and the keys, as the page's
/// features/mailbox/actions.ts does it: each verb is one of the core's commands, whatever it is about (a message, a
/// conversation, or every row marked), told in the page's words, a refusal with the core's reason, and an Undo offered
/// where the core says one is possible.
extension Mailbox {
    // MARK: Filing

    /// Archive, delete or mark junk what is chosen, else what is open.
    func file(_ verb: FilingVerb, rows given: [MessageRow]? = nil) {
        Task { await fileNow(verb, rows: given) }
    }

    /// The pane's bar and the reader's own buttons: archive, delete or mark junk the message in the pane, never the
    /// rows marked beside it (`fileOpen`).
    func fileOpen(_ verb: FilingVerb) {
        Task { await fileNow(verb, rows: await paneTargets(standing: false)) }
    }

    /// The pane's bar's Restore and Move to Inbox: the message in the pane back in its account's Inbox.
    func restoreOpen() {
        Task { restore(await paneTargets()) }
    }

    /// Whether the core took them. The core takes only the message for junk, never its conversation.
    @discardableResult
    func fileNow(_ verb: FilingVerb, rows given: [MessageRow]? = nil) async -> Bool {
        let words = Words.filing(verb)
        return await asking(given) { rows in
            await takeAway(rows, .file(verb: verb, rows: rows.map(name)), done: words.done, undo: words.undo) {
                ("Couldn’t \(words.act)", ($0 as? Problem)?.detail)
            }
        }
    }

    /// Do `verb` to the rows `given`, else to what is chosen or open, once marks still being read are. It is asked from
    /// here on, so an Undo pressed meanwhile is about it and nothing before. Whether the core took them.
    private func asking(_ given: [MessageRow]?, _ verb: ([MessageRow]) async -> Bool) async -> Bool {
        verbAsked()
        let rows = if let given { given } else { await targets(standing: false) }
        let took = await verb(rows)
        verbAnswered(refused: !took)
        return took
    }

    // MARK: Moving

    /// Ask where to move what is chosen, else what is open: only one account's mail moves at once (`askMove`).
    func askMove() {
        Task {
            let rows = await targets(standing: false)
            guard let first = rows.first else { return saysNothingChosen() }
            guard areOfOneAccount(rows) else { return }
            let from = Set(rows.map(\.folder))
            moving = MoveAsk(account: first.account, from: from.count == 1 ? first.folder : nil)
        }
    }

    /// Whether `rows` are all in one account, as what moves stays in its account; said where they aren't.
    private func areOfOneAccount(_ rows: [MessageRow]) -> Bool {
        guard Set(rows.map(\.account)).count > 1 else { return true }
        say(String(localized: "Those are in different accounts — mark one account’s mail to move it"), refused: true)
        return false
    }

    /// The folders a move may go to: the account's own that take filing, but the one the rows are in.
    func destinations(_ ask: MoveAsk) -> [API.RailFolder] {
        folders(of: ask.account).filter { $0.takesFiling && $0.name != ask.from }
    }

    /// Move what is chosen, else what is open, to `folder` of its account (`moveRow`, `moveMarked`).
    func move(to folder: API.RailFolder) {
        let rows = moving?.rows
        moving = nil
        Task { await moveNow(to: folder.name, label: Words.role(folder), rows: rows) }
    }

    /// Whether the rows being dragged can drop on `folder` of `account`: a folder that takes filing, and rows all of
    /// that account, as a move stays in its account.
    func takesDrop(_ folder: API.RailFolder, of account: String) -> Bool {
        folder.takesFiling && !dragging.isEmpty && dragging.allSatisfy { $0.account == account }
    }

    /// The rows dragged from the list dropped on one of an account's folders: moved there, as Move To moves them.
    /// Whether the folder took them.
    func drop(on folder: API.RailFolder, of account: String) -> Bool {
        guard takesDrop(folder, of: account) else { return false }
        let rows = given(dragging)
        dragging = []
        Task { await moveNow(to: folder.name, label: Words.role(folder), rows: rows) }
        return true
    }

    /// Move `given`, else what is chosen or open, to `folder`; whether the core took them.
    @discardableResult
    func moveNow(to folder: String, label: String, rows given: [MessageRow]? = nil) async -> Bool {
        await asking(given) { chosen in
            guard areOfOneAccount(chosen) else { return false }
            let rows = chosen.filter { $0.folder != folder }
            guard chosen.isEmpty || !rows.isEmpty else {
                say(String(localized: "Already in \(label)"), refused: true)
                return false
            }
            return await takeAway(rows, .move(to: folder, rows: rows.map(name)), done: "Moved", to: label,
                                  undo: String(localized: "Move")) { error in
                ("Couldn’t move" + ((error as? Problem).map { ": \($0.description)" } ?? ""), nil)
            }
        }
    }

    /// `rows` leave the window at once and the reader moves on (`depart`), then the core is asked for the `command`
    /// that takes them away, and nothing here waits for it: said as `done`, or in the words `couldnt` has for a
    /// refusal. Whether the core took any of them; a no puts them back (`comeBack`).
    private func takeAway(_ rows: [MessageRow], _ command: Command, done: String, to label: String? = nil, undo: String,
                          couldnt: (any Error) -> (text: String, detail: String?)) async -> Bool {
        guard let calls else { return false }
        guard !rows.isEmpty else {
            saysNothingChosen()
            return false
        }
        let gone = depart(rows)
        defer { readAgain() }
        do {
            let took = try await calls.run(command)
            say(rows.count > 1 ? Words.rows(done, rows.count, took, to: label) : Words.filed(done, took, to: label),
                undo: Undoable(undo, took.undoGroup))
            went(gone, undoGroup: took.undoGroup)
            return true
        } catch {
            let (text, detail) = couldnt(error)
            sayRefused(error, else: text, detail: detail)
            comeBack(gone)
            return false
        }
    }

    // MARK: Read, unread and starred

    /// Mark what is chosen read or unread, else toggle the open row's (`seenRow`, `bulk`).
    func setSeen(_ seen: Bool? = nil, rows given: [MessageRow]? = nil) {
        Task { await setSeenNow(seen, rows: given) }
    }

    func setSeenNow(_ wanted: Bool?, rows given: [MessageRow]? = nil) async {
        let rows = if let given { given } else { await targets() }
        let seen = wanted ?? (rows.count > 1 || rows.first?.unread == true)
        await mark(rows, .seen, on: seen,
                   said: seen ? String(localized: "Marked read") : String(localized: "Marked unread"),
                   couldnt: String(localized: "Couldn’t update"))
    }

    /// Star what is chosen, else star or unstar the open row (`star`, `bulk`); `on` when the words pressed said which.
    func star(on: Bool? = nil, rows given: [MessageRow]? = nil) {
        Task { await starNow(on: on, rows: given) }
    }

    func starNow(on wanted: Bool? = nil, rows given: [MessageRow]? = nil) async {
        let rows = if let given { given } else { await targets() }
        let on = wanted ?? (rows.count > 1 || rows.first?.flagged == false)
        await mark(rows, .flagged, on: on, said: on ? String(localized: "Starred") : String(localized: "Unstarred"),
                   couldnt: String(localized: "Couldn’t star"))
    }

    /// A mark on `rows`, said as `said` for one of them. A conversation's row reads as read when none of it is unread,
    /// and as starred when any of it is: the core marks what makes it so.
    private func mark(_ rows: [MessageRow], _ flag: MailFlag, on: Bool, said: String, couldnt: String) async {
        guard let calls else { return }
        guard !rows.isEmpty else { return saysNothingChosen() }
        do {
            let marked = try await calls.run(.flag(flag: flag, on: on, rows: rows.map(name)))
            say(rows.count > 1 ? Words.rows("Updated", rows.count, marked) : said)
        } catch {
            sayRefused(error, else: couldnt, detail: (error as? Problem)?.detail)
        }
        readAgain()
    }

    // MARK: Undo

    /// Undo what the toast offers, or with none standing the last thing done in the mail window in front, else the
    /// last thing done, whichever of a person's apps did it (`undo`): through Edit ▸ Undo where that window holds it
    /// there next, so the two stay one. What is still being answered is taken back once it has been, and nothing before
    /// it where it was refused.
    func undo() {
        if isAnswering {
            Task { if await !allAnswered() { undo() } }
            return
        }
        let standing = toast?.undo
        if let undoManager, undoManager.canUndo, let here = offeredHere, undoManager.undoActionName == here.name,
           standing == nil || standing == here {
            undoManager.undo()
        } else {
            Task { await undoNow(standing) }
        }
    }

    /// What `undo` would take back of what is offered, for a menu to name; nil with nothing offered.
    var undoes: Undoable? { toast?.undo ?? offeredHere }

    /// The last thing done in the mail window in front that is still offered there.
    private var offeredHere: Undoable? {
        guard let undoManager else { return nil }
        return offered.last { $0.manager === undoManager }?.undo
    }

    /// What `undo` names taken back, or with none the last thing done, said as the page says it. What it brings back
    /// that the pane had open before the action moved it on opens again (`reopen`). What stays to be tried again is
    /// offered again, so ⌘Z asks for that once more rather than take back what was done before it. Something done since
    /// is the last thing done: its own Undo stays, and the pane where it moved on to.
    func undoNow(_ undo: Undoable? = nil) async {
        guard let calls else { return }
        dismissToast()
        // Another window's Edit ▸ Undo may hold one that isn't the last thing done.
        let back = undo == nil || undo?.group == reopens?.group ? reopens : nil, before = offers
        if back != nil { reopens = nil }
        let answer = await calls.takeBack(undo, again: "press ⌘Z to try again",
                                          underWay: { [weak self] in self?.sayUnderWay(Words.undoing) })
        let isLast = offers == before
        // What was said meanwhile stands: a mail server's refusal, as nothing else says why its message is back, and an
        // Undo of what was done since.
        let stands = toast?.givenBack == true || (toast?.undo != nil && answer.undone)
        if answer.stays || !stands {
            say(answer.words, undo: answer.stays && isLast ? undo : nil, refused: answer.refused)
        }
        readAgain()
        if answer.undone { afterUndo?() }
        guard isLast, let back else { return }
        if answer.undone {
            if let message = back.message { reopen(message) }
            if let window = back.window { reopenWindow(window) }
        } else if answer.stays {
            // Nothing of it went back, so nor has what it opens again.
            reopens = back
        }
    }

    /// Open again, in a window of its own, the message whose window closed as the undone verb sent it away: as it is
    /// back, found by its key in the folder it left, since a move's Undo gives the copy a new uid.
    private func reopenWindow(_ copy: MailCopy) {
        guard let opens = opensWindow else { return }
        Task { [weak self] in
            guard let calls = self?.calls else { return }
            var row = await Lists.row(calls, account: copy.account, folder: copy.folder, uid: copy.uid, key: copy.key)
            if row == nil {
                row = await Lists.row(calls, account: copy.account, folder: copy.folder, uid: nil, key: copy.key)
            }
            opens(row.map(MailCopy.init) ?? copy)
        }
    }

    /// Open again the message an undone verb moved the pane on from, as it is back: once the list or the lane has been
    /// read again, chosen in its row there as a click chooses it, else opened from outside them, as `open` opens one.
    /// A move's Undo gives the copy a new uid, so it is found by its key in the folder it left. A message opened or a
    /// row chosen since the Undo stays.
    private func reopen(_ copy: MailCopy) {
        guard let app else { return }
        let (turn, was) = (app.openings, app.selection.copy)
        let still: @MainActor () -> Bool = { [weak app] in app?.openings == turn && app?.selection.copy == was }
        let go: @MainActor () -> Void = { [weak self] in
            guard let self, let app = self.app, still() else { return }
            if let row = self.returned(copy) {
                // Rows still marked keep their marks: it opens beside them, as the pane's verb moved on beside them.
                if app.place == app.listed {
                    if self.marking { self.openBeside(row) } else { self.chose([row]) }
                } else {
                    self.open(MailCopy(row))
                }
                return
            }
            Task { [weak self] in
                guard let calls = self?.calls else { return }
                var row = await Lists.row(calls, account: copy.account, folder: copy.folder, uid: copy.uid,
                                          key: copy.key)
                if row == nil {
                    row = await Lists.row(calls, account: copy.account, folder: copy.folder, uid: nil, key: copy.key)
                }
                guard still() else { return }
                self?.open(row.map(MailCopy.init) ?? copy)
            }
        }
        if let list = app.list {
            let before = list.onceRead
            list.onceRead = { before?(); go() }
        } else if let lane {
            let before = lane.onceLoaded
            lane.onceLoaded = { before?(); go() }
        } else {
            go()
        }
    }

    /// The row the window holds for `copy` back from an Undo: the same copy, else the copy its key has now in the
    /// folder it left.
    private func returned(_ copy: MailCopy) -> MessageRow? {
        if let held = heldRow(of: copy) { return held }
        let back: (MessageRow) -> Bool = {
            $0.account == copy.account && $0.folder == copy.folder && $0.key == copy.key
        }
        if let list = app?.list, let at = list.position(where: back) { return list.row(at: at) }
        return lane?.hits.first(where: back)
    }

    // MARK: Leaving at once

    /// `rows` leave the window now, at a person's click, before the server has answered: off the list and the lane,
    /// their own windows closed, and the reader on to what comes next. What is kept says how to settle it once the
    /// server answers: `went` when it took them, `comeBack` when it didn't.
    func depart(_ rows: [MessageRow]) -> Departure {
        depart(rows.map(MailCopy.init))
    }

    func depart(_ asked: [MailCopy]) -> Departure {
        let copies = asked.map(goesBy)
        let leaving = Set(copies)
        // The windows of their own may show the conversation by a message it went by before.
        let shown = leaving.union(asked).union(messagesBefore(leaving))
        let after = nextOpen(leaving: leaving)
        let gone = Departure(copies: copies, left: after == nil ? nil : app?.selection.copy, to: after.flatMap { $0 },
                             windows: windowsShowing(shown), list: app?.list, lane: lane)
        verbAsked()
        gone.list?.leave(leaving)
        gone.lane?.leave(leaving)
        moveOn(after, leaving: copies, shown: shown)
        return gone
    }

    /// The server took what left, and said it can be taken back under `undoGroup`: that Undo opens again what closed.
    /// The list read again after this is the server's own, and so is the gate that showed one of them.
    func went(_ gone: Departure, undoGroup: String?) {
        verbAnswered(refused: false)
        settle(gone)
        taken?(gone.copies)
        guard let undoGroup, !undosGone.names(undoGroup) else { return }
        reopens = Reopening(group: undoGroup, message: gone.left, window: gone.windows.last)
    }

    /// The server took none of what left: the list read again after this brings the rows back, the pane opens the
    /// message it had moved on from, unless a person has gone elsewhere since, and the windows that closed open again.
    func comeBack(_ gone: Departure) {
        verbAnswered(refused: true)
        settle(gone)
        if let left = gone.left, app?.selection.copy == gone.to { reopen(left) }
        gone.windows.forEach(reopenWindow)
    }

    private func settle(_ gone: Departure) {
        let copies = Set(gone.copies)
        gone.list?.stay(copies)
        gone.lane?.stay(copies)
    }

    /// Where the reader goes once `rows` leave, when what is open is among them (`afterLeaving`): on to the next row,
    /// or the one before, in the list the window is at or the lane; and a message opened from outside them (the brief,
    /// an answer, the gate, the Document Hub) closes, so the place it was opened from shows again. Nil when what is
    /// open stays; .some(nil) when nothing is left to open.
    func nextOpen(leaving rows: [MessageRow]) -> MailCopy?? {
        nextOpen(leaving: Set(rows.map(MailCopy.init)))
    }

    func nextOpen(leaving: Set<MailCopy>) -> MailCopy?? {
        guard let open = app?.selection.copy else { return nil }
        // A message read alone leaves with its row too, where that was marked and mail has made it a conversation's.
        let row = rowGoesBy(open)
        guard leaving.contains(open) || leaving.contains(row) else { return nil }
        if let app, app.place == app.listed, let list = app.list, let at = list.position(of: row) {
            return Self.next(after: at, leaving: leaving, list.row(at:))
        }
        if let hits = lane?.hits, let at = hits.firstIndex(where: { MailCopy($0) == open }) {
            return Self.next(after: at, leaving: leaving) { hits.indices.contains($0) ? hits[$0] : nil }
        }
        return .some(nil)
    }

    /// The first row after `at` that isn't leaving, else the first before it, else none.
    private static func next(after at: Int, leaving: Set<MailCopy>,
                             _ row: (Int) -> MessageRow?) -> MailCopy?? {
        var position = at + 1
        while let next = row(position) {
            if !leaving.contains(MailCopy(next)) { return .some(MailCopy(next)) }
            position += 1
        }
        position = at - 1
        while position >= 0, let before = row(position) {
            if !leaving.contains(MailCopy(before)) { return .some(MailCopy(before)) }
            position -= 1
        }
        return .some(nil)
    }

    /// The subject of the one message another area's verb acted on, when it isn't the message on screen (a row's
    /// clock, the brief's card), so its words can say which. Nil for the message open, for several, or for one the
    /// window doesn't hold.
    func subjectAway(_ copies: [MailCopy]) -> String? {
        guard copies.count == 1, let copy = copies.first.map(goesBy), copy != app?.selection.copy,
              let subject = heldRow(of: copy)?.subject, !subject.isEmpty else { return nil }
        return subject
    }

    /// `copies` leave the place shown at another area's verb (a snooze, a mute, Reply Later's Done), at the click and
    /// before the server is asked, as File's leave (`depart`): off the list and the lane, and the reader on to what
    /// comes next. What it hands back settles it once the server answers: kept gone when it took them, back when it
    /// refused (`comeBack`). Mail put `aside` stays where the list shown has it and goes on holding it, as a search
    /// does what is muted: its row stays, and the reader.
    func leaving(_ copies: [MailCopy], _ aside: PutAside? = nil) -> @MainActor (ServerSaid) -> Void {
        if let aside, let leavesOut = app?.list?.leavesOut ?? lane?.leavesOut, !leavesOut.includes(aside),
           lists(Set(copies.map(goesBy))) {
            verbAsked()
            return { [weak self] said in self?.verbAnswered(refused: said == .refused) }
        }
        let gone = depart(copies)
        return { [weak self] said in
            switch said {
            case .took(let undoGroup): self?.went(gone, undoGroup: undoGroup)
            case .refused: self?.comeBack(gone)
            }
        }
    }

    /// Whether the list or the lane shown holds one of `copies`.
    private func lists(_ copies: Set<MailCopy>) -> Bool {
        app?.list?.positions(of: copies).isEmpty == false || lane?.hits.contains { copies.contains(MailCopy($0)) } == true
    }

    /// Open what comes next, chosen as a click on its row chooses it, or close the message. With the message open
    /// staying, the rows that left lose their marks.
    private func moveOn(_ after: MailCopy??, leaving: [MailCopy], shown: Set<MailCopy>) {
        sentAway(leaving, shown: shown)
        guard let after else { return unmark(Set(leaving)) }
        // The message in the pane left on its own (the pane's bar) while other rows stay marked: they keep their
        // marks, and what comes next opens beside them.
        let gone = Set(leaving)
        let staying = marking ? chosenRows.filter { !gone.contains(MailCopy($0)) } : []
        if !staying.isEmpty {
            chosenRows = staying
            markedAlone = true
            if let next = after.flatMap(heldRow(of:)) { openBeside(next) } else { app?.open(nil) }
            return
        }
        chose(after.flatMap(heldRow(of:)).map { [$0] } ?? [])
    }

    /// Rows that left the list keep no mark: the others stay marked, and with none left the row open is chosen alone.
    private func unmark(_ leaving: Set<MailCopy>) {
        let left = chosenRows.filter { !leaving.contains(MailCopy($0)) }
        guard marking, left.count != chosenRows.count else { return }
        if left.isEmpty, unheld.isEmpty { return clearMarks() }
        chosenRows = left
        markedAlone = true
    }

    /// A refusal said: read only's in its own words, any other as `text` with the core's reason.
    private func sayRefused(_ error: any Error, else text: String, detail: String?) {
        if (error as? Problem)?.isReadOnly == true {
            say(ReadOnlyWords.refused, refused: true)
        } else {
            say(text, detail: detail)
        }
    }

    /// A verb with nothing chosen or open: said, so a key or a command never does nothing without a word.
    func saysNothingChosen() {
        say(String(localized: "Choose a message first"), refused: true)
    }

    /// Read again what a verb changed: the list in place, the lane, the message open from outside them, the
    /// conversation open, the sidebar's counts, and the brief's tallies (the rail's Needs you and the Inbox's brief
    /// row), which count the same mail as the list. The core has taken the change by now, though the mail server may
    /// not have heard of it, so the tallies leave out all it filed: a conversation's every message, where only the
    /// row's own left them at once (`sentAway`).
    func readAgain() {
        app?.list?.refresh()
        lane?.refresh()
        rereadOutside()
        readConversationsAgain()
        rereadsTallies?()
        Task { await readCounts() }
    }

    /// A draft was saved, a message sent, a gone draft found or a folder changed (`Composing.mailChanged`): the list
    /// on screen hears it, as the page's does (`draftsChanged`, `sent`), and the sidebar's counts are read again. The
    /// core stores each copy it files, a draft's or a sent message's, before its event says so, so none waits for a sync.
    /// A list whose folder couldn't be read opens again instead, which tries it once more.
    func mailWritten() {
        if let list = app?.list {
            if list.facts.sync == .failed { list.reopen() } else { list.refresh() }
        }
        readConversationsAgain()
        Task { await readCounts() }
    }
}

/// What a verb took off the window at a click, before its server answered (`Mailbox.depart`).
@MainActor
struct Departure {
    let copies: [MailCopy]
    /// The message the pane had open, when it was among them and the pane moved on; and what it moved on to, nil
    /// for nothing open.
    let left: MailCopy?
    let to: MailCopy?
    /// The messages whose own windows closed.
    let windows: [MailCopy]
    weak var list: MailListModel?
    weak var lane: LaneModel?
}
#endif
