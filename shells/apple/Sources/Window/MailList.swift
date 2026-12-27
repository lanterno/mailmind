import Foundation
import Observation

/// Where the window is: the list the sidebar chose, or a screen that stands in the list's place.
enum Place: Hashable, Sendable {
    /// Every account's Inbox, newest first.
    case allInboxes
    /// One account's folder.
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

/// A copy of a message, as the page names one: its key, the folder it is in and its uid there, with the account whose
/// folder that is. A row's number is no name: a move, an Undo or a renumber gives the copy a new one.
struct MailCopy: Hashable, Codable, Sendable {
    let key: Int
    let folder: String
    let uid: Int
    let account: String
}

/// What a route answers of a message and names by its copy: an item of the brief, a source of an answer, a file.
protocol NamesACopy {
    var key: Int { get }
    var folder: String { get }
    var uid: Int { get }
    var account: String { get }
}

extension API.AskSource: NamesACopy {}
extension API.DigestItem: NamesACopy {}
extension API.Document: NamesACopy {}
extension API.RecentMail: NamesACopy {}
extension API.UpcomingEvent: NamesACopy {}
extension API.WaitingRow: NamesACopy {}

extension MessageRow {
    /// The copy it shows, which it stays as its marks change.
    var mailCopy: MailCopy { MailCopy(self) }
}

extension MailCopy {
    init(_ row: MessageRow) {
        self.init(key: Int(row.key), folder: row.folder, uid: Int(row.uid), account: row.account)
    }

    init(_ item: some NamesACopy) {
        self.init(key: item.key, folder: item.folder, uid: item.uid, account: item.account)
    }

    /// The copy as the core's contract names one.
    var named: MessageCopy { MessageCopy(key: MessageKey(key), folder: folder, uid: Int64(uid)) }

    /// The message as a command names it by this copy: alone, whatever conversation it is in.
    var alone: RowName { RowName(copy: named, conversation: nil) }

    /// The conversation `thread` as a command names it by this copy of it: all of it.
    func whole(_ thread: String) -> RowName {
        RowName(copy: named, conversation: MailConversation(account: account, threadId: thread))
    }
}

/// The message the window shows: the reader opens it, and the list keeps its row chosen while rows move.
@MainActor
@Observable
final class Selection {
    var copy: MailCopy?
}

extension MailList {
    /// Whether its rows say their day: a search's, and the brief's lists, are in an order of their own, and say none.
    var isDated: Bool {
        switch self {
        case .folder, .inboxes, .snoozed, .muted, .waiting, .replyLater: true
        case .search, .needsYou, .safeToFile, .topic: false
        }
    }

    /// Whether it holds the row open in the reader where it stands as it hears a change, though it no longer fits: the
    /// Inbox's tabs, and a search, whose `is:unread` would else let go of each message as it is read.
    var holdsOpen: Bool {
        switch self {
        case .folder(_, _, _, let only), .inboxes(_, let only): only != nil
        case .search: true
        default: false
        }
    }
}

/// What a list held as the core's view says besides its rows (`Held` in listView.ts).
struct ListFacts: Equatable, Sendable {
    /// How the reading of its folder from its server had gone as it opened.
    var sync = FolderSync.done
    /// What each of the Inbox's tabs holds, where the list is one of them, the row kept for the reader left out.
    var counts: TabCounts?
}

/// One list of mail held as the core's view (`mm_app::ListView`), as the page holds each of its lists. The view decides
/// what the window holds: the rows on screen and a page on each side, sending only the rows the window lacks, and the
/// window keeps those and lets go of the rest, so its memory doesn't grow with the folder. When mail changes, the view
/// hears it and sends only what moved. It decides nothing about mail: the order and the rows are the core's. The one
/// thing it does ahead of the core is to leave a row out from a person's click (`leave`) until a reading of the list
/// begun after the core's answer has come.
@MainActor
@Observable
final class MailListModel {
    /// The most rows asked of a view at once, as the core says: it refuses more.
    nonisolated static let mostShown = Int(mostRowsShown())
    /// The rows the list shows first, before the table has said which it shows.
    static let firstShown = 50
    /// How near the edge of what is held the screen may come before the view is asked for the rows past it: the view
    /// holds a page of 50 on each side of the rows shown.
    static let reach = 25

