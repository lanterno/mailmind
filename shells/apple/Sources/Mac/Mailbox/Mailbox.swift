#if os(macOS)
import AppKit
import Observation
import SwiftUI

/// The mailbox as the window sees it, as the page's useMailbox.ts holds it: the sidebar's accounts, folders, views,
/// labels and counts, the preferences the list reads, the Inbox's tab, the rows chosen, and what a person was last
/// told. Its verbs (Verbs.swift) are the core's commands, and its lists the core's views. It decides nothing about
/// mail: which rows a list holds and in what order are the core's.
@MainActor
@Observable
final class Mailbox {
    @ObservationIgnored weak var app: MailApp?
    /// What answers in the app's core's place: a test's.
    @ObservationIgnored var standIn: (any CoreCalls)?
    /// The mail window's in front (`MailboxColumn`), whose Edit ▸ Undo reaches what the mailbox did there: each window
    /// has one of its own.
    @ObservationIgnored weak var undoManager: UndoManager?

    // The sidebar, as /api/digest, /api/folders, /api/folders/across, /api/labels and /api/views say.
    private(set) var accounts: [String] = []
    /// Each account's colour's place among the palette's, kept as accounts come and go (`AccountPlaces`).
    private(set) var places: [String: Int] = [:]
    /// Where the places are kept: this Mac's preferences, or a test's.
    @ObservationIgnored var placesKept: UserDefaults = .standard
    private(set) var aliases: [String: String] = [:]
    private(set) var folders: [String: API.Folders] = [:]
    private(set) var labels: [String: [API.Label]] = [:]
    private(set) var across: API.ViewCounts?
    var views: [API.ListedView] = []
    /// Whether the AI is on, which the contact card's summary needs.
    private(set) var aiOn = false
    /// How AI stands, as the digest last said: what is off and why, so what only AI serves can go once it is turned
    /// off.
    private(set) var ai: API.AiStatus?
    /// AI was turned off in Settings: what only AI serves isn't offered, and nothing asks to turn it on.
    var aiTurnedOff: Bool { ai?.isTurnedOff == true }
    /// The AI is reading mail that waits for its summary, so an emptied Needs you says so rather than that nothing
    /// needs you.
    var summarizing: Bool { ai?.isSummarizing == true }

    // The preferences the list reads (/api/preferences), as the server holds them.
    private(set) var grouped = true
    private(set) var scope = API.SearchScope.all
    private(set) var singleKeys = true

    /// The Inbox's tab. Changing it lists the tab, and reads the brief's tallies with it: the brief's line over the
    /// list counts what needs you too, so the two count the same mail.
    var tab = InboxTab.needs {
        didSet {
            guard tab != oldValue else { return }
            app?.openList()
            rereadsTallies?()
        }
    }
    /// What the list's view said besides its rows.
    var facts: ListFacts { app?.list?.facts ?? ListFacts() }
    /// A lane's search, or the Document Hub, while the window shows one in place of rows.
    private(set) var lane: LaneModel?
    private(set) var documents: DocumentsModel?
    /// The rows a person chose, as they were when chosen: one is open in the reader, several are marked. Kept whole, so
    /// a verb reaches rows scrolled far from the screen, which the list has let go, and each stays the message it was
    /// as the list changes, but for a conversation's, which goes on with it (`goOnWithConversations`). In the list's
    /// order, but for those that had to be read (`unheld`), which come last.
    var chosenRows: [MessageRow] = [] {
        didSet { marks = Set(marked) }
    }
    var marked: [MailCopy] { chosenRows.map(MailCopy.init) }
    /// `marked`, to ask of each row on screen whether it is one: there may be as many marks as a folder has mail.
    private(set) var marks: Set<MailCopy> = []
    /// One row marked on its own (x, or its check box): the row chosen is a mark, as several are, not the one open.
    var markedAlone = false
    /// Rows are marked: several chosen, or one marked on its own. The verbs and the bulk bar act on the marks, and the
    /// message open, if any, is only the row the keyboard is on, which j and k move without losing them.
    var marking: Bool {
        chosenRows.count + unheld.count > 1 || (markedAlone && !(chosenRows.isEmpty && unheld.isEmpty))
    }
    /// The row marked last, or whose mark was taken off last: where j and k go on from once Esc has cleared the marks
    /// with no message open. Nil once rows are chosen any other way, and when everything was marked at once.
    @ObservationIgnored private(set) var markedLast: MailCopy?
    /// Whether a verb has anything to act on.
    var hasTarget: Bool { !chosenRows.isEmpty || !unheld.isEmpty || app?.selection.copy != nil }
    /// Positions chosen whose rows weren't held when chosen (Select All in a long list), while those are being read
    /// (`readMarks`): a place shows another message as soon as the list changes.
    @ObservationIgnored private(set) var unheld = IndexSet()
    /// What reads them, which comes to every row of the choice it was made for, whatever is chosen since: a verb asked
    /// meanwhile takes that (`targets`).
    @ObservationIgnored private var readingMarks: Task<[MessageRow], Never>?
    /// Counted up each time something else is chosen, so rows read for a choice that has gone are none of the next.
    @ObservationIgnored private var choices = 0
    /// The row of the message open when neither the list nor a lane holds it (one opened from the brief, an answer,
    /// the gate, the Document Hub, a sender's card or a notification), as the server last said it stands, and as its
    /// folder lists it once that has been read (`shown`).
    private(set) var outside: MessageRow?
    /// Each read of how the message open from outside stands, counted, so one answered late never overwrites a later.
    @ObservationIgnored private var outsideReads = 0
    /// The message open from outside as its folder lists it, and the message whose listing was last asked for: read
    /// once as it opens (`readListing`).
    @ObservationIgnored private var outsideListed: MessageRow?
    @ObservationIgnored private var listing: MailCopy?
    /// The conversations the readers show, which are read again as mail changes: one in each mail window open, held
    /// weakly.
    private struct ShownConversation {
        weak var model: ConversationModel?
    }

    @ObservationIgnored private var shownConversations: [ShownConversation] = []

