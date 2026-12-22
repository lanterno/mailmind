import Foundation
import Observation

/// Where the window is: the list the sidebar chose, or a screen that stands in the list's place.
enum Place: Hashable, Sendable {
    /// Every account's Inbox, newest first, held as one view (`list` "inboxes").
    case allInboxes
    /// One account's folder, held as a view (`list` "folder").
    case folder(account: String, folder: String)
    // The mailbox's places (Mac/Mailbox/Places.swift).
    /// Reply later, Waiting, Snoozed or Muted, of one account or of every account (`account` nil).
    case virtual(VirtualFolder, account: String?)
    /// A search's results, or a view's, a label's or a lane's, which are searches.
    case search(Search)
    /// Every attachment across the accounts: the Document Hub.
    case documents
    /// A screen of the assistant's or curation's: the brief, an answer, a Screener (`DeskPlace` says where each
    /// stands).
    case desk(DeskPlace)
}

/// A copy of a message, as the page names one: its key, the folder it is in and its uid there. A row's number is no
/// name: a move, an Undo or a renumber gives the copy a new one.
struct MailCopy: Hashable, Codable, Sendable {
    let key: Int
    let folder: String
    let uid: Int
    let account: String

    init(_ row: API.FolderRow) {
        key = row.key
        folder = row.folder
        uid = row.uid
        account = row.account
    }
}

/// The copy open in the reader, as a list's view is told it (`keep`), and the conversation it is read in where its row
/// stands for one whole: a tab holds that one's row, whichever of its messages the row shows.
struct OpenCopy: Equatable, Sendable {
    let copy: MailCopy
    var thread: String?

    var named: API.KeptCopy {
        API.KeptCopy(account: thread.map { _ in copy.account }, folder: copy.folder, key: copy.key, thread: thread,
                     uid: copy.uid)
    }
}

/// The message the window shows: the reader opens it, and the list keeps its row chosen while rows move.
@MainActor
@Observable
final class Selection {
    var copy: MailCopy?
}

/// The core's `Addressee`, which `API.Addressee`, the route's, hides inside `API`'s types.
private typealias CoreAddressee = Addressee

extension API.FolderRow {
    /// The row as a message table draws it. The server says who sent it and when; the shell only lays it out.
    var drawn: MessageRow {
        let sender = [fromName, fromAddr].compactMap { $0 }.first { !$0.isEmpty } ?? ""
        let shown = count ?? 1
        return MessageRow(
            key: Int64(key), account: account, folder: folder, uid: Int64(uid), sender: sender,
            senderAddress: fromAddr ?? "",
            sentTo: sentTo.map { CoreAddressee(name: $0.name, address: $0.addr) },
            sentToMore: UInt32(clamping: sentToMore), subject: subject, snippet: snippet, date: Int64(ts ?? 0),
            when: when, unread: !seen, flagged: flagged, attachment: hasAttach, junk: isJunk, thread: threadId ?? "",
            count: UInt32(clamping: shown), threadCount: UInt32(clamping: threadCount ?? shown), needsYou: needsYou,
            replyWorthy: replyWorthy, action: action, summary: summary, bucket: bucket)
    }
}

/// What a list held as the core's view says besides its rows (`Held` in listView.ts): how its folder's sync went as it
/// opened, and how many rows each of the Inbox's tabs holds where the list is one of them.
struct ListFacts: Equatable, Sendable {
    /// The folder is on its first read, or failed it, or is still reading its older mail.
    var syncing = false
    var syncFailed = false
    var catchingUp = false
    /// What each tab holds, the copy kept in the reader left out: the tabs count these.
    var counts: API.ViewTabCounts?
}

/// How the window's list speaks to the core's view of it, as the page's listView.ts does: open the list with the rows
/// it shows first (`/api/view/open`), ask for the rows a window lacks (`visible`), have the view hear that its list may
/// have changed (`changed`), and let it go (`close`). A view the server no longer holds answers 404.
struct ListViewLink: Sendable {
    var open: @Sendable (_ first: Int, _ count: Int, _ keep: OpenCopy?) async throws -> API.ViewOpened
    var visible: @Sendable (_ view: Int, _ first: Int, _ count: Int) async throws -> API.ViewBatch?
    var changed: @Sendable (_ view: Int, _ keep: OpenCopy?) async throws -> API.ViewChanged
    var close: @Sendable (_ view: Int) async -> Void
}