    /// How many rows the list shows: the view's count, less the rows that are leaving.
    var total: Int { max(0, listed - hiddenAt.count) }
    /// How many rows the view says the list holds.
    @ObservationIgnored private var listed = 0
    /// How many of them the window holds now.
    var holding: Int { rows.count }
    /// The tables drawing the list: one in each mail window open, as every window shows the process's one list.
    @ObservationIgnored let displays = ListDisplays()
    /// Set once, when the view first opened: whether there is mail to show, and when it came.
    private(set) var firstRowsAt: Date?
    /// What a person is told when the list couldn't be read.
    private(set) var problem: String?
    /// What the view said besides its rows.
    private(set) var facts = ListFacts()
    /// What the list holds none of, of what a person puts aside; none until it is open.
    @ObservationIgnored private(set) var leavesOut: LeftOut?
    /// `total`, watched: what is said beside the list of it as a whole (the empty pane's words) is drawn again as a
    /// batch brings another total, as summaries fill an Inbox's Needs you, and for no other batch.
    private(set) var watchedTotal = 0
    /// Counted up each time a batch brings rows or a total the list didn't have: what reads where the chosen copy
    /// stands (`chosenPosition`, the pane's "3 of 120") reads it again then, as a list opened under a message already
    /// open (⌘0 from one account's Inbox) holds no row until its view has opened. The rows themselves aren't watched.
    private(set) var held = 0

    /// The rows held, by their place in the view's list.
    @ObservationIgnored private var rows: [Int: MessageRow] = [:]
    /// The places the latest batch said to hold.
    @ObservationIgnored private var holds: Range<Int> = 0..<0
    /// The view, once it has opened.
    @ObservationIgnored private var view: UInt32?
    /// Rows a verb is taking away, from a person's click until a reading begun after the server's answer has come
    /// (`leave`, `stay`): the view may still list them, and the list leaves them out.
    @ObservationIgnored private(set) var leaving: Set<MailCopy> = []
    /// Those the server has answered for, each with the number of readings begun before its answer.
    @ObservationIgnored private var answered: [MailCopy: Int] = [:]
    /// Where the rows left out stand in the view's order, ascending.
    @ObservationIgnored private var hiddenAt: [Int] = []
    /// Counted up each time a place in the view's order may show another row: the list opened anew, or a change that
    /// moved a row it holds.
    @ObservationIgnored private var order = 0
    @ObservationIgnored private var shown: Range<Int> = 0..<0
    /// One request to the view at a time, so each batch is taken on the rows the one before left; what is wanted
    /// meanwhile waits, the last window asked standing for the others.
    @ObservationIgnored private var asking = false
    @ObservationIgnored private var wantsOpen = false
    @ObservationIgnored private var wantsHear = false
    @ObservationIgnored private var wantsWindow = false
    /// Reads of rows the window doesn't hold (`read`) waiting for their turn at the view, ahead of what else is
    /// wanted.
    @ObservationIgnored private var readers: [CheckedContinuation<Void, Never>] = []
    /// What waits for the list to have been opened again (`reread`), each with how many readings had begun as it asked.
    @ObservationIgnored private var rereaders: [(after: Int, done: CheckedContinuation<Void, Never>)] = []
    /// Whether its folder's reading was heard to fail since the list was last asked to open.
    @ObservationIgnored private var readingFailed = false
    /// How many readings of the list (an open, a change heard) have begun.
    @ObservationIgnored private var reads = 0
    @ObservationIgnored private var closed = false
    /// When what is held was last asked for: the list opened, or a change heard.
    @ObservationIgnored private var readAt = AppSeams.clock.now
    /// What reads the list again while the rows on screen say how long ago in minutes or hours (`refreshIfAging`).
    @ObservationIgnored private var aging: Task<Void, Never>?
    @ObservationIgnored private let calls: any CoreCalls
    @ObservationIgnored let list: MailList
    let selection: Selection?
    /// Run once, as the next reading of the list (the view opened, or a change it heard) is answered, read or
    /// refused: what waits on knowing which rows it holds now.
    @ObservationIgnored var onceRead: (@MainActor () -> Void)?
    /// What the window has the copy open in the reader open as: its conversation, or that message alone.
    @ObservationIgnored var openName: (@MainActor (MailCopy) -> RowName?)?