    /// The message the conversation open goes by, its row's. It is read as one for as long as it is open, though its row
    /// is left with one message, the rest filed elsewhere.
    private(set) var openConversation: MailCopy?
    /// The messages the rows marked or open went by before mail made each row another message's
    /// (`goOnWithConversations`), each with the one its row goes by now, until something else is chosen.
    @ObservationIgnored private var wentOn: [MailCopy: MailCopy] = [:]
    /// The row opened beside rows marked (`openBeside`), as it was then: it is among neither the rows chosen nor, once
    /// its place is another message's, the list's.
    @ObservationIgnored private var beside: MessageRow?

    /// What a person was last told, with the Undo it offers.
    private(set) var toast: Toast?
    /// The Move To sheet, while it is open.
    var moving: MoveAsk?
    /// The folder dialog, while it is open (`FolderSheet`).
    var folderAsk: FolderAsk?
    /// The command palette, while it is open.
    var paletteOpen = false
    /// A search being saved as a view: its query, while the sheet asks its name.
    var savingView: String?
    /// The sender whose card is open.
    var contact: String?
    /// Whether the search field has the focus: `/` and Search (⌘F) put it there.
    var searchFocus = false
    /// The search field has the keyboard, as Return leaves it: the empty pane says ↓ in place of J.
    var inSearchField = false
    /// Where the person was when they asked their mail a question: Esc on the answer goes back there (`leaveAsk`).
    var askedFrom: Place?
    /// A text of the window's that can be edited has the keys (the search, the reader's reply box, Find, a dialog's
    /// field), as the window's first responder says (`TypingWatch`).
    var editingText = false
    /// A dialog of the window's is up, whose keys are its own.
    var dialogUp = false
    /// The list's keys, the frame's Esc and the Message menu's ⌘⌫ wait: text is being typed, where ⌘⌫ deletes text
    /// and not mail, or a dialog is up.
    var typing: Bool { editingText || dialogUp }
    /// The rows being dragged from the list, which the rail's folders take (`drop(on:of:)`); none between drags.
    var dragging: [MessageRow] = []

    @ObservationIgnored private var toastNumber = 0
    /// How many times an Undo has been offered, so one that comes to nothing knows whether something was done since.
    @ObservationIgnored private(set) var offers = 0
    /// How many verbs that take mail away are still to be answered, what waits for the last of them (`undo`), and
    /// whether the one answered last was refused.
    @ObservationIgnored private var unanswered = 0
    @ObservationIgnored private var waiting: [CheckedContinuation<Void, Never>] = []
    @ObservationIgnored private var refusedLast = false
    @ObservationIgnored private var digestSoon: Task<Void, Never>?
    /// What the mailbox has put on Edit ▸ Undo and hasn't taken back there, the latest last: while that is the next
    /// thing undone there, Undo goes through it.
    @ObservationIgnored private(set) var offered: [Offer] = []
    @ObservationIgnored private(set) var undosGone = UndosGone()
    /// What the last thing that can be undone closed, which its Undo opens again (`undoNow`).
    @ObservationIgnored var reopens: Reopening?
    /// The messages open in windows of their own, each of which closes once a verb from any window sends its message
    /// away (`sentAway`).
    @ObservationIgnored private var ownWindows: [OwnWindow] = []
    /// The assistant's (area D): what `?words` in the search field asks, and what `!words` plans.
    @ObservationIgnored var asks: ((String) -> Void)?
    @ObservationIgnored var plans: ((String) -> Void)?
    /// The composer's (area B): a new message to an address, which the contact card offers.
    @ObservationIgnored var composeTo: ((String) -> Void)?
    /// The other areas' commands, which the palette lists with the mailbox's own.
    @ObservationIgnored var more: [@MainActor (Mailbox) -> [MailCommand]] = []
    /// The other areas' single keys (r to reply, h to snooze, ? for help), which the list runs while it has the focus.
    @ObservationIgnored var keys: [Character: @MainActor () -> Void] = [:]
    /// The reader's: a message in a window of its own, which a double-click on its row opens.
    @ObservationIgnored var opensWindow: ((MailCopy) -> Void)?
    /// The composer's: what a draft's row says in its time's place, when it waits to go later ("Scheduled · …").
    @ObservationIgnored var draftWhen: (@MainActor (MessageRow) -> String?)?
    /// The other areas' items in a row's context menu, for the rows it acts on.
    @ObservationIgnored var rowMenu: [@MainActor ([MessageRow]) -> [NSMenuItem]] = []
    /// The desk's: today's brief in the pane, opened on purpose (a click, Return) or only arrived at (the arrow
    /// keys onto its row), which writes none.
    @ObservationIgnored var opensBrief: (@MainActor (_ deliberately: Bool) -> Void)?
    /// The desk's: ask when to bring these rows back, for a row's snooze button and the bulk bar's.
    @ObservationIgnored var snoozes: (@MainActor ([MessageRow]) -> Void)?
    /// The assistant's: the search a sentence typed in the field means, or nil to leave it as typed; and a sentence
    /// to leave as typed from now on (the translated chip's ×).
    @ObservationIgnored var translates: (@MainActor (String) async -> String?)?
    @ObservationIgnored var keepsLiteral: ((String) -> Void)?
    /// The sentence being turned into a search now, if one is; and the search left before its translation came.
    @ObservationIgnored var translating: (@MainActor () -> String?)?
    @ObservationIgnored var stopsTranslating: (() -> Void)?
    /// The desk's: what it reads again once an Undo took something back.
    @ObservationIgnored var afterUndo: (@MainActor () -> Void)?
    /// The desk's: mail a verb is sending away from where it is, at a person's click, which the brief leaves out at
    /// once.
    @ObservationIgnored var wentAway: (@MainActor ([MailCopy]) -> Void)?
    /// The desk's: mail the core has taken away from where it was, so the gate whose card shows it reads its queue
    /// again.
    @ObservationIgnored var taken: (@MainActor ([MailCopy]) -> Void)?
    /// The desk's: read the brief's tallies again, which the rail and the brief's line over the Inbox count.
    @ObservationIgnored var rereadsTallies: (@MainActor () -> Void)?
    /// The desk's: a message's own window inside the mail window's desk, so its reader shows the cards the pane's
    /// does (the summary and what the message proposes, an invite with its RSVP).
    @ObservationIgnored var inDesk: (@MainActor (AnyView) -> AnyView)?
    /// The desk's: do now what the menus asked of the mail window (`Desk.asked`) when they were drawn with none open
    /// and one has opened since.
    @ObservationIgnored var doesAsked: (@MainActor () -> Void)?
    /// The areas that have hung their hooks here, each once a window however often its view appears.
    @ObservationIgnored private var joined: Set<String> = []
    /// Counted up each time the hooks are let go (`leave`): an area's view that is still on screen joins again when
    /// it changes.
    private(set) var joinRound = 0