/// One list of mail held as the core's view (`mm_app::ListView`, behind `/api/view/*`), as the page holds each of its
/// lists. The view decides what the window holds: the rows on screen and a page on each side, sending only the rows
/// the window lacks, and the window keeps those and lets go of the rest, so its memory doesn't grow with the folder.
/// When mail changes, the view hears it and sends only what moved. It decides nothing about mail: the order and the
/// rows are the server's. The one thing it does ahead of the server is to leave a row out from a person's click
/// (`leave`) until a reading of the list begun after the server's answer has come.
@MainActor
@Observable
final class MailListModel: MessageRows {
    /// The most rows a window asks of its view at once (`MOST_SHOWN` in `mm_server::views`).
    static let mostShown = 500
    /// The rows the list shows first, before the table has said which it shows.
    static let firstShown = 50
    /// How near the edge of what is held the screen may come before the view is asked for the rows past it: the view
    /// holds a page of 50 on each side of the rows shown.
    static let reach = 25

    /// How many rows the list shows: the view's count, less the rows that are leaving.
    var total: Int { max(0, listed - hiddenAt.count) }
    /// How many rows the view says the list holds.
    @ObservationIgnored private var listed = 0
    /// The tables drawing the list: one in each mail window open, as every window shows the process's one list.
    @ObservationIgnored let displays = ListDisplays()
    /// Set once, when the view first opened: whether there is mail to show, and when it came.
    private(set) var firstRowsAt: Date?
    /// What a person is told when the list couldn't be read.
    private(set) var problem: String?
    /// What the view said besides its rows.
    private(set) var facts = ListFacts()
    /// Counted up each time a batch brings rows or a total the list didn't have: what reads where the chosen copy
    /// stands (`chosenPosition`, the pane's "3 of 120") reads it again then, as a list opened under a message already
    /// open (⌘0 from one account's Inbox) holds no row until its view has opened. The rows themselves aren't watched.
    private(set) var held = 0

    /// The rows held, by their place in the view's list.
    @ObservationIgnored private var rows: [Int: API.FolderRow] = [:]
    /// The places the latest batch said to hold.
    @ObservationIgnored private var holds: Range<Int> = 0..<0
    /// The view, once it has opened.
    @ObservationIgnored private var view: Int?
    /// Rows a verb is taking away, from a person's click until a reading begun after the server's answer has come
    /// (`leave`, `stay`): the view may still list them, and the list leaves them out.
    @ObservationIgnored private(set) var leaving: Set<MailCopy> = []
    /// Those the server has answered for, each with the number of readings begun before its answer.
    @ObservationIgnored private var answered: [MailCopy: Int] = [:]
    /// Where the rows left out stand in the view's order, ascending.
    @ObservationIgnored private var hiddenAt: [Int] = []
    @ObservationIgnored private var shown: Range<Int> = 0..<0
    /// One request to the view at a time, so each batch is taken on the rows the one before left; what is wanted
    /// meanwhile waits, the last window asked standing for the others.
    @ObservationIgnored private var asking = false
    @ObservationIgnored private var wantsOpen = false
    @ObservationIgnored private var wantsHear = false
    @ObservationIgnored private var wantsWindow = false
    /// Reads of rows the window doesn't hold (`read`) waiting for their turn at the view, ahead of what else is
    /// wanted, each told whether it has it: a list let go tells them no.
    @ObservationIgnored private var readers: [CheckedContinuation<Bool, Never>] = []
    /// How many readings of the list (an open, a change heard) have begun.
    @ObservationIgnored private var reads = 0
    @ObservationIgnored private var closed = false
    /// When what is held was last asked for: the list opened, or a change heard.
    @ObservationIgnored private var readAt = AppSeams.clock.now
    /// What reads the list again while the rows on screen say how long ago in minutes or hours (`refreshIfAging`).
    @ObservationIgnored private var aging: Task<Void, Never>?
    @ObservationIgnored private let link: ListViewLink
    /// Whether its rows say their day: a search's are in an order of their own, and say none.
    @ObservationIgnored private let dated: Bool
    /// Whether the view holds the copy open in the reader where it stands (an Inbox's tab), told it as it opens and
    /// as it hears a change.
    @ObservationIgnored private let holdsOpen: Bool
    let selection: Selection?
    /// Run once, as the next reading of the list (the view opened, or a change it heard) is answered, read or
    /// refused: what waits on knowing which rows it holds now.
    @ObservationIgnored var onceRead: (@MainActor () -> Void)?
    /// The conversation a copy open in the reader is read in, where the window has it open as one.
    @ObservationIgnored var openThread: (@MainActor (MailCopy) -> String?)?