    init(_ list: MailList, calls: any CoreCalls, selection: Selection? = nil) {
        self.list = list
        self.calls = calls
        self.selection = selection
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

    /// The window shows another list: its view is let go once nothing more is asked of it, which rows being read for a
    /// verb may still be (`reading`), and one still on its way is let go as it comes.
    func close() {
        guard !closed else { return }
        closed = true
        aging?.cancel()
        aging = nil
        reread(until: .max)
        pump()
    }

    private func letGo(_ view: UInt32) {
        let calls = calls
        Task { await calls.closeView(view) }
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
        let ages = shown.compactMap { row(at: $0)?.date }.filter { $0 != 0 }.map { now.timeIntervalSince1970 - Double($0) }
        let due = ages.contains { $0 < 3600 } || (since >= 600 && ages.contains { $0 < 86_400 })
        if due { refresh() }
        return due
    }

    /// The row at `position`, when it is held.
    func row(at position: Int) -> MessageRow? {
        guard position >= 0 else { return nil }
        return rows[listedPlace(position)]
    }

    /// The row at `position`, when it is held, read again as each batch comes: for a view of that one row.
    func watchedRow(at position: Int) -> MessageRow? {
        _ = held
        return row(at: position)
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

    /// Where each of `copies` that is among the rows held is.
    func positions(of copies: Set<MailCopy>) -> [MailCopy: Int] {
        var found: [MailCopy: Int] = [:]
        for (place, row) in rows where copies.contains(MailCopy(row)) { found[MailCopy(row)] = position(listed: place) }
        return found
    }

    /// The rows held that are shown, each by the conversation it is of.
    func conversations() -> [MailConversation: MessageRow] {
        Dictionary(shownRows().values.filter { !$0.thread.isEmpty }
            .map { (MailConversation(account: $0.account, threadId: $0.thread), $0) }, uniquingKeysWith: { first, _ in first })
    }

    /// Where the first row held that `matches` is, in the list's order.
    func position(where matches: (MessageRow) -> Bool) -> Int? {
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

    /// The rows shown, by where each is shown: with none left out, those held as they are, uncopied.
    private func shownRows() -> [Int: MessageRow] {
        guard !hiddenAt.isEmpty else { return rows }
        var shown: [Int: MessageRow] = [:]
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
        if totalChanged { watchedTotal = total }
        displays.rowsChanged(changed, totalChanged: totalChanged)
    }

    /// Take `copies` off the list now, at a person's click: the row goes at once, and waits neither for the core to
    /// take the change nor for the list read after it. `stay` ends it.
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
    func patch(_ copy: MailCopy, _ change: (inout MessageRow) -> Void) -> Bool {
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

    /// What `event` says may have changed the list has it read again. Its folder's first reading, failed, is said and
    /// asks for nothing: read again, the list would read the folder again, for as long as its server says no.
    func heard(_ event: CoreEvent) {
        if MailApp.refreshesTheList(event) { return refresh() }
        guard event.name == "folder-synced", let read = event.decoded(FolderRead.self) else { return }
        switch list {
        case .folder(read.account, read.folder, _, _), .inboxes: break
        default: return
        }
        readingFailed = true
        facts.sync = stopped(facts.sync)
    }

    /// The folder a `folder-synced` event is of.
    private struct FolderRead: Decodable {
        let account: String
        let folder: String
    }

    /// How a list's reading goes once a folder's has failed: over, and for one folder's own list a failure a person can
    /// ask to try again. Every account's Inbox shows what the others have.
    private func stopped(_ sync: FolderSync) -> FolderSync {
        switch (sync, list) {
        case (.syncing, .folder): .failed
        case (.syncing, _), (.catchingUp, _): .done
        default: sync
        }
    }

    /// The list may have changed, as the event stream says or a verb's answer does: its view hears it and sends what
    /// moved.
    func refresh() {
        readAt = AppSeams.clock.now
        wantsHear = true
        pump()
    }

    /// Open the list's view again at the window shown, as a list another account joined or left is: its order taken
    /// anew, and how its folders' sync goes said again.
    func reopen() {
        readAt = AppSeams.clock.now
        wantsOpen = true
        pump()
    }

    /// Open the view again, and wait until it has been: its rows are on screen then, or why it couldn't be read is
    /// said. A list let go waits for nothing.
    func reread() async {
        guard !closed else { return }
        let before = reads
        await withCheckedContinuation { waiter in
            rereaders.append((before, waiter))
            reopen()
        }
    }

    /// The readings numbered up to `read` have been answered: what asked for one of them goes on.
    private func reread(until read: Int) {
        let met = rereaders.filter { $0.after < read }
        rereaders.removeAll { $0.after < read }
        for waiter in met { waiter.done.resume() }
    }

    /// Retry, under a list that couldn't be read or a folder whose sync failed: its view opens again, which reads the
    /// folder again as an open does. Hearing a change (`refresh`) starts no sync, and would leave the words as they are.
    func retry() {
        reopen()
    }

    /// The rows at `positions` as they stand now, in the list's order (Select All in a long list): those held, and the
    /// rest read. Which they are is settled here, at the click, by their places in the view's order, whatever is left
    /// out of the list or chosen since, or if the window goes on to another list. A row that has left by then isn't
    /// among them, nor is one whose place mail has moved.
    func reading(_ positions: IndexSet) -> Task<[MessageRow], Never> {
        let (places, held, order) = (positions.map(listedPlace), rows, order)
        return Task {
            let read = await read(places.filter { held[$0] == nil }, in: order)
            return places.compactMap { held[$0] ?? read[$0] }.filter { !leaving.contains(MailCopy($0)) }
        }
    }

    /// The rows at `places` of the view's order, and those held, by place: asked of the window's own view in its turn,
    /// a run at a time, so each is the row the window shows there, whatever mail came or the reader kept since. Another
    /// view would take the order anew. Rows scrolled to meanwhile come between two runs. None where the view has
    /// another `order` by its turn: a place may show another row then.
    private func read(_ places: [Int], in order: Int) async -> [Int: MessageRow] {
        guard !places.isEmpty else { return [:] }
        await withCheckedContinuation { reader in
            readers.append(reader)
            pump()
        }
        defer {
            asking = false
            pump()
        }
        guard order == self.order, let view else { return [:] }
        // The rows the view has sent, and which of them it takes the window to hold: it sends only those it takes the
        // window to lack.
        var sent = rows, holds = holds
        func show(_ shown: RowsShown) async throws {
            guard let batch = try await calls.showRows(view, shown).batch else { return }
            sent.merge(sentRows(batch)) { _, sent in sent }
            holds = batch.holds
        }
        var lacked = places.filter { sent[$0] == nil }[...]
        do {
            while let first = lacked.first, let last = lacked.prefix(while: { $0 < first + Self.mostShown }).last {
                lacked = lacked.drop { $0 <= last }
                try await show(.rows(first, last - first + 1))
                // The window holds the rows on screen, not those of a run: they are shown to the view again after the
                // last, and as soon as a person has scrolled to others.
                guard !closed, lacked.isEmpty || (wantsWindow && lacking() != nil) else { continue }
                wantsWindow = false
                try await show(window())
                if !hold(holds, of: listed, sent: [:], also: sent) { wantsOpen = true }
            }
        } catch {
            // What the view takes the window to hold is unknown: it opens again at the rows on screen.
            wantsOpen = true
        }
        return sent
    }

    /// The rows a batch sent, by their place in the view's list.
    private func sentRows(_ batch: ViewBatch) -> [Int: MessageRow] {
        var sent: [Int: MessageRow] = [:]
        for range in batch.ranges {
            for (offset, row) in range.rows.enumerated() {
                var row = row
                if !list.isDated { row.date = 0 }
                sent[Int(range.first) + offset] = row
            }
        }
        return sent
    }

    /// The row open in the reader, which the list holds where it stands (`MailList.holdsOpen`), with the conversation
    /// it is open as.
    private func kept() -> RowName? {
        guard list.holdsOpen, let open = selection?.copy else { return nil }
        return openName?(open) ?? open.alone
    }

    /// The rows on screen as places in the view's list, past the rows left out: the window the view is told is shown.
    private func window() -> RowsShown {
        guard !shown.isEmpty else { return .rows(0, Self.firstShown) }
        let first = listedPlace(shown.lowerBound), last = listedPlace(shown.upperBound - 1)
        return .rows(first, min(Self.mostShown, last - first + 1))
    }

    /// The window shown, when what is held doesn't reach far enough past it.
    private func lacking() -> RowsShown? {
        let shown = window(), first = Int(shown.first)
        let from = max(0, first - Self.reach), to = min(listed, first + Int(shown.count) + Self.reach)
        return from >= holds.lowerBound && to <= holds.upperBound ? nil : shown
    }

    /// Whether a change is read by opening the list again rather than by its view hearing it: its folder is still being
    /// read, and only an opening says how that went, or it has no view to hear it.
    private var opensToHear: Bool { view == nil || facts.sync == .syncing || facts.sync == .catchingUp }

    /// Ask the view for what is wanted, one request at a time: a read of rows the window doesn't hold first, as it
    /// reads them at the places the window shows now, then opening it again before hearing a change, and a change
    /// before a window.
    private func pump() {
        guard !asking else { return }
        if !readers.isEmpty {
            asking = true
            return readers.removeFirst().resume()
        }
        guard !closed else {
            if let view { letGo(view) }
            return view = nil
        }
        if wantsOpen || wantsHear && opensToHear {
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
        readingFailed = false
        let (read, calls, list, shown, keep) = (reads, calls, list, window(), kept())
        Task { [weak self] in
            let answer: Result<OpenedList, any Error>
            do {
                answer = .success(try await calls.openList(list, keep: keep, shown: shown))
            } catch {
                answer = .failure(error)
            }
            guard let self else {
                if case .success(let opened) = answer { await calls.closeView(opened.view) }
                return
            }
            self.opened(answer, read: read)
        }
    }

    private func opened(_ answer: Result<OpenedList, any Error>, read: Int) {
        asking = false
        switch answer {
        case .failure(let error):
            problem = Self.words(error)
        case .success(let opened):
            // The view before is let go; so is this one, when the list was let go meanwhile.
            guard !closed else {
                letGo(opened.view)
                return pump()
            }
            if let view { letGo(view) }
            view = opened.view
            problem = nil
            facts = ListFacts(sync: readingFailed ? stopped(opened.sync) : opened.sync, counts: opened.counts)
            leavesOut = opened.leavesOut
            if firstRowsAt == nil { firstRowsAt = Date() }
            if !take(opened.batch, fresh: true, read: read) {
                problem = String(localized: "This list couldn't be read.")
            }
        }
        reread(until: read)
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

    private func hear(_ view: UInt32) {
        reads += 1
        asking = true
        let (read, calls, keep) = (reads, calls, kept())
        Task { [weak self] in
            let answer: Result<ViewAnswer, any Error>
            do {
                answer = .success(try await calls.hearChange(view, keep: keep))
            } catch {
                answer = .failure(error)
            }
            self?.heard(answer, read: read)
        }
    }

    private func heard(_ answer: Result<ViewAnswer, any Error>, read: Int) {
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

    private func ask(_ view: UInt32, _ shown: RowsShown) {
        asking = true
        let calls = calls
        Task { [weak self] in
            let answer: Result<ViewBatch?, any Error>
            do {
                answer = .success(try await calls.showRows(view, shown).batch)
            } catch {
                answer = .failure(error)
            }
            self?.answered(answer)
        }
    }

    private func answered(_ answer: Result<ViewBatch?, any Error>) {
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
    /// view and the window no longer line up. `read` is the reading it answers, which settles the rows leaving.
    @discardableResult
    private func take(_ batch: ViewBatch, fresh: Bool = false, read: Int? = nil) -> Bool {
        var kept: [Int: MessageRow] = [:]
        if fresh {
            // Nothing held counts: its places were another reading's.
        } else if let moved = batch.moved {
            for run in moved {
                for offset in 0..<Int(run.count) {
                    if let row = rows[Int(run.from) + offset] { kept[Int(run.to) + offset] = row }
                }
            }
        } else {
            kept = rows
        }
        let moved = fresh || Int(batch.total) != listed || batch.moved?.contains { $0.from != $0.to } == true
        let holds = hold(batch.holds, of: Int(batch.total), sent: sentRows(batch), also: kept, read: read)
        if moved { order += 1 }
        if !holds, !fresh { wantsOpen = true }
        return holds
    }

    /// Hold the rows at `places` of a list of `total`: those `sent`, else those there already (`also`). False, and
    /// nothing changed, where the window would lack one of them.
    @discardableResult
    private func hold(_ places: Range<Int>, of total: Int, sent: [Int: MessageRow], also: [Int: MessageRow],
                      read: Int? = nil) -> Bool {
        var next: [Int: MessageRow] = [:]
        next.reserveCapacity(places.count)
        for place in places {
            guard let row = sent[place] ?? also[place] else { return false }
            next[place] = row
        }
        redrawing {
            rows = next
            holds = places
            listed = total
            if let read { settle(read) }
            hide()
        }
        return true
    }
}

extension RowsShown {
    /// `count` rows from `first`.
    static func rows(_ first: Int, _ count: Int) -> RowsShown {
        RowsShown(first: UInt32(clamping: first), count: UInt32(clamping: count))
    }
}

extension ViewBatch {
    /// The places the window is to hold.
    var holds: Range<Int> { Int(heldFirst) ..< Int(heldFirst) + Int(heldCount) }
}