    init(app: MailApp? = nil) {
        self.app = app
    }

    /// Let an area hang its hooks (`asks`, `keys`, `more`, `rowMenu` and the rest) on the mailbox, once a window.
    func join(_ area: String, _ hooks: (Mailbox) -> Void) {
        guard joined.insert(area).inserted else { return }
        hooks(self)
    }

    /// Let go of every area's hooks, as the window whose views hung them closes: they reach that window's desk, shell
    /// and pane, which go with it. The process's one mailbox outlives its windows, so the window opened again from
    /// the Dock hangs its own, and the areas of a window still open hang theirs again (`joinRound`).
    func leave() {
        joined = []
        asks = nil
        plans = nil
        composeTo = nil
        opensWindow = nil
        draftWhen = nil
        more = []
        keys = [:]
        rowMenu = []
        opensBrief = nil
        snoozes = nil
        translates = nil
        keepsLiteral = nil
        translating = nil
        stopsTranslating = nil
        afterUndo = nil
        wentAway = nil
        taken = nil
        rereadsTallies = nil
        inDesk = nil
        doesAsked = nil
        joinRound += 1
    }

    /// The core the mailbox asks: a test's stand-in, else the app's once it is open.
    var calls: (any CoreCalls)? {
        standIn ?? app?.core
    }

    /// What asks the person before an AI call they started goes over today's limit: the window's alert, and nothing
    /// where a test answers for the core.
    var asksOverLimit: AskOverLimit? {
        guard standIn == nil else { return nil }
        return { await OverLimitQuestion.onScreen.ask($0) }
    }

    /// An account's name as the rail shows it: its alias, else its address's local part.
    func name(of account: String) -> String {
        aliases[account].flatMap { $0.isEmpty ? nil : $0 } ?? Words.short(account)
    }

    /// The place's account's folders, as /api/folders listed them.
    func folders(of account: String?) -> [API.RailFolder] {
        account.flatMap { folders[$0]?.folders } ?? []
    }

    /// Whether `copy` is in its account's Trash, where the pane's bar restores it.
    func inTrash(_ copy: MailCopy) -> Bool {
        folders(of: copy.account).first { $0.name == copy.folder }?.role == "trash"
    }

    /// Every account's Inbox unread together, as the rail counts the Inbox; none until each account's folders are read
    /// with its Inbox among them, so nothing says a count that is still coming.
    var inboxesUnread: Int? {
        guard !accounts.isEmpty else { return nil }
        var unread = 0
        for account in accounts {
            guard let inbox = folders(of: account).first(where: { $0.role == "inbox" }) else { return nil }
            unread += inbox.unseen
        }
        return unread
    }

    /// The list's title (`title` in useMailbox.ts).
    var title: String {
        guard let place = app?.place else { return "" }
        return place.title(folders: folders(of: place.account))
    }

    // MARK: Reading the sidebar

    /// Read everything the sidebar shows: the accounts and their names, each one's folders and labels, the counts over
    /// every account, the views, and the preferences.
    func refresh() async {
        await readDigest()
        await readCounts()
        await readLabels()
        await readViews()
        await readPreferences()
    }

    /// The accounts, their names, and whether this run files.
    func readDigest() async {
        guard let calls, let digest = try? await calls.get(API.Get.Digest.self) else { return }
        accounts = digest.accounts
        places = AccountPlaces.remember(digest.accounts, core: digest.colours, in: placesKept)
        aliases = digest.aliases.compactMapValues { $0 }
        aiOn = digest.ai.isOn
        ai = digest.ai
    }

    /// The place of `account`'s colour among the palette's: one removed leaves the others' as they were.
    func colourPlace(of account: String) -> Int {
        AccountPlaces.place(of: account, among: accounts, in: places)
    }

    /// Each account's folders and its virtual folders' counts, and those over every account.
    func readCounts() async {
        guard let calls else { return }
        for account in accounts {
            if let read = try? await calls.get(API.Get.Folders.self, ["account": account]) {
                folders[account] = read
            }
        }
        across = try? await calls.get(API.Get.FoldersAcross.self)
    }

    /// A Gmail account's own labels. Any other account has none.
    func readLabels() async {
        guard let calls else { return }
        for account in accounts {
            labels[account] = (try? await calls.get(API.Get.Labels.self, ["account": account]))?.labels ?? []
        }
    }

    func readViews() async {
        guard let calls, let read = try? await calls.get(API.Get.Views.self) else { return }
        views = read.views
    }

    /// What the list reads of a person's settings. A change in Settings is read here when the list next opens.
    func readPreferences() async {
        guard let calls, let read = try? await calls.get(API.Get.Preferences.self) else { return }
        let was = (grouped, scope)
        grouped = read.preferences.conversations
        scope = read.preferences.searchScope
        singleKeys = read.preferences.singleKeys
        if was != (grouped, scope) { app?.openList() }
    }

    /// What the event stream said changed, as the page's realtime.ts reads it again: the counts after mail changed,
    /// the accounts' names a moment later, and the labels and views after a sync. An event of an account the rail
    /// doesn't list yet (one just added) reads the accounts first, so its folders are read with the rest; and when the
    /// accounts the digest names have changed, their folders and counts are read again. Summaries landing change what
    /// rows say and which need you, and no folder's count: a lane on screen and the message open from outside are read
    /// again, the list by the window (`MailApp.heard`) and the rail's count with the brief's (the desk's `heard`), and
    /// the digest, whose AI says whether mail still waits to be read (`summarizing`). The conversation open is read
    /// again after mail changed.
    func heard(_ event: CoreEvent) {
        // A move answered at the click that its server refused after: said now, as the page's toast says it, while
        // the list read again below brings its message back.
        if let refused = OutboxTray.givenBack(event) { say(refused, refused: true, givenBack: true) }
        if let group = undosGone.heard(event) { withdraw(group) }
        if event.name == MailApp.summarized {
            lane?.refresh()
            rereadOutside()
            digestAgain()
        }
        if MailApp.mailChanged.contains(event.name) || event.name == "folder-synced" {
            lane?.refresh()
            rereadOutside()
            readConversationsAgain()
            if let account = Self.account(of: event), !accounts.contains(account) {
                Task {
                    await readDigest()
                    await readCounts()
                }
            } else {
                Task { await readCounts() }
                digestAgain()
            }
        }
        if event.name == "sync-done" {
            documents?.reload()
            Task {
                await readLabels()
                await readViews()
            }
        }
    }