    init(selection: Selection? = nil, dated: Bool = true, holdsOpen: Bool = false, link: ListViewLink) {
        self.selection = selection
        self.dated = dated
        self.holdsOpen = holdsOpen
        self.link = link
    }

    /// Open the view, and keep the rows' words on how long ago their mail came true as time passes.
    func start() {
        readAt = AppSeams.clock.now
        wantsOpen = true
        pump()
        guard aging == nil else { return }
        aging = Task { [weak self] in
            while !Task.isCancelled {
                try? await AppSeams.clock.sleep(for: Self.agingTick, ticking: true)
                // The list let go of (another place opened) ends this at its next tick.
                guard let self, !self.closed else { return }
                self.refreshIfAging(now: AppSeams.clock.now)
            }
        }
    }

    /// The window shows another list: its view is let go, and one still on its way is let go as it comes.
    func close() {
        guard !closed else { return }
        closed = true
        aging?.cancel()
        aging = nil
        for reader in readers { reader.resume(returning: false) }
        readers = []
        if let view {
            let link = link
            Task { await link.close(view) }
        }
        view = nil
    }

    /// How often the rows on screen are looked at for words that have grown old.
    static let agingTick: Duration = .seconds(60)

    /// The server says how long ago a row's mail came ("just now", "12m ago", "5h ago") as the view reads it, so those
    /// words stand still until it reads them again. Have the view hear a change, once a minute while a row on screen
    /// says minutes, and every ten while one says hours: only the rows whose words changed are drawn again, and the
    /// selection, the scroll and the keyboard stay. Whether it did.
    @discardableResult
    func refreshIfAging(now: Date) -> Bool {
        guard !shown.isEmpty, firstRowsAt != nil else { return false }
        let since = now.timeIntervalSince(readAt)
        guard since >= 60 else { return false }
        let ages = shown.compactMap { copy(at: $0)?.ts }.map { now.timeIntervalSince1970 - Double($0) }
        let due = ages.contains { $0 < 3600 } || (since >= 600 && ages.contains { $0 < 86_400 })
        if due { refresh() }
        return due
    }

    func row(at position: Int) -> MessageRow? {
        copy(at: position)?.drawn
    }

    /// The server's row at `position`, when it is held.
    func copy(at position: Int) -> API.FolderRow? {
        guard position >= 0 else { return nil }
        return rows[listedPlace(position)]
    }

    /// Where the row shown at `position` stands in the view's order, past the rows left out before it.
    private func listedPlace(_ position: Int) -> Int {
        var place = position
        for hidden in hiddenAt {
            guard hidden <= place else { break }
            place += 1
        }
        return place
    }

    /// Where the view's row at `place` is shown, or nil for one left out.
    private func position(listed place: Int) -> Int? {
        var before = 0
        for hidden in hiddenAt {
            if hidden == place { return nil }
            guard hidden < place else { break }
            before += 1
        }
        return place - before
    }

    /// Where a copy is among the rows held.
    func position(of copy: MailCopy) -> Int? {
        position { MailCopy($0) == copy }
    }