    /// The digest a moment after an event, read once for a burst of them. Events that come while a read waits join it
    /// rather than put it off: the older-mail lane says folder-synced at each step for minutes after a first sync, and
    /// a wait begun afresh at each would leave the rail as it was until the steps stopped.
    private func digestAgain() {
        guard digestSoon == nil else { return }
        digestSoon = Task {
            try? await AppSeams.clock.sleep(for: .milliseconds(400))
            digestSoon = nil
            let was = accounts
            await readDigest()
            if accounts != was {
                await readCounts()
                await readLabels()
            }
        }
    }

    /// The account an event says it is of, if it names one.
    static func account(of event: CoreEvent) -> String? {
        guard case .string(let account)? = event.decoded([String: JSONValue].self)?["account"], !account.isEmpty
        else { return nil }
        return account
    }

    // MARK: The list

    /// The list the window holds at `place`, not opened yet, or nil for a place it shows no list at: the Document Hub
    /// and a lane show their own, read here, and the desk's screens read theirs themselves.
    func held(_ place: Place, selection: Selection) -> MailListModel? {
        // Rows marked are of the list this takes the place of. The message open beside them stays chosen.
        if marking || readingMarks != nil { choose(app?.selection.copy.flatMap(heldRow(of:)).map { [$0] } ?? []) }
        lane = nil
        documents = nil
        guard let calls else { return nil }
        if case .documents = place {
            let documents = DocumentsModel(calls: calls)
            self.documents = documents
            documents.reload()
            return nil
        }
        guard let list = Lists.held(place, grouped: grouped, scope: scope, tab: tab) else { return nil }
        if let shown = place.search?.lane {
            let lane = LaneModel(shown, list: list, calls: calls)
            self.lane = lane
            lane.refresh()
            return nil
        }
        return MailListModel(list, calls: calls, selection: selection)
    }

    /// Group the lists into conversations, or not, as the server keeps the preference.
    func setGrouped(_ on: Bool) {
        grouped = on
        app?.openList()
        Task { await savePreference(API.ChangedPreferences(conversations: on)) }
    }

    /// Search every account, or the one the search was asked from.
    func setScope(_ scope: API.SearchScope) {
        self.scope = scope
        app?.openList()
        Task { await savePreference(API.ChangedPreferences(searchScope: scope)) }
    }

    private func savePreference(_ changes: API.ChangedPreferences) async {
        guard let calls else { return }
        do {
            _ = try await calls.post(API.Post.Preferences.self, changes)
        } catch {
            say(String(localized: "Couldn’t save that setting"), detail: (error as? Problem)?.detail)
            await readPreferences()
        }
    }

    // MARK: The rows chosen

    /// The table's choice changed: one row opens in the reader, several are marked and none is open, the one added to
    /// them last being `last`.
    func chose(_ rows: [MessageRow], unheld: IndexSet = [], last: MailCopy? = nil) {
        // A row chosen beside the brief goes back to the Inbox, whose list it is in.
        if !rows.isEmpty || !unheld.isEmpty, let app, let listed = app.listed, app.place != listed {
            app.place = listed
        }
        choose(rows, unheld: unheld)
        markedLast = last
        beside = nil
        let one = rows.count == 1 && unheld.isEmpty ? MailCopy(rows[0]) : nil
        app?.open(one)
        if let one { warmNext(after: one) }
    }

    /// `rows` are what is chosen from now on, and those at `unheld` once they have been read.
    private func choose(_ rows: [MessageRow], unheld: IndexSet = []) {
        choices += 1
        (chosenRows, self.unheld, markedAlone, readingMarks) = (rows, unheld, false, nil)
        markedLast = nil
        wentOn = [:]
        if !unheld.isEmpty { readMarks() }
    }

    /// Read the rows chosen that the window doesn't hold, so each mark is a row. Where the list changes before they are
    /// read, their places are let go, as the bulk bar's count then says. One row alone, clicked before it had come,
    /// opens as it does.
    private func readMarks() {
        guard let list = app?.list else { return unheld = [] }
        let (choice, held, clicked) = (choices, chosenRows, chosenRows.isEmpty && unheld.count == 1)
        let reading = list.reading(unheld)
        readingMarks = Task {
            var known = Set(held.map(MailCopy.init))
            let read = await reading.value.filter { known.insert(MailCopy($0)).inserted }
            if choices == choice {
                (unheld, readingMarks) = ([], nil)
                if clicked { chose(read) } else { chosenRows += read }
            }
            return held + read
        }
    }

    /// A conversation is one row of the list, by its latest message there: mail that arrives in it, or its latest filed,
    /// makes that row another message's. A row chosen, or open beside those marked, goes on as the list has it now. Only
    /// as a row in the folder it was chosen in, which is what filing it takes, and never in a list just gone to, whose
    /// first rows say whether what is open stays (`MailApp.keepIfListed`), nor in one whose rows are messages, not
    /// conversations: there a row has only scrolled away, and another message of its conversation is another row.
    func goOnWithConversations() {
        guard let list = app?.list, list.onceRead == nil, listsConversations else { return }
        let rows = list.conversations()
        goOnReading(in: rows)
        if marking { goOnMarked(in: rows) }
    }

    /// The conversation open goes on as its row among `rows`: the window goes by that row's message now, so j, k and
    /// the verbs go on from it, while the reader shows what it showed. A message open alone stays that message.
    private func goOnReading(in rows: [MailConversation: MessageRow]) {
        guard let app, let open = app.selection.copy, app.list?.position(of: open) == nil,
              let was = heldRow(of: open), standsForAll(was) || openConversation == open else { return }
        // The reader may know it by another id by now, where arriving mail joined it to another.
        let read = shownConversations.compactMap(\.model).filter { $0.account == open.account }.map(\.id)
        guard let row = ([was.thread] + read).lazy
            .compactMap({ rows[MailConversation(account: open.account, threadId: $0)] })
            .first(where: { $0.folder == open.folder }) else { return }
        let now = MailCopy(row)
        goes(open, by: now)
        openConversation = now
        beside = beside.map { MailCopy($0) == open ? row : $0 }
        if let at = chosenRows.firstIndex(where: { MailCopy($0) == open }) { chosenRows[at] = row }
        app.goOn(as: now)
    }

    /// Each row marked that the list no longer holds by its message goes on as its conversation's row among `rows`. One
    /// marked as a message alone does too, once mail has made it a conversation: what is marked is the row.
    private func goOnMarked(in rows: [MailConversation: MessageRow]) {
        guard let held = app?.list?.positions(of: marks), held.count < marks.count else { return }
        var marked = chosenRows
        for (at, was) in chosenRows.enumerated() where held[MailCopy(was)] == nil {
            guard let row = rows[MailConversation(account: was.account, threadId: was.thread)], row.folder == was.folder,
                  standsForAll(was) || standsForAll(row) else { continue }
            goes(MailCopy(was), by: MailCopy(row))
            marked[at] = row
        }
        if marked != chosenRows { chosenRows = marked }
    }

    /// The row that went by `was` goes by `now`.
    private func goes(_ was: MailCopy, by now: MailCopy) {
        for (before, then) in wentOn where then == was { wentOn[before] = now }
        wentOn[was] = now
    }

    /// Whether each row of the list on screen stands for a whole conversation: not in a search, nor in Snoozed, which
    /// lists each message snoozed.
    private var listsConversations: Bool {
        guard grouped, let listed = app?.listed, listed.search == nil else { return false }
        if case .virtual(.snoozed, _) = listed { return false }
        return true
    }

    /// The message that the row of `copy`, marked or open, goes by now.
    func rowGoesBy(_ copy: MailCopy) -> MailCopy { wentOn[copy] ?? copy }

    /// `copy` as a verb names it now: what was asked of a row by the message it went by then (a snooze's time still
    /// being chosen as mail came in its conversation) is asked of it by the one it goes by now. The message the reader
    /// has open is itself, whatever its row.
    func goesBy(_ copy: MailCopy) -> MailCopy { copy == app?.selection.copy ? copy : rowGoesBy(copy) }

    /// The messages the rows that go by `copies` went by before.
    func messagesBefore(_ copies: Set<MailCopy>) -> Set<MailCopy> {
        Set(wentOn.filter { copies.contains($0.value) }.keys)
    }

    /// The reader has the message open as its whole conversation, or (`nil`) alone.
    func readsWhole(_ copy: MailCopy?) {
        if openConversation != copy { openConversation = copy }
    }

    /// A reader shows `model`: it is read again as mail changes, for as long as the reader keeps it.
    func shows(_ model: ConversationModel) {
        shownConversations.removeAll { $0.model == nil || $0.model === model }
        shownConversations.append(ShownConversation(model: model))
    }

    func readConversationsAgain() {
        for shown in shownConversations { shown.model?.readAgain() }
    }

    /// Open `row` beside the rows marked, which stay marked: the row the keyboard is on, as j and k move it.
    func openBeside(_ row: MessageRow) {
        let copy = MailCopy(row)
        app?.open(copy)
        beside = row
        warmNext(after: copy)
    }

    /// x, or a row's check box: mark `row`, or take its mark off (`toggleMark`). The message open stays open: x on its
    /// row marks it alone, a check box beside it marks both, and once only the open message's row is left, or none,
    /// that row is chosen alone again.
    func toggleMark(_ row: MessageRow) {
        if let readingMarks {
            // It may be one of those still being read.
            Task {
                _ = await readingMarks.value
                toggleMark(row)
            }
            return
        }
        let copy = MailCopy(row)
        markedLast = copy
        var rows = chosenRows
        if marking {
            if let at = rows.firstIndex(where: { MailCopy($0) == copy }) { rows.remove(at: at) } else { rows.append(row) }
        } else if rows.isEmpty || rows.map(MailCopy.init) == [copy] {
            rows = [row]
        } else {
            rows.append(row)
        }
        let open = app?.selection.copy
        let removed = rows.count < chosenRows.count
        if rows.isEmpty || (removed && rows.map(MailCopy.init) == [open]) {
            markedAlone = false
            chosenRows = open.flatMap(self.row(of:)).map { [$0] } ?? []
            return
        }
        // In the list's order, as rows chosen together are.
        if let held = app?.list?.positions(of: marks.union([copy])) {
            let at = rows.map { held[MailCopy($0)] ?? Int.max }
            rows = rows.indices.sorted { (at[$0], $0) < (at[$1], $1) }.map { rows[$0] }
        }
        chosenRows = rows
        markedAlone = true
    }

    /// x: mark the row the keyboard is on, the message open in the list, or take its mark off. With no row of the
    /// list open, it says so.
    func markOpen() {
        guard let open = app?.selection.copy, let row = row(of: rowGoesBy(open)) else {
            return saysNothingChosen()
        }
        toggleMark(row)
    }

    /// Show today's brief in the pane beside the list: opened on purpose, or arrived at by the arrow keys.
    func openBrief(deliberately: Bool) {
        if let opensBrief { opensBrief(deliberately) } else { app?.place = .desk(.brief) }
    }

    /// Mark no rows but the one open. With none open none opens: j and k go on from the one marked last.
    func clearMarks() {
        chose(app?.selection.copy.flatMap(row(of:)).map { [$0] } ?? [], last: markedLast)
    }

    /// Open a message from outside the list: the brief's cards, an answer's mail, the gate, the Document Hub, a
    /// sender's card, a sheet's message. Where the list on screen holds its row, the row is chosen, as a click on it
    /// would; anywhere else no row stays chosen, so the verbs act on this message and not on a row chosen before.
    func open(_ copy: MailCopy) {
        app?.openings += 1
        if let app, app.place == app.listed, let row = row(of: copy) {
            chose([row])
            return
        }
        choose([])
        app?.open(copy)
        // How it stands is read as the reader opens it, so the menus' Star and Mark as Read say what they will do.
        Task { _ = await readOutside(copy) }
    }

    // MARK: Windows of their own

    /// A message's own window, held weakly: it goes when the window does.
    private struct OwnWindow {
        weak var verbs: MessageWindowVerbs?
    }