    /// Where the first row held that `matches` is, in the list's order.
    func position(where matches: (API.FolderRow) -> Bool) -> Int? {
        for place in rows.keys.sorted() {
            guard let row = rows[place], matches(row), let shown = position(listed: place) else { continue }
            return shown
        }
        return nil
    }

    /// Work out again which rows held are left out.
    private func hide() {
        hiddenAt = leaving.isEmpty ? [] : rows.compactMap { leaving.contains(MailCopy($0.value)) ? $0.key : nil }.sorted()
    }

    /// The rows leaving that the server answered for before the reading numbered `read` began: that reading says how
    /// they stand.
    private func settle(_ read: Int) {
        let settled = answered.filter { $0.value < read }.map(\.key)
        leaving.subtract(settled)
        for copy in settled { answered.removeValue(forKey: copy) }
    }

    /// The rows shown, by where each is shown.
    private func shownRows() -> [Int: API.FolderRow] {
        var shown: [Int: API.FolderRow] = [:]
        for (place, row) in rows {
            if let position = position(listed: place) { shown[position] = row }
        }
        return shown
    }

    /// Make `change` to the rows or to what is left out, and have the tables draw again the rows that show something
    /// else after it: only rows held can, a few hundred however long the folder is. A row let go as the screen moved
    /// away isn't one: the table keeps the shape it worked out for it, and draws it again only as it comes back.
    private func redrawing(_ change: () -> Void) {
        let was = total
        let before = shownRows()
        change()
        let after = shownRows()
        var changed = IndexSet()
        for (position, row) in after where before[position] != row {
            changed.insert(position)
        }
        let totalChanged = was != total
        guard totalChanged || !changed.isEmpty else { return }
        held += 1
        displays.rowsChanged(changed, totalChanged: totalChanged)
    }

    /// Take `copies` off the list now, at a person's click, before the server has answered: a move asks its mail
    /// server, which can take seconds, and the row shouldn't wait for it. `stay` ends it.
    func leave(_ copies: Set<MailCopy>) {
        guard !copies.isEmpty else { return }
        redrawing {
            leaving.formUnion(copies)
            for copy in copies { answered.removeValue(forKey: copy) }
            hide()
        }
    }

    /// The server has answered for `copies`: the view hears the change, and its answer says how the list stands. Until
    /// it has come they stay out, so what the server took never shows again in between, and what it didn't take
    /// comes back with it.
    func stay(_ copies: Set<MailCopy>) {
        let ended = copies.intersection(leaving)
        guard !ended.isEmpty else { return }
        for copy in ended { answered[copy] = reads }
        refresh()
    }

    /// How many rows the list holds, as `total` says, but watched: what is said beside the list of it as a whole (the
    /// empty pane's words) is drawn again as a batch brings another total, as summaries fill an Inbox's Needs you.
    var watchedTotal: Int {
        _ = held
        return total
    }

    /// Where the chosen copy is among the rows held, if it is there.
    var chosenPosition: Int? {
        _ = held
        guard let chosen = selection?.copy else { return nil }
        return position(of: chosen)
    }

    /// The rows on screen: the view is asked for them once they come near the edge of what is held.
    func setVisible(_ rows: Range<Int>) {
        shown = rows
        wantsWindow = true
        pump()
    }

    /// Change the row held for `copy` now, as the server has just changed it, so the row says so at once rather than
    /// once the view hears the change. Whether a row held was changed.
    @discardableResult
    func patch(_ copy: MailCopy, _ change: (inout API.FolderRow) -> Void) -> Bool {
        guard let place = rows.first(where: { MailCopy($0.value) == copy })?.key, var row = rows[place] else {
            return false
        }
        change(&row)
        guard row != rows[place] else { return false }
        rows[place] = row
        if let shown = position(listed: place) {
            displays.rowsChanged(IndexSet(integer: shown), totalChanged: false)
        }
        return true
    }