    /// A message opened in a window of its own, whose window closes once its message is sent away from any window.
    func opened(window verbs: MessageWindowVerbs) {
        ownWindows.removeAll { $0.verbs == nil || $0.verbs === verbs }
        ownWindows.append(OwnWindow(verbs: verbs))
    }

    /// The messages among `copies` that a window of their own shows now, and that `sentAway` would close: none whose
    /// window a person has closed, which their Undo would open again.
    func windowsShowing(_ copies: Set<MailCopy>) -> [MailCopy] {
        ownWindows.compactMap(\.verbs).filter { copies.contains($0.copy) && $0.open }.map(\.copy)
    }

    /// `copies` were sent away from where they were (filed, deleted, junked, moved, snoozed, done with), by a verb
    /// from any window: the windows of their own that show one close. `shown` is what those windows may show them by,
    /// where that is more: a conversation that has gone on by another of its messages.
    func sentAway(_ copies: [MailCopy], shown: Set<MailCopy> = []) {
        wentAway?(copies)
        let gone = shown.union(copies)
        ownWindows.removeAll { $0.verbs == nil }
        for window in ownWindows.compactMap(\.verbs) where gone.contains(window.copy) && window.open {
            window.sentAway()
        }
    }

    /// Open a message where a notification named it: its folder's list, and the message in it, chosen in its row as a
    /// click chooses it once the list holds it. Its folder's rows come after it opens, so the row is chosen as they
    /// come, unless another message was opened or a row chosen meanwhile.
    func openInItsFolder(_ copy: MailCopy) {
        app?.place = .folder(account: copy.account, folder: copy.folder)
        open(copy)
        guard let app, chosenRows.isEmpty, let list = app.list else { return }
        let turn = app.openings
        let before = list.onceRead
        list.onceRead = { [weak self, weak app, weak list] in
            before?()
            guard let self, let app, let list, app.list === list, app.openings == turn, app.selection.copy == copy,
                  self.chosenRows.isEmpty, let row = self.row(of: copy) else { return }
            self.chose([row])
        }
    }

    /// The rows a verb acts on: those marked, else the message open, as the list, a lane or the server has its row now.
    /// Marks still being read are waited for, and are those there were as the verb was asked. A verb that names the
    /// message by its copy alone (File, Move, Snooze) passes `standing: false`, and never waits on the reader or the
    /// server to say how it stands.
    func targets(standing: Bool = true) async -> [MessageRow] {
        if let readingMarks { return await readingMarks.value }
        guard !marking, let open = app?.selection.copy else { return chosenRows }
        return [standing ? await openRow(open) : knownRow(open)]
    }

    /// Whether `copy` is one of the rows marked, by its row or by a place still being read.
    func isMarked(_ copy: MailCopy) -> Bool {
        guard marking else { return false }
        return marks.contains(copy) || app?.list?.position(of: copy).map(unheld.contains) == true
    }

    /// `rows`, which a row's menu or a drag is about, as a verb is given them: none where they are the marks, as it
    /// takes every one of those, still being read too (`targets`).
    func given(_ rows: [MessageRow]) -> [MessageRow]? {
        rows.count > 1 && rows.allSatisfy { marks.contains(MailCopy($0)) } ? nil : rows
    }

    /// What the pane's bar and the reader's own buttons act on: the message in the pane alone, whatever rows are
    /// marked, as the page's reader files the message open (`fileOpen`). The list's keys, the bulk bar and the
    /// Message menu act on the marks (`targets`).
    func paneTargets(standing: Bool = true) async -> [MessageRow] {
        guard let open = app?.selection.copy else { return [] }
        return [standing ? await openRow(open) : knownRow(open)]
    }

    /// The row the list holds for a copy.
    func row(of copy: MailCopy) -> MessageRow? {
        guard let list = app?.list, let position = list.position(of: copy) else { return nil }
        return list.row(at: position)
    }

    /// The row the window holds for a copy as it stands now: the list's, a lane's, else the one chosen as it was when
    /// chosen. A verb's mark and the list read again since change the list's row, never the one kept when chosen.
    func heldRow(of copy: MailCopy) -> MessageRow? {
        if let row = row(of: copy) { return row }
        if let hit = lane?.hits.first(where: { MailCopy($0) == copy }) { return hit }
        if let beside, MailCopy(beside) == copy, app?.selection.copy == copy { return beside }
        return chosenRows.first { MailCopy($0) == copy }
    }

    /// `rows` as the window holds them now, for one row; several marked are acted on as they were chosen, by verbs
    /// that say what they do whatever each row's flags.
    func current(_ rows: [MessageRow]) -> [MessageRow] {
        guard rows.count == 1 else { return rows }
        return [heldRow(of: MailCopy(rows[0])) ?? rows[0]]
    }

    /// What a verb would act on, as the window knows it without asking, for a menu's words: the rows marked, else the
    /// message open.
    var shownRows: [MessageRow] {
        guard !marking, unheld.isEmpty, let open = app?.selection.copy else { return chosenRows }
        return [knownRow(open)]
    }

    /// The open message's row as the window knows it without asking: the one it holds, else as the server last said
    /// it stands, else its copy and what the reader says of it.
    private func knownRow(_ open: MailCopy) -> MessageRow {
        shownRow(of: open) ?? MessageRow(open, head: app?.reader.opened(open), member: nil)
    }

    /// The row the reader shows `copy` by, for its time, its chips and its summary: the one the window holds, else, for
    /// a message opened from outside the list, as the server last said it stands. None while that is still being read.
    func shownRow(of copy: MailCopy) -> MessageRow? {
        heldRow(of: copy) ?? outside.flatMap { MailCopy($0) == copy ? $0 : nil }
    }

    /// The open message's row: the one the window holds, else what the server says of it.
    func openRow(_ open: MailCopy) async -> MessageRow {
        if let held = heldRow(of: open) { return held }
        return await readOutside(open)
    }

    /// Whether `copy`, the message open, is unread: as the window holds its row, else as the server says it stands.
    /// One opened from the brief, an answer or the gate is marked read as it is read, as one opened from the list is.
    func opensUnread(_ copy: MailCopy) async -> Bool {
        guard app?.selection.copy == copy else { return false }
        return await openRow(copy).unread
    }