    /// The list may have changed, as the event stream says or a verb's answer does: its view hears it and sends what
    /// moved. A list still reading its folder opens again instead, which says how that went; so does one whose view
    /// never opened.
    func refresh() {
        readAt = AppSeams.clock.now
        if view == nil || facts.syncing || facts.catchingUp { wantsOpen = true } else { wantsHear = true }
        pump()
    }

    /// Open the list's view again at the window shown, as a list another account joined or left is: its order taken
    /// anew, and how its folders' sync goes said again.
    func reopen() {
        readAt = AppSeams.clock.now
        wantsOpen = true
        pump()
    }

    /// Retry, under a list that couldn't be read or a folder whose sync failed: its view opens again, which reads the
    /// folder again as an open does. Hearing a change (`refresh`) starts no sync, and would leave the words as they are.
    func retry() {
        reopen()
    }

    /// The rows at `positions` the list doesn't hold, by position (Select All in a long list, read before a verb
    /// acts): asked of the window's own view in its turn, a run at a time, so each is the row the window shows at that
    /// place, in the order its view took, whatever mail came or the reader kept since. Another view would take the
    /// order anew. The view is shown the rows on screen again after, and the window holds what it held.
    func read(_ positions: IndexSet) async -> [Int: API.FolderRow] {
        guard !closed, positions.contains(where: { copy(at: $0) == nil }) else { return [:] }
        let turn = await withCheckedContinuation { (reader: CheckedContinuation<Bool, Never>) in
            readers.append(reader)
            pump()
        }
        guard turn else { return [:] }
        defer {
            asking = false
            pump()
        }
        var shownAt: [Int: Int] = [:]
        for position in positions where copy(at: position) == nil { shownAt[listedPlace(position)] = position }
        guard let view, !shownAt.isEmpty else { return [:] }
        // The rows the view sends as it is shown each run: it sends only those it takes the window to lack, which
        // are none it holds, and those an earlier run brought.
        var walked: [Int: API.FolderRow] = [:]
        var viewHolds = holds, total = listed
        var read: [Int: API.FolderRow] = [:]
        var places = shownAt.keys.sorted()[...]
        while let first = places.first, let last = places.prefix(while: { $0 < first + Self.mostShown }).last {
            let run = places.prefix { $0 <= last }
            places = places.dropFirst(run.count)
            do {
                if let batch = try await link.visible(view, first, last - first + 1) {
                    walked.merge(sentRows(batch)) { _, sent in sent }
                    (viewHolds, total) = (batch.heldFirst ..< batch.heldFirst + batch.heldCount, batch.total)
                }
            } catch {
                // What the view takes the window to hold is unknown: it opens again at the rows on screen.
                wantsOpen = true
                return read
            }
            guard !closed, self.view == view else { return read }
            for place in run {
                if let position = shownAt[place], let row = walked[place] { read[position] = row }
            }
        }
        let shown = window()
        do {
            let back = try await link.visible(view, shown.first, shown.count)
                ?? API.ViewBatch(heldCount: viewHolds.count, heldFirst: viewHolds.lowerBound, ranges: [], total: total)
            if !closed, self.view == view { take(back, also: walked) }
        } catch {
            wantsOpen = true
        }
        return read
    }

    /// The rows a batch sent, by their place in the view's list.
    private func sentRows(_ batch: API.ViewBatch) -> [Int: API.FolderRow] {
        var sent: [Int: API.FolderRow] = [:]
        for range in batch.ranges {
            for (offset, row) in range.rows.enumerated() { sent[range.first + offset] = API.FolderRow(row, dated: dated) }
        }
        return sent
    }

    /// The copy the view is to hold where it stands, for a tab's, with the conversation it is open as.
    private func kept() -> OpenCopy? {
        guard holdsOpen, let open = selection?.copy else { return nil }
        return OpenCopy(copy: open, thread: openThread?(open))
    }

    /// The rows on screen as places in the view's list, past the rows left out: the window the view is told is shown.
    private func window() -> (first: Int, count: Int) {
        guard !shown.isEmpty else { return (0, Self.firstShown) }
        let first = listedPlace(shown.lowerBound), last = listedPlace(shown.upperBound - 1)
        return (first, min(Self.mostShown, last - first + 1))
    }

    /// The window shown, when what is held doesn't reach far enough past it.
    private func lacking() -> (first: Int, count: Int)? {
        let shown = window()
        let from = max(0, shown.first - Self.reach), to = min(listed, shown.first + shown.count + Self.reach)
        return from >= holds.lowerBound && to <= holds.upperBound ? nil : shown
    }

    /// Ask the view for what is wanted, one request at a time: a read of rows the window doesn't hold first, as it
    /// reads them at the places the window shows now, then opening it again before hearing a change, and a change
    /// before a window.
    private func pump() {
        guard !asking, !closed else { return }
        if !readers.isEmpty {
            asking = true
            return readers.removeFirst().resume(returning: true)
        }
        if wantsOpen {
            (wantsOpen, wantsHear, wantsWindow) = (false, false, true)
            return open()
        }
        guard let view else { return }
        if wantsHear {
            (wantsHear, wantsWindow) = (false, true)
            return hear(view)
        }
        if wantsWindow {
            wantsWindow = false
            if let shown = lacking() { ask(view, shown) }
        }
    }

    private func open() {
        reads += 1
        asking = true
        let (read, link, shown, keep) = (reads, link, window(), kept())
        Task { [weak self] in
            let answer: Result<API.ViewOpened, any Error>
            do {
                answer = .success(try await link.open(shown.first, shown.count, keep))
            } catch {
                answer = .failure(error)
            }
            guard let self else {
                if case .success(let opened) = answer { await link.close(opened.view) }
                return
            }
            self.opened(answer, read: read)
        }
    }

    private func opened(_ answer: Result<API.ViewOpened, any Error>, read: Int) {
        asking = false
        switch answer {
        case .failure(let error):
            problem = Self.words(error)
        case .success(let opened):
            // The view before is let go; so is this one, when the list was let go meanwhile.
            let letGo = closed ? [opened.view] : [view].compactMap { $0 }
            for gone in letGo {
                let link = link
                Task { await link.close(gone) }
            }
            guard !closed else { return }
            view = opened.view
            problem = nil
            facts = ListFacts(syncing: opened.syncing ?? false, syncFailed: opened.syncFailed ?? false,
                              catchingUp: opened.catchingUp ?? false, counts: opened.counts)
            if firstRowsAt == nil { firstRowsAt = Date() }
            let batch = opened.batch ?? API.ViewBatch(heldCount: 0, heldFirst: 0, ranges: [], total: opened.total)
            if !take(batch, fresh: true, read: read) {
                problem = String(localized: "This list couldn't be read.")
            }
        }
        wasRead()
    }

    /// A reading of the list was answered: what waited on it runs, then what is wanted next is asked.
    private func wasRead() {
        if let once = onceRead {
            onceRead = nil
            once()
        }
        pump()
    }

    private func hear(_ view: Int) {
        reads += 1
        asking = true
        let (read, link, keep) = (reads, link, kept())
        Task { [weak self] in
            let answer: Result<API.ViewChanged, any Error>
            do {
                answer = .success(try await link.changed(view, keep))
            } catch {
                answer = .failure(error)
            }
            self?.heard(answer, read: read)
        }
    }

    private func heard(_ answer: Result<API.ViewChanged, any Error>, read: Int) {
        asking = false
        switch answer {
        case .failure(let error):
            failed(error)
        case .success(let changed):
            problem = nil
            if let counts = changed.counts { facts.counts = counts }
            if let batch = changed.batch {
                take(batch, read: read)
            } else {
                // Nothing moved: the rows the server didn't take come back.
                redrawing {
                    settle(read)
                    hide()
                }
            }
        }
        wasRead()
    }

    private func ask(_ view: Int, _ shown: (first: Int, count: Int)) {
        asking = true
        let link = link
        Task { [weak self] in
            let answer: Result<API.ViewBatch?, any Error>
            do {
                answer = .success(try await link.visible(view, shown.first, shown.count))
            } catch {
                answer = .failure(error)
            }
            self?.answered(answer)
        }
    }