    /// The message open was read for its moment (the reader's dwell): marked read at the server where the profile lets
    /// opening mark it, if it is unread, and shown read at once (`markedRead`).
    func markOpenedRead(_ copy: MailCopy, profile: String?) async {
        guard let calls, await opensUnread(copy) else { return }
        guard app?.selection.copy == copy, await MarksOpened.mark(copy, calls: calls, profile: profile) else { return }
        markedRead(copy)
    }

    /// `copy` was marked read on opening: its row says so now wherever the window holds it (the list's, a lane's, the
    /// one chosen, the message open from outside), so its dot, its weight and the Message menu's words change at once;
    /// then the lists and the counts are read again, as after a verb's mark. A row that stands for a whole
    /// conversation is left to the server, which says whether any of it is still unread.
    func markedRead(_ copy: MailCopy) {
        app?.list?.patch(copy) { if !standsForAll($0) { $0.unread = false } }
        lane?.patch(copy) { $0.unread = false }
        for at in chosenRows.indices where MailCopy(chosenRows[at]) == copy && !standsForAll(chosenRows[at]) {
            chosenRows[at].unread = false
        }
        if let open = outside, MailCopy(open) == copy { outside?.unread = false }
        readAgain()
    }

    /// Whether `row` stands for its whole conversation here: the core says which rows may, and a person who lists
    /// messages has each for itself alone.
    func standsForAll(_ row: MessageRow) -> Bool { grouped && row.whole }

    /// `row` as a command names it: its conversation where it stands for a whole one, so none of its messages stays
    /// behind as a row of its own, else its message alone.
    func name(_ row: MessageRow) -> RowName {
        let copy = MailCopy(row)
        return standsForAll(row) ? copy.whole(row.thread) : copy.alone
    }

    /// What another area's verb asked of `copies` is about, and how a command names each: a row's own message by its
    /// row (`attended`), or where they are among the marks every one of those, still being read too. Only the marks are
    /// ever several.
    func about(_ copies: [MailCopy]) async -> (copies: [MailCopy], names: [RowName]) {
        guard copies.count > 1, copies.allSatisfy({ marks.contains(rowGoesBy($0)) }) else {
            return (copies, copies.map(attended))
        }
        let rows = await targets(standing: false), marked = rows.map(MailCopy.init)
        let held = app?.list?.positions(of: Set(marked)) ?? [:]
        return (marked, zip(rows, marked).map { row, copy in
            attended(copy, by: held[copy].flatMap { app?.list?.row(at: $0) } ?? row)
        })
    }

    /// The message `copy` as another area's verb names it: by its row, as the window holds it, else alone.
    func attended(_ copy: MailCopy) -> RowName {
        let copy = goesBy(copy)
        return heldRow(of: copy).map { attended(copy, by: $0) } ?? copy.alone
    }

    /// `copy` by the row that shows it. The conversation open whole is all of it, though its row is left with one
    /// message, the rest filed elsewhere.
    private func attended(_ copy: MailCopy, by row: MessageRow) -> RowName {
        openConversation == copy && !row.thread.isEmpty ? copy.whole(row.thread) : name(row)
    }

    /// A message neither the list nor a lane holds, as the server says it stands (`standing`), its head as the reader
    /// opened it: once the reader has, when it is still opening it. It stands for itself alone, as the pane shows it.
    /// The last read asked is the one kept, with what its folder's listing said of it (`readListing`).
    private func readOutside(_ copy: MailCopy) async -> MessageRow {
        outsideReads += 1
        let read = outsideReads
        let (row, listed) = await standingRead(of: copy, head: await app?.reader.head(of: copy))
        guard app?.selection.copy == copy, read == outsideReads else { return row }
        if listed { outsideListed = row }
        outside = Self.shown(row, listed: outsideListed)
        if !listed { readListing(copy) }
        return row
    }

    /// The row the reader shows for a message opened from outside the list: its listing's, for its summary, its next
    /// step, whether it needs you and when it came, with its read and starred marks as the server last said them.
    static func shown(_ standing: MessageRow, listed: MessageRow?) -> MessageRow {
        guard var listed, MailCopy(listed) == MailCopy(standing) else { return standing }
        listed.unread = standing.unread
        listed.flagged = standing.flagged
        return listed
    }

    /// What only a folder's listing says of a message (the summary ingest stored, its next step, whether it needs you,
    /// when it came, its bucket), read once as it opens from outside the list, apart from how it stands: a verb that
    /// waits on how it stands never waits on its folder being read.
    private func readListing(_ copy: MailCopy) {
        guard let calls, listing != copy else { return }
        listing = copy
        Task {
            guard let listed = await Lists.row(calls, account: copy.account, folder: copy.folder, uid: copy.uid,
                                               key: copy.key),
                  listing == copy else { return }
            outsideListed = listed
            if let now = outside, MailCopy(now) == copy, app?.selection.copy == copy {
                outside = Self.shown(now, listed: listed)
            }
        }
    }

    /// A message as the server says it stands, for itself alone: read and starred as its conversation's member says,
    /// the conversation named by its head; else, its conversation not known or the message not in it, as its folder
    /// lists it. Neither found, it is named by its copy and its head alone, read and not starred.
    func standing(of copy: MailCopy, head: API.MessageOpened?) async -> MessageRow {
        await standingRead(of: copy, head: head).row
    }

    /// `standing`, and whether it is the folder's listing that said so.
    private func standingRead(of copy: MailCopy, head: API.MessageOpened?) async -> (row: MessageRow, listed: Bool) {
        guard let calls else { return (MessageRow(copy, head: head, member: nil), false) }
        if let thread = head?.threadId, !thread.isEmpty,
           let items = try? await calls.get(API.Get.Thread.self, ["account": copy.account, "thread_id": thread]).items,
           // A Gmail message shows once among them, as whichever of its copies came first: the same message all the
           // same.
           let member = items.first(where: { MailCopy($0, account: copy.account) == copy })
               ?? items.first(where: { $0.key == copy.key })
        {
            return (MessageRow(copy, head: head, member: member), false)
        }
        if let listed = await Lists.row(calls, account: copy.account, folder: copy.folder, uid: copy.uid,
                                        key: copy.key) {
            return (listed, true)
        }
        return (MessageRow(copy, head: head, member: nil), false)
    }

    /// Read again how the message open from outside the list stands, after mail changed.
    func rereadOutside() {
        guard let open = app?.selection.copy, outside.map(MailCopy.init) == open, heldRow(of: open) == nil else { return }
        Task { _ = await readOutside(open) }
    }