    private func answered(_ answer: Result<API.ViewBatch?, any Error>) {
        asking = false
        switch answer {
        case .failure(let error): failed(error)
        case .success(let batch?): take(batch)
        case .success(nil): break
        }
        pump()
    }

    /// A view the server let go (a 404) opens again at the window shown; any other failure is said.
    private func failed(_ error: any Error) {
        if (error as? Problem)?.status == 404 {
            wantsOpen = true
        } else {
            problem = Self.words(error)
        }
    }

    private static func words(_ error: any Error) -> String {
        (error as? Problem)?.description ?? String(localized: "This list couldn't be read.")
    }

    /// Take a batch the view sent: the rows it says to hold, from those held (each run `moved` names carried to its
    /// new place, where the list changed under it; none, for a `fresh` view, whose places are a new reading's) and
    /// those it sent. False, and the list opened again, where the window would lack a row of what it is to hold: the
    /// view and the window no longer line up. `read` is the reading it answers, which settles the rows leaving. `also`
    /// is rows the view sent since that the window didn't take (`read`'s), which the view takes it to hold.
    @discardableResult
    private func take(_ batch: API.ViewBatch, fresh: Bool = false, read: Int? = nil,
                      also: [Int: API.FolderRow] = [:]) -> Bool {
        let range = batch.heldFirst ..< batch.heldFirst + batch.heldCount
        var next: [Int: API.FolderRow] = [:]
        if fresh {
            // Nothing held counts: its places were another reading's.
        } else if let moved = batch.moved {
            for run in moved {
                for offset in 0..<max(0, run.count) {
                    if let row = rows[run.from + offset] { next[run.to + offset] = row }
                }
            }
        } else {
            next = rows.filter { range.contains($0.key) }
            next.merge(also.filter { range.contains($0.key) }) { _, sent in sent }
        }
        next.merge(sentRows(batch)) { _, sent in sent }
        next = next.filter { range.contains($0.key) }
        guard next.count == range.count else {
            if !fresh { wantsOpen = true }
            return false
        }
        redrawing {
            rows = next
            holds = range
            listed = batch.total
            if let read { settle(read) }
            hide()
        }
        return true
    }
}

/// The rows a verb takes off a simple list at a person's click, before its server has answered, as `MailListModel`'s
/// `leave` and `stay` do for the Mac's: the iPhone's and iPad's list holds every row it has read, and leaves these
/// out. A read begun before the server answered may still hold them, so they stay out of it; a read begun after the
/// answer says how they stand. Refused, they show again at once, where they were.
struct LeavingRows: Equatable {
    /// Each row leaving, and once the server has taken it, the number of the last read begun before its answer.
    private var leaving: [MailCopy: Int?] = [:]
    /// How many reads have begun.
    private var reads = 0

    var isEmpty: Bool { leaving.isEmpty }

    func contains(_ copy: MailCopy) -> Bool { leaving[copy] != nil }

    /// `copies` leave at a person's click.
    mutating func leave(_ copies: [MailCopy]) {
        for copy in copies { leaving[copy] = .some(nil) }
    }

    /// The server answered: it took `copies`, which stay out until a read begun since comes back, or refused them,
    /// and they show again now.
    mutating func settle(_ copies: [MailCopy], took: Bool) {
        for copy in copies where leaving[copy] != nil {
            leaving[copy] = took ? .some(reads) : nil
        }
    }

    /// A read begins: its number, which `read(_:began:)` is given back with its rows.
    mutating func begin() -> Int {
        reads += 1
        return reads
    }

    /// A read numbered `began` came back: the rows taken before it began are settled, as the server's list says
    /// how they stand now.
    mutating func read(began: Int) {
        leaving = leaving.filter { _, answeredAt in answeredAt.map { $0 >= began } ?? true }
    }

    /// `rows` less the ones leaving.
    func showing(_ rows: [API.FolderRow]) -> [API.FolderRow] {
        leaving.isEmpty ? rows : rows.filter { !contains(MailCopy($0)) }
    }
}