    /// The next two rows' bodies made ready, so moving down shows them at once. The server skips one it would wait on.
    private func warmNext(after copy: MailCopy) {
        guard let rows = rowsInOrder, let calls, let at = rows.position(copy) else { return }
        let next = (at + 1...at + 2).compactMap { rows.row($0) }
        Task {
            for row in next {
                _ = await calls.send("GET", API.Get.MessageBody.path + Core.query([
                    "key": String(row.key), "folder": row.folder, "uid": String(row.uid), "prefetch": "1",
                ]), Data(), overLimit: false)
            }
        }
    }

    // MARK: Telling a person

    /// Say `text` in the window's toast: for a moment, or longer with an Undo of what was just done, which goes on Edit
    /// ▸ Undo too. A refusal (`refused`: read only, nothing chosen, a server's no) shows the alert, never the tick that
    /// says something was done; `givenBack` is a mail server's, of a change answered before.
    func say(_ text: String, detail: String? = nil, undo: Undoable? = nil, refused: Bool = false,
             givenBack: Bool = false) {
        let undo = undosGone.left(of: undo)
        if let undo {
            offer(undo)
            // Its Undo opens nothing again, unless what it did closed something (`went`).
            reopens = nil
        }
        toastNumber += 1
        let number = toastNumber
        toast = Toast(text: text, detail: detail, undo: undo, refused: refused, givenBack: givenBack)
        Task {
            try? await AppSeams.clock.sleep(for: .milliseconds(undo == nil ? Toast.saysMs : Toast.offersMs))
            if toastNumber == number { toast = nil }
        }
    }

    /// Say `text` of something still under way until what came of it is said, but over nothing said meanwhile.
    func sayUnderWay(_ text: String) {
        guard toast == nil else { return }
        toastNumber += 1
        toast = Toast(text: text)
    }

    func dismissToast() {
        toast = nil
    }

    /// Put what was just done on Edit ▸ Undo, as "Undo Archive": ⌘Z there and the toast's Undo (`undo`) take it back
    /// once between them. A verb asked since and not answered yet as ⌘Z is pressed is what they take back first.
    private func offer(_ undo: Undoable) {
        offers += 1
        guard let undoManager else { return }
        let offer = Offer(undo, on: undoManager)
        undoManager.registerUndo(withTarget: offer) { [weak self] offer in
            guard let self else { return }
            offered.removeAll { $0 === offer }
            let waits = isAnswering
            // Later, as an undo manager keeps what is put on it during an undo for Redo.
            Task {
                guard waits else { return await self.undoNow(undo) }
                if self.isAnswering {
                    self.offer(undo)
                    self.undo()
                } else {
                    // The answer came between the two: what it was about is on top now, unless it was refused.
                    if !self.refusedLast { self.undo() }
                    self.offer(undo)
                }
            }
        }
        undoManager.setActionName(undo.name)
        offered.append(offer)
    }

    /// Nothing is left to take back of what the core did under `group`, whichever app saw to it: its Undo goes from
    /// the toast and from Edit ▸ Undo, in whichever window that was, and any other stays.
    private func withdraw(_ group: String) {
        if toast?.undo?.group == group { toast?.undo = nil }
        if reopens?.group == group { reopens = nil }
        for offer in offered where offer.undo.group == group { offer.manager?.removeAllActions(withTarget: offer) }
        offered.removeAll { $0.undo.group == group }
    }

    /// A verb that takes mail away is asked of the core.
    func verbAsked() { unanswered += 1 }

    /// The core has answered one, or `refused` it.
    func verbAnswered(refused: Bool) {
        unanswered -= 1
        refusedLast = refused
        guard unanswered == 0 else { return }
        waiting.forEach { $0.resume() }
        waiting = []
    }

    /// Whether what was done last is still being answered.
    var isAnswering: Bool { unanswered > 0 }

    /// Wait for every verb asked to have been answered. Whether the last one was refused.
    func allAnswered() async -> Bool {
        if isAnswering { await withCheckedContinuation { waiting.append($0) } }
        return refusedLast
    }
}

/// An Undo on Edit ▸ Undo, as an object of its own: a window's undo manager knows what it holds by its target, so one
/// can be taken off there and the rest stay. The manager doesn't keep it, so it goes only once taken off there: each
/// window has a manager of its own, and `manager` is the one that holds this.
@MainActor
final class Offer {
    let undo: Undoable
    private(set) weak var manager: UndoManager?

    init(_ undo: Undoable, on manager: UndoManager) {
        self.undo = undo
        self.manager = manager
    }
}

/// What a verb closed as it took mail away, for the Undo of its `group` to open again: the message the pane moved on
/// from, and the last of those open in windows of their own.
struct Reopening: Equatable {
    let group: String
    let message: MailCopy?
    let window: MailCopy?
}

/// What a person is told after a verb (lib/toast.tsx): its words, the server's reason when it refused, and the Undo
/// it offers.
struct Toast: Identifiable, Equatable {
    let id = UUID()
    var text: String
    var detail: String?
    var undo: Undoable?
    /// Something asked was turned down, or nothing was done.
    var refused = false
    /// A mail server's no to a change answered before, whose message is back: nothing else says why.
    var givenBack = false

    /// How long words stay, and an Undo offer.
    static let saysMs = 2600
    static let offersMs = 8000
}

/// A move being asked (`MoveAsk`): whose folders it may go to, and the one folder the rows are in, which isn't offered.
struct MoveAsk: Identifiable, Equatable {
    let account: String
    let from: String?
    /// The rows to move, when a row's menu asked for them: the row clicked, which needn't be the one chosen. Nil
    /// moves what is chosen, else what is open.
    var rows: [MessageRow]? = nil
    var id: String { account + "\u{0}" + (from ?? "") }
}

extension MailApp {
    /// Open `copy` in the reader, or nothing, as choosing its row does.
    func open(_ copy: MailCopy?) {
        guard copy != selection.copy else { return }
        mailbox.readsWhole(nil)
        selection.copy = copy
        reader.open(copy)
    }

    /// The conversation open goes by `copy` now, another of its messages, and stays open (`goOnWithConversations`).
    func goOn(as copy: MailCopy) {
        selection.copy = copy
        reader.goOn(as: copy)
    }
}
#endif
